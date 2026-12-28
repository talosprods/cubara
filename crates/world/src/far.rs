//! The far terrain's GPU-free half (`docs/PROPOSAL_FAR_VIEW.md` §3.2).
//!
//! Beyond the voxel rings, the land is drawn as a height field. Which squares
//! of it -- *patches* -- are drawn around an eye, and what heights they hold,
//! are pure functions of the eye and the seed, and live here with their
//! tests. The renderer only ever sees the heights.
//!
//! A patch is a quadtree node: [`PATCH_QUADS`] quads of `2^level` blocks on a
//! side. Near the eye patches are small and their quads fine; far away they
//! are large and coarse, so that a quad stays about the same size *on screen*
//! wherever it is drawn -- the property the voxel rings have too, and the one
//! [`FarView::split_ratio`] sets.
//!
//! The heights are the terrain's own: [`WorldGen::surface_height`], averaged
//! over the ground each vertex stands for. The terrain is a height field with
//! caves beneath it (`PHASE1_ARCHITECTURE.md` §8.1), so from kilometres away
//! this is the whole of what can be seen -- and unlike a cube-shaped LOD node,
//! a height here is a number, not a cell boundary, so it does not flatten with
//! distance (`PROPOSAL_FAR_VIEW.md` §2A, table B).
//!
//! **What is drawn is blocks** (issue #422). The height field stays the data;
//! [`mesh`] turns it into what a voxel mesher would make of the same ground:
//! every quad a flat top at a whole number of blocks ([`quad_top`], the one
//! place that height is decided), a vertical wall wherever two neighbouring
//! tops differ, exactly as tall as the step, and equal neighbours merged into
//! one face. A quad of level `L` stands on the lattice of `2^L` blocks -- the
//! lattice the voxel rings' coarse cells stand on -- so where the two meet
//! their steps fall on the same lines.

use crate::far_rock::{Beds, Rock};
use crate::far_trees::FarTree;
use crate::far_wood::Wooded;
use crate::worldgen::biome::SurfaceId;
use crate::worldgen::map::maps::lod_level;
use crate::worldgen::wood::{Stand, SQUARE};
use crate::worldgen::GROUND_DIRECTIONS;
use crate::{TerrainBlocks, WorldGen};

/// Quads along one side of a patch.
pub const PATCH_QUADS: usize = 32;

/// Heights along one side of a patch: one more than the quads.
pub const PATCH_VERTS: usize = PATCH_QUADS + 1;

/// One square of the far terrain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PatchKey {
    /// A quad is `2^level` blocks wide.
    pub level: u32,
    /// Position on this level's grid of patches.
    pub x: i32,
    pub z: i32,
}

impl PatchKey {
    pub const fn new(level: u32, x: i32, z: i32) -> Self {
        Self { level, x, z }
    }

    /// The width of one quad, in blocks.
    pub fn quad(self) -> i64 {
        1i64 << self.level
    }

    /// The width of the whole patch, in blocks.
    pub fn size(self) -> i64 {
        PATCH_QUADS as i64 * self.quad()
    }

    /// The patch's lowest `(x, z)` corner, in blocks.
    pub fn origin(self) -> [i64; 2] {
        [self.x as i64 * self.size(), self.z as i64 * self.size()]
    }

    /// The patch at `level` that holds the block column `(x, z)`.
    pub fn containing(level: u32, x: i64, z: i64) -> Self {
        let size = PATCH_QUADS as i64 * (1i64 << level);
        Self::new(level, x.div_euclid(size) as i32, z.div_euclid(size) as i32)
    }

    /// The four patches one level finer that tile this one.
    pub fn children(self) -> [PatchKey; 4] {
        let (level, x, z) = (self.level - 1, self.x * 2, self.z * 2);
        [
            Self::new(level, x, z),
            Self::new(level, x + 1, z),
            Self::new(level, x, z + 1),
            Self::new(level, x + 1, z + 1),
        ]
    }
}

/// **The finest level a far patch is ever drawn at**: the level of the voxel
/// rings' coarsest cells, whose ground the far terrain meets at the join. A
/// far quad finer than that cell would put a fine band between two coarse
/// ones (level 3's cells of 8 blocks, the far terrain's quads of 4 or 2, then
/// 16 and wider), which no screen size or quality asks for: the finest quad
/// is the coarsest cell, at any screen height and any [`FarView`]. The same
/// number for both sides of the join is what lets
/// [`quad_top`] equal the voxel cell's top there ([`EXACT_TOP_QUAD`]).
pub const FINEST_LEVEL: u32 = {
    let schedule = crate::node::DEFAULT_RING_SCHEDULE;
    schedule[schedule.len() - 1].0
};

/// A box the far terrain leaves to something else: the voxel rings, which
/// draw everything inside it themselves. Axis-aligned, around the eye's chunk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Hole {
    fn contains_box(&self, min: [f64; 3], max: [f64; 3]) -> bool {
        (0..3).all(|a| self.min[a] <= min[a] && max[a] <= self.max[a])
    }

    /// The same box with its ground -- `x` and `z`, not `y` -- grown by
    /// `by` blocks on every side (shrunk, for a negative `by`; `None` when
    /// that leaves nothing).
    pub fn grown_across(self, by: f64) -> Option<Hole> {
        let mut out = self;
        for a in [0, 2] {
            out.min[a] -= by;
            out.max[a] += by;
        }
        [0, 2]
            .iter()
            .all(|&a| out.min[a] < out.max[a])
            .then_some(out)
    }
}

/// Everything [`select`] needs: where the eye is, how finely to draw, how far,
/// and what not to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FarView {
    /// The camera, in blocks.
    pub eye: [f64; 3],
    /// A patch is split into four while the eye is nearer to it than
    /// `split_ratio` times its width. A quad then never appears wider than
    /// `1 / (split_ratio * PATCH_QUADS)` radians -- see [`split_ratio_for`].
    pub split_ratio: f64,
    /// ...and while its own [`PatchHeights::error`] would appear taller than
    /// this, in radians: the *height* bound, which puts fine patches where
    /// the land is rough (mountains) rather than everywhere at that distance.
    pub max_error: f64,
    /// ...but never into quads narrower than this, in radians. Without a
    /// floor the height bound chases the terrain's one-block steps, which a
    /// smooth surface cannot follow to within a block, down to single columns
    /// wherever a pixel is about a block wide.
    pub min_quad: f64,
    /// How far the far terrain reaches, in blocks, measured across the ground.
    pub radius: f64,
    /// Left to the voxel rings.
    pub hole: Option<Hole>,
}

/// The `split_ratio` that keeps a quad at most `pixels` wide on a screen
/// `screen_height` pixels tall with a vertical field of view of `fov_y`
/// radians.
pub fn split_ratio_for(pixels: f64, screen_height: f64, fov_y: f64) -> f64 {
    let pixel = fov_y / screen_height;
    1.0 / (pixels * pixel * PATCH_QUADS as f64)
}

/// The lowest and highest top any level draws, in blocks: one above the
/// lowest and the highest ground a column can have
/// ([`WorldGen::column_top_range`], pit floors included). Every far face's
/// top, and a wall's foot, stands within it: a top is the mean of such
/// columns, or a summit among them, plus one.
pub fn ground_range() -> (f64, f64) {
    let (lo, hi) = WorldGen::column_top_range();
    (lo as f64 + 1.0, hi as f64 + 1.0)
}

/// The lowest and highest surface the generator can produce -- the vertical
/// extent of a patch whose heights are not known yet.
pub fn surface_bounds() -> (f64, f64) {
    let (lo, hi) = WorldGen::surface_range();
    // `+ 1`: a surface block's top face is one above the block itself.
    (lo as f64, hi as f64 + 1.0)
}

/// The box bound of a patch from the maps, **never making a region**
/// ([`crate::map::maps::Maps::surface_bound_known`]): the lowest and the
/// highest the patch draws, in blocks -- the ground of its square at its
/// lowest, a pit's floor under it included ([`WorldGen::column_top_range`]'s
/// own allowance), to its highest, the top face one above. `None` for a
/// patch whose regions are not all made: the selection then uses the whole
/// range, as it does for an error it does not know. For
/// [`select_walk_bounded`].
///
/// **Never above what the patch draws**: the walk leaves a patch out when
/// its box lies wholly inside the voxels' hole, and ground of it under the
/// hole's floor is then drawn by nobody (`a_patchs_box_holds_all_it_draws`).
pub fn maps_bound(gen: &WorldGen) -> impl Fn(PatchKey) -> Bound + '_ {
    move |key| {
        let [ox, oz] = key.origin();
        let last = key.size() - 1;
        let (lo, hi) = gen.surface_bound_known(
            [ox as i32, oz as i32],
            [(ox + last) as i32, (oz + last) as i32],
        )?;
        let blocks = |v: i32| f64::from(crate::SEA_LEVEL + v.div_euclid(256));
        // **What the patch draws, not what lies under it.** A wet quad is
        // drawn at its water and no ground of it at all ([`standing`]), so
        // over the sea the lowest the patch draws is the water's surface,
        // not the floor (down to `SEA_FLOOR_MIN`): with the floor in the
        // box no patch over the sea ever lay inside the voxels' hole, and
        // the far water was drawn twice under it, a dark rectangle.
        // Every water today stands at the sea level; basins with their own
        // level (#353) must feed this number.
        let water = f64::from(crate::SEA_LEVEL - 1);
        // How far under its surface a pit can take a column's top. Taken off
        // the lowest *dry* ground, which stands at the water or over it: a
        // pit in it goes on down past the sea level, sealed and dry (its
        // floor 57 blocks under the sea, 500 blocks from the start).
        let pit = f64::from(WorldGen::surface_range().0 - WorldGen::column_top_range().0);
        let highest = blocks(hi) + 2.0;
        // No ground over the sea level anywhere (the maps' nodes stand at 0
        // at sea): water, whatever is under it.
        let lowest = if hi <= 0 {
            water
        } else {
            blocks(lo).max(water) - pit
        };
        Some((lowest, highest))
    }
}

/// The patches drawn around `view.eye`, each covering ground no other one
/// does.
///
/// A quadtree walk from roots big enough to reach `view.radius`. A patch is
/// dropped when it lies wholly beyond `radius` or wholly inside the hole. It
/// is split when the eye is within `split_ratio` of its width (measured to its
/// box, with the terrain's full height range as its vertical extent), or when
/// `error_of` knows its error and that error would appear taller than
/// `max_error`. Otherwise it is kept.
///
/// `error_of` answers only for patches already generated, so a caller streams
/// toward the answer: select, generate what is new, select again. A patch
/// whose error is not known yet is judged by distance alone.
pub fn select(view: &FarView, error_of: impl Fn(PatchKey) -> Option<f32>) -> Vec<PatchKey> {
    select_walk(view, error_of).patches
}

/// What one walk of [`select`] found: the patches, the ones split on the
/// way to them, and how far the eye may move before any of it can change.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    /// What [`select`] returns.
    pub patches: Vec<PatchKey>,
    /// Every patch the walk split: the ancestors of `patches`, up to the
    /// roots, that were not dropped. The patches a nearer or farther eye
    /// could keep whole (`FarPlan`'s prefetch in the app).
    pub split: Vec<PatchKey>,
    /// **How far the eye may move, in blocks, before the walk could decide
    /// anything differently** -- with the same errors known and the same
    /// hole. Every decision compares a distance from the eye to a box
    /// with a fixed threshold, and such a distance changes by at most what
    /// the eye moves; this is the smallest gap between a distance and its
    /// threshold the walk met (#398's plan A). An eye nearer than this to
    /// `view.eye` selects the same patches.
    pub slack: f64,
}

/// [`select`], with what else the walk found ([`Selection`]). One walk: the
/// patches it returns are `select`'s.
pub fn select_walk(view: &FarView, error_of: impl Fn(PatchKey) -> Option<f32>) -> Selection {
    select_walk_bounded(view, error_of, |_| None)
}

/// The lowest and highest a patch can draw, in blocks, from the maps' bound
/// for its square ([`maps_bound`]), or `None` where it is not known.
pub type Bound = Option<(f64, f64)>;

/// [`select_walk`] with each patch's box as high and as deep as the ground
/// under **it** can be (`bound_of`, [`maps_bound`]) instead of every height
/// the world can have: a patch whose ground is known to lie within a few
/// hundred blocks is inside the voxels' hole, a mountain's is not
/// (#350 decision 7). `None` from `bound_of` is the whole range
/// ([`surface_bounds`]).
pub fn select_walk_bounded(
    view: &FarView,
    error_of: impl Fn(PatchKey) -> Option<f32>,
    bound_of: impl Fn(PatchKey) -> Bound,
) -> Selection {
    let root_level = root_level_for(view.radius);
    let root_size = ((PATCH_QUADS as i64) << root_level) as f64;
    let [ex, _, ez] = view.eye;
    // Every root that can reach within the radius, and one more on every
    // side, which the radius test drops: so which roots are walked never
    // decides anything, and a root coming within reach as the eye moves is
    // one the walk already measured -- its gap to the radius is in the
    // slack. (The range was worked out from the eye truncated to whole
    // blocks, and a root within the radius by less than the eye's fraction
    // of a block was not walked; at the edge of the far terrain, out of
    // sight, but a decision the slack did not know about.)
    let lo = |c: f64| ((c - view.radius) / root_size).floor() as i64 - 1;
    let hi = |c: f64| ((c + view.radius) / root_size).floor() as i64 + 1;
    let mut out = Selection {
        patches: Vec::new(),
        split: Vec::new(),
        slack: f64::INFINITY,
    };
    for x in lo(ex)..=hi(ex) {
        for z in lo(ez)..=hi(ez) {
            walk(
                view,
                &error_of,
                &bound_of,
                PatchKey::new(root_level, x as i32, z as i32),
                &mut out,
            );
        }
    }
    out
}

/// The coarsest level whose patches are at least `radius` wide, so a 3 x 3
/// block of them always covers the view: the level [`select`] starts its
/// walk from, and so the coarsest patch whose error can decide a split.
pub fn root_level_for(radius: f64) -> u32 {
    let mut level = 0;
    while ((PATCH_QUADS as i64) << level) < radius.ceil() as i64 {
        level += 1;
    }
    level
}

fn walk(
    view: &FarView,
    error_of: &impl Fn(PatchKey) -> Option<f32>,
    bound_of: &impl Fn(PatchKey) -> Bound,
    key: PatchKey,
    out: &mut Selection,
) {
    let (min, max) = patch_box(key, bound_of(key));
    // Each threshold below is met by a distance from the eye, so the gap
    // between the two is how far the eye can move before that decision
    // flips: the walk's slack is the smallest of them. A decision the eye
    // cannot move (the hole) has none.
    let ground = ground_distance(view.eye, min, max);
    out.slack = out.slack.min((ground - view.radius).abs());
    if ground > view.radius {
        return;
    }
    if view.hole.is_some_and(|h| h.contains_box(min, max)) {
        return;
    }
    let splittable = key.level > FINEST_LEVEL;
    let d = distance(view.eye, min, max);
    let near_within = view.split_ratio * key.size() as f64;
    let near = d < near_within;
    let children_wide_enough = (key.quad() as f64 / 2.0) >= view.min_quad * d;
    let error = error_of(key);
    let rough = children_wide_enough && error.is_some_and(|e| e as f64 > view.max_error * d);
    if splittable {
        out.slack = out.slack.min((d - near_within).abs());
        if view.min_quad > 0.0 {
            let wide_within = key.quad() as f64 / 2.0 / view.min_quad;
            out.slack = out.slack.min((d - wide_within).abs());
        }
        // An error of 0 is never "rough" at any distance (`e > max_error *
        // d` with `d >= 0`), so it has no threshold to meet.
        if let Some(e) = error.filter(|&e| e > 0.0 && view.max_error > 0.0) {
            out.slack = out.slack.min((d - e as f64 / view.max_error).abs());
        }
    }
    if splittable && (near || rough) {
        out.split.push(key);
        for child in key.children() {
            walk(view, error_of, bound_of, child, out);
        }
    } else {
        out.patches.push(key);
    }
}

/// A patch's box: its square of ground, and every height the terrain can
/// reach.
fn patch_box(key: PatchKey, bound: Bound) -> ([f64; 3], [f64; 3]) {
    let [ox, oz] = key.origin();
    let size = key.size() as f64;
    let (lo, hi) = bound.unwrap_or_else(surface_bounds);
    (
        [ox as f64, lo, oz as f64],
        [ox as f64 + size, hi, oz as f64 + size],
    )
}

/// From `p` to the nearest point of the box.
fn distance(p: [f64; 3], min: [f64; 3], max: [f64; 3]) -> f64 {
    (0..3)
        .map(|a| (min[a] - p[a]).max(p[a] - max[a]).max(0.0).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// The same, across the ground only.
fn ground_distance(p: [f64; 3], min: [f64; 3], max: [f64; 3]) -> f64 {
    [0, 2]
        .iter()
        .map(|&a| (min[a] - p[a]).max(p[a] - max[a]).max(0.0).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// A patch's heights, row by row (`z` outer, `x` inner), [`PATCH_VERTS`] on a
/// side: the top of the ground at each vertex, in blocks.
#[derive(Clone, Debug, PartialEq)]
pub struct PatchHeights {
    pub key: PatchKey,
    pub heights: Vec<f32>,
    pub min: f32,
    pub max: f32,
    /// How far, in blocks, this patch's surface is from the next finer one's,
    /// measured at the middle of every quad and quad edge -- where the finer
    /// patch has a vertex of its own. This is the 99th percentile of those
    /// gaps; [`error_max`](Self::error_max) is the worst. What [`select`]
    /// weighs against `max_error`. Zero at `level` 0.
    ///
    /// The 99th, not the 90th: a mountain is a few percent of a patch, and a
    /// 90th percentile let its worst columns reach 3.9 px while the patch
    /// looked fine (review of #284). Not the maximum either -- that splits
    /// to the floor almost everywhere (`PROPOSAL_FAR_VIEW.md` §3.2).
    pub error: f32,
    /// The worst of the same gaps.
    pub error_max: f32,
    /// What every quad of the patch shows besides its height
    /// ([`QuadGround::of`]), row by row, [`PATCH_QUADS`] on a side.
    pub ground: Vec<QuadGround>,
    /// The top of every quad, in whole blocks ([`quad_top`]), row by row,
    /// [`TOPS_SIDE`] on a side: the patch's own quads and one ring of its
    /// neighbours' around them (the *apron*), so a step on the patch's edge
    /// is as exact as one inside it.
    pub tops: Vec<i32>,
    /// The tilt of a giant canyon's rock under every quad ([`quad_tilts`]),
    /// laid out as [`tops`](Self::tops); empty where no canyon lifts one, and in a
    /// world whose rock lies in layers.
    pub tilts: Vec<Option<i32>>,
    /// The beds its faces show, in a world whose rock lies in layers.
    pub beds: Option<Beds>,
    /// The water top of every quad ([`quad_water`]), laid out as `tops` is,
    /// apron and all: the `y` of the highest block of water among the
    /// columns the quad's top is judged on, or [`DRY`] where none of them
    /// holds water. Not yet whether the quad is water: that is
    /// [`standing`], of this and its top.
    pub water: Vec<i32>,
    /// The patch as blocks: what [`mesh`] makes of `tops` and `water`.
    pub faces: Vec<Face>,
    /// The canyons' rock, whose layers colour the patch's stone where a canyon
    /// lifts the land ([`tilts`](Self::tilts)); `None` in a world without
    /// canyons. Kept for [`mesh_of`](Self::mesh_of): a patch standing in is
    /// meshed again.
    rock: Option<std::sync::Arc<crate::worldgen::canyon::walls::Climb>>,
    /// **Where every quad stands while the patch stands in for something
    /// finer** ([`quad_envelope`]), in whole blocks like `tops`, row by row,
    /// [`PATCH_QUADS`] on a side -- the patch's own quads only: a
    /// neighbour's is its own to raise. Never under the quad's own top.
    /// **Empty from [`generate`]**: a resting patch needs none, and worked
    /// out for every patch it would cost the far worker 30% to 100% more
    /// ([`envelope_of`]). Filled in, by whoever asks for it, when the patch
    /// is to stand in ([`faces_standing_in`](Self::faces_standing_in)).
    pub envelope: Vec<i32>,
    /// The trees whose trunks stand in the patch, each on its quad's top
    /// ([`crate::far_trees::patch_trees`]): what the far terrain draws one
    /// by one (issue #433 item 1). Empty unless the patch was generated
    /// with trees ([`generate_with`]) at a level that draws them.
    pub trees: Vec<FarTree>,
    /// The quads that stand up as a wood (`docs/BIOMES.md` §8.3), laid out as
    /// [`tops`](Self::tops), which holds the top of what stands: per quad that and its
    /// ground's. Empty in a world without woods.
    pub stands: Vec<Option<Wooded>>,
}

/// Quads along one side of [`PatchHeights::tops`]: the patch's own and one
/// more on either side.
pub const TOPS_SIDE: usize = PATCH_QUADS + 2;

/// Up to this width, in blocks, a quad's top is worked out from every one of
/// its columns ([`WorldGen::cell_top`]); wider, from [`TOP_SAMPLES`] squared
/// sample columns. Eight: the width of a cell of the voxel rings' coarsest
/// level, so that where the far terrain meets them a quad and a cell over
/// the same columns have the same top, exactly. **Chosen, not derived**
/// beyond that: an exact top costs a surface height per column, 64 a quad
/// here and four times that for every level above.
pub const EXACT_TOP_QUAD: i64 = 8;

/// Sample columns along a side of a quad wider than [`EXACT_TOP_QUAD`].
/// **Chosen, not derived**: what the height field's own vertices are sampled
/// with ([`FOOTPRINT_SAMPLES`]). A sampled top can miss a peak narrower than
/// the spacing, and a quad's top can stand above its parent's
/// (`measure::a_child_above_its_parent`).
pub const TOP_SAMPLES: i32 = 4;

/// Sample columns along a side of the quads of `key` for their top, and for
/// what the top wears: every column up to [`EXACT_TOP_QUAD`],
/// [`TOP_SAMPLES`] beyond.
fn top_samples(key: PatchKey) -> i32 {
    if key.quad() <= EXACT_TOP_QUAD {
        key.quad() as i32
    } else {
        TOP_SAMPLES
    }
}

/// Sample columns along a side of a quad for what its faces show
/// ([`WorldGen::ground_faces`]): the wall mix and the ambient occlusion.
/// Four up to twice [`EXACT_TOP_QUAD`] (16 blocks, where the far terrain
/// takes over from the voxels' coarsest cells), where a difference in colour
/// is seen side by side; two beyond. **Chosen, not derived**: each sample
/// column costs nine surface heights. Measured by `far_rows_report` in
/// `crates/render/tests/lod_consistency`: at quads of 16 two samples left
/// the tops' colour 3.8/255 off level 0's and the stone share of the walls
/// 2.5 points off on this seed's footprints (the voxel levels hold 3.0 and
/// 1.25); four leave 2.6 and 1.1.
fn face_samples(key: PatchKey) -> i32 {
    if key.quad() <= 2 * EXACT_TOP_QUAD {
        4
    } else {
        2
    }
}

/// **The one place a quad's top is decided** (the seam issue #422 asks for):
/// the height, in whole blocks, of the flat top the quad `(i, j)` of the
/// patch `key` is drawn with -- `-1` and [`PATCH_QUADS`] being its
/// neighbours' nearest quads.
///
/// It is the rule that one ground serves every level (issue #423,
/// [`WorldGen::cell_top_sampled`]): the mean of the level-0 surfaces of the
/// quad's columns, rounded to the block -- and, where the quad holds a
/// summit, the highest mean of its four half-width cells (#437) -- plus one
/// for the top face. So at level 0 a quad's top is its column's, and a
/// level-3 quad's is the level-3 voxel cell's over the same 64 columns, to
/// the block. Nothing here is the far terrain's own: a change to the
/// voxels' rule is a change to this.
pub fn quad_top(gen: &WorldGen, key: PatchKey, i: i32, j: i32) -> i32 {
    let q = key.quad();
    let [ox, oz] = key.origin();
    let (x0, z0) = (ox + i as i64 * q, oz + j as i64 * q);
    gen.cell_top_sampled(x0 as i32, z0 as i32, q as i32, top_samples(key)) + 1
}

/// A quad no column of which holds water, in [`PatchHeights::water`]. The
/// lowest number there is, so that no top is under it ([`standing`]).
pub const DRY: i32 = i32::MIN;

/// How far above its water top a quad of water is drawn, in sixteenths of
/// a block: the top face of its highest block of water, less the drop the
/// voxels draw a water surface with (`cubara_voxel::WATER_SURFACE_DROP_16THS`,
/// issue #341 decision 2) -- so the far water lies where the voxels' does.
pub const WATER_SURFACE_16THS: u32 = 16 - cubara_voxel::WATER_SURFACE_DROP_16THS;

/// **The one place a quad's water is decided** (issue #342 decision 4): the
/// top of the quad `(i, j)` of the patch `key` ([`quad_top`], the same
/// number) and its water top -- the `y` of the highest block of water among
/// the columns that top is judged on, [`DRY`] where none of them holds any.
///
/// From the column record and nothing else (`Column::water_top`,
/// `WorldGen::cell_top_and_water_sampled`): the sea today, and whatever
/// sets a column's water top later -- lakes and rivers -- with no change
/// here. It is a voxel cell's rule (`CellGround::water_top`, the highest
/// among its columns), so the finest far quad and the voxels' coarsest cell
/// over the same 64 columns hold the same water.
pub fn quad_water(gen: &WorldGen, key: PatchKey, i: i32, j: i32) -> (i32, i32) {
    let (top, water, _) = quad_drawn(gen, key, i, j);
    (top, water)
}

/// [`quad_water`], and what the quad draws of the wood on it
/// ([`WorldGen::cell_sampled`]): its ground is then drawn under that alone.
fn quad_drawn(gen: &WorldGen, key: PatchKey, i: i32, j: i32) -> (i32, i32, Option<Stand>) {
    let q = key.quad();
    let [ox, oz] = key.origin();
    let (x0, z0) = (ox + i as i64 * q, oz + j as i64 * q);
    let (top, water, stand) = gen.cell_sampled(x0 as i32, z0 as i32, q as i32, top_samples(key));
    (top + 1, water.unwrap_or(DRY), stand)
}

/// **Where a quad stands, and whether as water** (issue #342): a quad whose
/// top block is under its water top is *wet* -- it is drawn as water, at
/// its water top, and nothing of its ground is drawn at all (far water is
/// opaque: no eye above it sees the bed). Any other quad stands at its top.
///
/// `top` is the quad's top face ([`quad_top`]: one above its top block) and
/// `water` its water top ([`quad_water`]). That is the voxels' rule for a
/// coarse cell (`WorldGen::coarse_open`: a cell holds water exactly where
/// it is drawn under its water).
///
/// A wet quad stands at the `y` of its highest water block and its surface
/// is drawn [`WATER_SURFACE_16THS`] above that -- so a bank beside it,
/// whose wall hangs down to where the water *stands*, reaches under the
/// surface as a bank block's side does in the voxels, and no pixel falls
/// between the two.
pub fn standing(top: i32, water: i32) -> (i32, bool) {
    if top - 1 < water {
        (water, true)
    } else {
        (top, false)
    }
}

/// Sample columns along a side of the quads of `key` for their envelope
/// ([`quad_envelope`]): twice what a quad of the next finer level is judged
/// on ([`top_samples`]), which is every column that level's four quads over
/// this one read between them -- the two samplings are the same grid
/// (`WorldGen::sampling`: the same spacing from the same lead). So every
/// column for a quad up to twice [`EXACT_TOP_QUAD`] (16 blocks, whose
/// children are the voxels' coarsest cells), eight a side beyond.
fn envelope_samples(key: PatchKey) -> i32 {
    match key.level {
        0 => 1,
        level => 2 * top_samples(PatchKey::new(level - 1, 0, 0)),
    }
}

/// **The one place a quad's envelope is decided** (issue #478): the height,
/// in whole blocks, the quad `(i, j)` of the patch `key` is drawn at while
/// its patch stands in for something finer that is not drawn yet -- the
/// highest column top among the columns the next finer level's quads over
/// it are judged on, plus one for the top face, and never under the quad's
/// own top ([`quad_top`], whose own sample columns are others).
///
/// **A stand-in is never lower than what replaces it.** A finer quad's top
/// is a mean of its sample columns, or the mean of a half of them
/// (`WorldGen::top_over_by`), so it is at most its highest sample, and that
/// column is one of this quad's. For a quad of twice [`EXACT_TOP_QUAD`]
/// that is every column: its envelope is `WorldGen::cell_envelope`, the
/// number a late voxel node rises to (`docs/PHASE3_ARCHITECTURE.md` §9.23),
/// and nothing of any finer level stands above it. Wider, it holds against
/// the next finer far level -- the one that replaces it -- and not against
/// a level two or more finer, which reads columns this does not.
pub fn quad_envelope(gen: &WorldGen, key: PatchKey, i: i32, j: i32) -> i32 {
    let top = if gen.wood().is_some() {
        let (top, _, stand) = quad_drawn(gen, key, i, j);
        stand.map_or(top, |stand| stand.top + 1)
    } else {
        // Without its water, which is not asked here and costs a pass over the columns.
        quad_top(gen, key, i, j)
    };
    highest_sample(gen, key, i, j).max(top)
}

/// **The envelope of every quad of the patch `key`** ([`quad_envelope`]),
/// row by row: what [`PatchHeights::envelope`] holds once asked for. The
/// expensive part of standing in -- 256 column tops a quad at quads of 16 --
/// kept out of [`generate`] and run by whoever finds a patch is to stand in.
pub fn envelope_of(gen: &WorldGen, key: PatchKey) -> Vec<i32> {
    let gen = &patch_gen(gen, key);
    let mut envelope = Vec::with_capacity(PATCH_QUADS * PATCH_QUADS);
    for j in 0..PATCH_QUADS as i32 {
        for i in 0..PATCH_QUADS as i32 {
            envelope.push(quad_envelope(gen, key, i, j));
        }
    }
    envelope
}

/// The highest column top among the quad's envelope samples
/// ([`envelope_samples`]), plus one for the top face: [`quad_envelope`]
/// before the quad's own top is held against it.
fn highest_sample(gen: &WorldGen, key: PatchKey, i: i32, j: i32) -> i32 {
    let q = key.quad();
    let [ox, oz] = key.origin();
    let (x0, z0) = (ox + i as i64 * q, oz + j as i64 * q);
    WorldGen::top_over_by(
        crate::worldgen::TopRule::Max,
        &|x, z| gen.column_top(x, z),
        x0 as i32,
        z0 as i32,
        q as i32,
        envelope_samples(key),
    ) + 1
}

/// [`QuadGround::surface`] of the land's grass on a canyon's lush floor, where
/// [`LUSH_TREES`](crate::LUSH_TREES) times as many trees stand.
pub const LUSH: u8 = SurfaceId::LUSH.0;

/// What a quad's faces show besides their height, from what level 0 shows
/// over the same ground ([`WorldGen::ground_faces`]), in 255ths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QuadGround {
    /// What the quad's top wears: the share of it that is the surface
    /// block's top, and that is soil; the rest is stone. All of it the
    /// surface block, but for a quad that shows the floor of a pit
    /// ([`WorldGen::top_layer`]): all soil, or all stone.
    pub top: [u8; 2],
    /// How open level 0's top faces are to the sky.
    pub top_open: u8,
    /// **The wall on the quad's side `d`**
    /// ([`crate::worldgen::GROUND_DIRECTIONS`]): the share of level 0's risers
    /// facing that way that is the surface block's side, and that is soil; the
    /// rest is stone. A wall stands for the ground from the middle of the
    /// higher quad to the middle of the lower, so these are the risers of this
    /// quad's columns **and of the quad's beside it on that side**, each as
    /// much as there is of them ([`Risers`]).
    pub sides: [[u8; 2]; 4],
    /// Per direction, how open those risers are.
    pub side_open: [u8; 4],
    /// The share of the columns the top is judged on that a tree may grow
    /// on, in 255ths ([`WorldGen::top_cover`]): how densely the quad is
    /// wooded, against ground where every column may grow one. What the
    /// far terrain tints a top by where its trees are no longer drawn one by
    /// one (issue #433 item 1). 0 in a world without trees.
    pub trees: u8,
    /// **The ground the quad wears** ([`WorldGen::top_wears`],
    /// `docs/BIOMES.md` §10): whose colours the surface's and the soil's share of
    /// [`top`](Self::top) and [`sides`](Self::sides) are drawn in, and how close
    /// its trees stand. Bare rock is not named here: it is the stone's share, in
    /// the face's own colour of rock.
    pub surface: u8,
}

impl QuadGround {
    /// Ground with nothing known about it: open, and the surface block's
    /// side all the way down.
    pub const PLAIN: QuadGround = QuadGround {
        top: [255, 0],
        top_open: 255,
        sides: [[255, 0]; 4],
        side_open: [255; 4],
        trees: 0,
        surface: 0,
    };

    /// What a wet quad shows ([`standing`]): none of its ground is drawn.
    /// Its faces are water's ([`Face::water`]), open to the sky; `mesh`
    /// puts the quad's own trees on its top.
    pub const WATER: QuadGround = QuadGround {
        top: [0, 0],
        top_open: 255,
        sides: [[0, 0]; 4],
        side_open: [255; 4],
        trees: 0,
        surface: 0,
    };

    /// **The one place a face's material and occlusion are decided**, on
    /// this side of the renderer: level 0's own faces over the quad's
    /// columns, by [`WorldGen::ground_faces`] -- so a wall is the mix of
    /// surface, soil and stone that level 0's risers facing its way are, by
    /// depth below each column's *own* surface (issue #423 decision 2), and
    /// not by how tall the wall is.
    ///
    /// **This is the quad by itself.** A wall between two quads shows the
    /// risers facing its way of both of them ([`Risers::stand_wall`]), which
    /// [`generate_with`] puts in [`sides`](Self::sides) after every quad has
    /// been asked: that is decision 2 in its meaning -- level 0's risers
    /// facing the wall's way, of all the ground the wall stands for. By the
    /// higher quad alone, the lip of a cliff (a meadow with steps of one
    /// block) dressed the whole drop to the quad beside it in turf.
    ///
    /// Where level 0 has no riser facing a direction among the sampled
    /// columns of either, a wall facing it takes the mix of all four
    /// directions of this quad together, and the surface block's side if
    /// there is no riser at all.
    ///
    /// **The top wears what a voxel cell's top wears** over the same
    /// columns ([`WorldGen::top_layer`], the voxels' `top_block`): what
    /// level 0 shows from above one of them, picked by the cell's hash --
    /// the surface block, or a pit's floor in the share the columns are pit.
    /// `top` is the quad's own ([`quad_top`]): the hash is the cell's, and a
    /// cell is its place and its top.
    ///
    /// **How wooded the quad is** ([`trees`](Self::trees)) is read off the
    /// same columns, in the same pass ([`WorldGen::top_cover`]), for a
    /// world with trees (`blocks`).
    ///
    /// **How much of a wide quad's top is bare rock** its own fall says, to the tops of
    /// the four quads `beside` it ([`WorldGen::bare_rock`], `docs/BIOMES.md` §10).
    pub fn of(
        gen: &WorldGen,
        key: PatchKey,
        [i, j]: [i32; 2],
        top: i32,
        beside: [i32; 4],
        blocks: Option<TerrainBlocks>,
    ) -> Self {
        Self::with_risers(gen, key, [i, j], top, beside, blocks).0
    }

    /// [`of`](Self::of), and the quad's own [`Risers`].
    fn with_risers(
        gen: &WorldGen,
        key: PatchKey,
        [i, j]: [i32; 2],
        top: i32,
        beside: [i32; 4],
        blocks: Option<TerrainBlocks>,
    ) -> (Self, Risers) {
        use crate::worldgen::GroundLayer;
        let q = key.quad();
        let [ox, oz] = key.origin();
        let (x0, z0) = (ox + i as i64 * q, oz + j as i64 * q);
        // `top - 1`: the top block, which the top face is one above.
        let cover = gen.top_wears(
            x0 as i32,
            z0 as i32,
            q as i32,
            top_samples(key),
            top - 1,
            blocks,
        );
        let unit = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        // A wide quad's bare rock is a share of its top: what a canyon bares, and
        // what the quad's fall does of the land's own.
        let bare_top = gen.bare_rock(q as i32, beside) * cover.sloping;
        let loose = unit(1.0 - cover.bare - bare_top);
        let wears = match cover.layer {
            GroundLayer::Surface => [loose, 0],
            GroundLayer::Soil => [0, loose],
            GroundLayer::Stone => [0, 0],
        };
        let faces = gen.ground_faces(x0 as i32, z0 as i32, q as i32, face_samples(key));
        let all: [f32; 3] = [0, 1, 2].map(|l| faces.sides.iter().map(|s| s[l]).sum());
        let total: f32 = all.iter().sum();
        let mix = |surface: f32, soil: f32| [unit(surface), unit(soil)];
        let fallback = if total > 0.0 {
            mix(all[0] / total, all[1] / total)
        } else {
            mix(1.0, 0.0)
        };
        let sides = [0, 1, 2, 3].map(|d| {
            match (
                faces.share(d, GroundLayer::Surface),
                faces.share(d, GroundLayer::Soil),
            ) {
                (Some(surface), Some(soil)) => mix(surface, soil),
                _ => fallback,
            }
        });
        let ground = QuadGround {
            top: wears,
            top_open: unit(faces.top_open),
            sides,
            side_open: faces.side_open.map(unit),
            trees: unit(cover.trees * (1.0 - bare_top)),
            surface: cover.surface.0,
        };
        (ground, Risers::new(&faces))
    }
}

/// Level 0's risers over one quad's columns, per direction: how much of them
/// is the surface block's side, how much is soil, how much there is of them
/// (in block faces, as sampled), and their openness summed over that. The
/// rest of the area is stone.
#[derive(Clone, Copy, Debug)]
struct Risers([[f32; 4]; 4]);

impl Risers {
    fn new(faces: &crate::worldgen::GroundFaces) -> Self {
        Self([0, 1, 2, 3].map(|d| {
            let [surface, soil, stone] = faces.sides[d];
            let all = surface + soil + stone;
            [surface, soil, all, faces.side_open[d] * all]
        }))
    }

    /// Those of the quad `(i, j)` in the ring round the patch `key`, whose
    /// ground is another patch's: sampled as that patch samples them, so
    /// that the two agree on the wall between them.
    fn beyond(gen: &WorldGen, key: PatchKey, [i, j]: [i32; 2]) -> Self {
        let q = key.quad();
        let [ox, oz] = key.origin();
        let (x0, z0) = ((ox + i as i64 * q) as i32, (oz + j as i64 * q) as i32);
        Self::new(&gen.ground_faces(x0, z0, q as i32, face_samples(key)))
    }

    /// **The one place a wall between two quads is decided**: on its side
    /// `d`, `ground` shows the risers facing that way of its own quad (`self`)
    /// and of the quad beside it there (`beyond`), by how much of them there
    /// is. No threshold: on an even slope both say the same; at a lip the
    /// cliff's faces outweigh the few steps of turf above it. Where the quad
    /// beside has none, `ground` stays the quad's own.
    fn stand_wall(&self, beyond: &Risers, d: usize, ground: &mut QuadGround) {
        if beyond.0[d][2] == 0.0 {
            return;
        }
        let [surface, soil, all, open] = [0, 1, 2, 3].map(|k| self.0[d][k] + beyond.0[d][k]);
        let unit = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        ground.sides[d] = [unit(surface / all), unit(soil / all)];
        ground.side_open[d] = unit(open / all);
    }
}
/// Samples per axis averaged into one vertex's height, at most.
const FOOTPRINT_SAMPLES: i64 = 4;

/// What a patch is generated with besides its ground (issue #433 item 1):
/// the world's trees -- its blocks with the oak, `TerrainBlocks::with_oak` --
/// and the coarsest patch level whose trees are drawn one by one. Every
/// patch then knows how wooded each quad is ([`QuadGround::trees`]); those
/// of `up_to_level` and finer also carry their trees
/// ([`PatchHeights::trees`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WithTrees {
    pub blocks: TerrainBlocks,
    pub up_to_level: u32,
}

/// How far beyond the quads a patch draws (and the tops of its neighbours'
/// nearest quads) its columns are read, in blocks, besides half a quad: the
/// footprint offsets, a face's neighbours, a tree's cell. **Chosen, not
/// derived**; a column outside the view panics, so a test that is short of it
/// fails loudly.
const PATCH_READ_MARGIN: i64 = 160;

/// `gen` for the one patch `key`: its surface is the ground the patch's quads
/// are drawn from ([`WorldGen::lod`]), read from **one view** of the regions
/// of its area -- a patch of quads of 512 reads map level 2, from 2,048 map
/// level 1, a handful of regions instead of thousands. The tops, the
/// envelope, the faces, the top layer and the water of a quad all read it.
fn patch_gen(gen: &WorldGen, key: PatchKey) -> WorldGen {
    patch_gen_for(gen, key, key.quad())
}

/// Whether the patches' next finer level (half the quad) is drawn from other ground
/// than the quad's own: another map level, or the carved ground of the rivers
/// against the plain ([`WorldGen::far_quad_is_carved`]). The error against it is
/// then measured in its own generator ([`patch_gen_for`]), and [`prepare`] makes
/// what it reads.
fn finer_reads_other_ground(q: i64) -> bool {
    let (q, half) = (q as i32, q as i32 / 2);
    lod_level(half) != lod_level(q)
        || WorldGen::far_quad_is_carved(half) != WorldGen::far_quad_is_carved(q)
}

/// [`patch_gen`] over the area of `key`, for quads `read` blocks wide: the
/// patch's own, or the next finer level's, which the error is measured against.
/// Where it reads the ground of the voxels it works each column out once
/// ([`WorldGen::remembering`]): a top, the faces beside it and its ground ask the
/// same ones over and over.
fn patch_gen_for(gen: &WorldGen, key: PatchKey, read: i64) -> WorldGen {
    let (min, max) = patch_area(key);
    gen.lod(read as i32, min, max).remembering()
}

/// The columns a patch's generator is made for: its own, a quad's rim and
/// [`PATCH_READ_MARGIN`] or another quad round them. **Every column a patch
/// reads lies in here**: one outside is answered as a column by itself, by
/// another rule than a wide quad's where a canyon lifts the land -- its whole
/// walls, and the land under them made for it.
fn patch_area(key: PatchKey) -> ([i32; 2], [i32; 2]) {
    let q = key.quad();
    let [ox, oz] = key.origin();
    // The top of a quad of the ring reads the ring round *it* (a cell's top
    // asks whether the cells beside it hold a higher column): two quads out.
    let m = (q / 2 + PATCH_READ_MARGIN).max(q);
    let (lo, hi) = (-q - m, (PATCH_QUADS as i64 + 2) * q + m);
    (
        [(ox + lo) as i32, (oz + lo) as i32],
        [(ox + hi) as i32, (oz + hi) as i32],
    )
}

/// The heights of `key`, from the generator: [`generate_with`] without
/// trees -- a world drawn as bare ground beyond the voxels.
pub fn generate(gen: &WorldGen, key: PatchKey) -> PatchHeights {
    generate_with(gen, key, None)
}

/// Make the regions the patch `key` reads before a worker starts it
/// ([`WorldGen::prepare`]): its square, the margin its generator is made
/// with, at its own quad width.
pub fn prepare(gen: &WorldGen, key: PatchKey) {
    let (min, max) = patch_area(key);
    gen.prepare(min, max, key.quad() as i32);
    // Where the next finer level reads another map level, the patch's error
    // against it does too ([`finer_gap`]): made here, by the list, rather than
    // on this worker in the middle of the job.
    let half = (key.quad() / 2) as i32;
    if half >= 1 && finer_reads_other_ground(key.quad()) {
        gen.prepare(min, max, half);
    }
}

/// The heights of `key`, from the generator, with the world's trees when
/// `trees` says so ([`WithTrees`]).
///
/// Each vertex stands for a quad's width of ground around it, and its height
/// is the mean top of that ground, sampled on a grid of at most
/// [`FOOTPRINT_SAMPLES`] a side. A single column would alias: at a 256-block
/// quad, one sample decides whether a vertex is on the peak or beside it, and
/// the answer changes as the patch moves. At `level` 0 a vertex is one
/// column, taken exactly.
pub fn generate_with(gen: &WorldGen, key: PatchKey, trees: Option<WithTrees>) -> PatchHeights {
    let gen = &patch_gen(gen, key);
    let q = key.quad();
    let [ox, oz] = key.origin();
    let mut heights = Vec::with_capacity(PATCH_VERTS * PATCH_VERTS);
    for j in 0..PATCH_VERTS as i64 {
        for i in 0..PATCH_VERTS as i64 {
            heights.push(footprint_mean(gen, ox + i * q, oz + j * q, q));
        }
    }
    let mut tops = Vec::with_capacity(TOPS_SIDE * TOPS_SIDE);
    let mut water = Vec::with_capacity(TOPS_SIDE * TOPS_SIDE);
    let mut stands = Vec::new();
    for j in -1..=PATCH_QUADS as i32 {
        for i in -1..=PATCH_QUADS as i32 {
            let (top, wet, stand) = quad_drawn(gen, key, i, j);
            tops.push(top);
            water.push(wet);
            // Without trees asked for, the bare ground.
            if gen.wood().is_some() && trees.is_some() {
                let square = [(ox, i), (oz, j)].map(|(o, k)| ((o + k as i64 * q) / q) as i32);
                stands.push(stand.map(|stand| Wooded {
                    stand,
                    ground: top,
                    shade: crate::far_wood::row_of(
                        stand.whose,
                        match q == i64::from(SQUARE) {
                            true => gen.shade_in(square),
                            false => 0,
                        },
                    ),
                }));
            }
        }
    }
    let mut ground = Vec::with_capacity(PATCH_QUADS * PATCH_QUADS);
    let mut risers = Vec::with_capacity(PATCH_QUADS * PATCH_QUADS);
    for j in 0..PATCH_QUADS as i32 {
        for i in 0..PATCH_QUADS as i32 {
            let at = (j + 1) as usize * TOPS_SIDE + (i + 1) as usize;
            // A wet quad's too: at rest none of it is drawn (`mesh` shows
            // water's, `QuadGround::WATER`), but a quad standing in on its
            // envelope may stand out of its water, and then wears it.
            let beside = GROUND_DIRECTIONS.map(|[dx, dz]| {
                tops[at.wrapping_add_signed((dz * TOPS_SIDE as i32 + dx) as isize)]
            });
            let blocks = trees.map(|t| t.blocks);
            let (own, of_it) = QuadGround::with_risers(gen, key, [i, j], tops[at], beside, blocks);
            ground.push(own);
            risers.push(of_it);
        }
    }
    stand_walls(gen, key, &tops, &water, &stands, &risers, &mut ground);
    let min = heights.iter().copied().fold(f32::INFINITY, f32::min);
    let max = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let (error_max, error) = if q < 2 {
        (0.0, 0.0)
    } else {
        // What the finer patch draws there is read from the map level it
        // reads, which at the two switches is not this patch's own.
        if finer_reads_other_ground(q) {
            finer_gap(&patch_gen_for(gen, key, q / 2), &heights, ox, oz, q)
        } else {
            finer_gap(gen, &heights, ox, oz, q)
        }
    };
    let beds = Beds::of(gen, key, &tops, &water, &ground);
    // The ground is worked out: from here on the tops are those of what stands on it.
    for (top, stand) in tops.iter_mut().zip(&stands) {
        if let Some(wooded) = stand {
            *top = wooded.stand.top + 1;
        }
    }
    let tilts = match beds {
        Some(_) => Vec::new(),
        None => quad_tilts(gen, key),
    };
    let mut patch = PatchHeights {
        key,
        heights,
        min,
        max,
        error,
        error_max,
        ground,
        tops,
        water,
        faces: Vec::new(),
        envelope: Vec::new(),
        trees: Vec::new(),
        rock: gen.rock().cloned(),
        tilts,
        beds,
        stands,
    };
    patch.faces = patch.mesh_of(&patch.tops);
    if let Some(t) = trees.filter(|t| key.level <= t.up_to_level) {
        let stands = |at: usize| patch.stands.get(at).copied().flatten().is_some();
        patch.trees = crate::far_trees::patch_trees(gen, key, &patch.tops, t.blocks, stands);
    }
    patch
}

/// **Every quad's four walls**, from its risers and those of the quad beside
/// it ([`Risers::stand_wall`]). `tops` are the ground's, `stands` what stands
/// on it, `risers` and `ground` the patch's own quads'.
///
/// A neighbour that stands in water does not count: its risers are the bed's.
/// A quad of the ring round the patch is read only where the patch's quad is
/// drawn higher than it: elsewhere the wall between them has no height, or is
/// the other patch's.
fn stand_walls(
    gen: &WorldGen,
    key: PatchKey,
    tops: &[i32],
    water: &[i32],
    stands: &[Option<Wooded>],
    risers: &[Risers],
    ground: &mut [QuadGround],
) {
    const N: i32 = PATCH_QUADS as i32;
    let at = |i: i32, j: i32| (j + 1) as usize * TOPS_SIDE + (i + 1) as usize;
    let inside = |i: i32, j: i32| (0..N).contains(&i) && (0..N).contains(&j);
    let wet = |i: i32, j: i32| standing(tops[at(i, j)], water[at(i, j)]).1;
    // Where the quad is drawn: on its wood where it has one.
    let height = |i: i32, j: i32| {
        let wooded = stands.get(at(i, j)).copied().flatten();
        let top = wooded.map_or(tops[at(i, j)], |w| w.stand.top + 1);
        standing(top, water[at(i, j)]).0
    };
    for j in 0..N {
        for i in 0..N {
            let k = (j * N + i) as usize;
            for (d, [dx, dz]) in GROUND_DIRECTIONS.into_iter().enumerate() {
                let (a, b) = (i + dx, j + dz);
                if wet(a, b) {
                    continue;
                }
                let beyond = if inside(a, b) {
                    risers[(b * N + a) as usize]
                } else if !wet(i, j) && height(i, j) > height(a, b) {
                    Risers::beyond(gen, key, [a, b])
                } else {
                    continue;
                };
                risers[k].stand_wall(&beyond, d, &mut ground[k]);
            }
        }
    }
}

/// **The tilt of a giant canyon's rock under each quad**, 1/256 block
/// (`docs/PHASE3_ARCHITECTURE.md` §12.21.9; [`WorldGen::rock_tilt`] at the
/// quad's middle column), the patch's own quads and the ring round them, laid
/// out as [`PatchHeights::tops`]; `None` for a quad no canyon lifts. Empty
/// where no canyon lifts any of them.
fn quad_tilts(gen: &WorldGen, key: PatchKey) -> Vec<Option<i32>> {
    if gen.rock().is_none() {
        return Vec::new();
    }
    let q = key.quad();
    let [ox, oz] = key.origin();
    let middle = |o: i64, k: i64| (o + k * q + q / 2) as i32;
    let quads = -1..=PATCH_QUADS as i64;
    let tilts: Vec<_> = quads
        .clone()
        .flat_map(|j| quads.clone().map(move |i| (i, j)))
        .map(|(i, j)| gen.rock_tilt(middle(ox, i), middle(oz, j)))
        .map(|tilt| tilt.map(|tilt| tilt as i32))
        .collect();
    if tilts.iter().all(Option::is_none) {
        return Vec::new();
    }
    tilts
}

/// The mean top of the ground in a `q`-block square centred on `(x, z)`,
/// sampled on a grid of at most [`FOOTPRINT_SAMPLES`] a side.
fn footprint_mean(gen: &WorldGen, x: i64, z: i64, q: i64) -> f32 {
    // The test land has no lattice to count by: it is sampled as it was, on a
    // grid of up to [`FOOTPRINT_SAMPLES`] (the old land whole, frozen).
    let samples = if gen.on_test_land() {
        q.clamp(1, FOOTPRINT_SAMPLES)
    } else {
        footprint_samples(q)
    };
    footprint_mean_with(gen, x, z, q, samples)
}

/// Samples a side for a footprint of `q` blocks: **what the fitted ground can
/// show, not what `q` could hold.** The ground has no shape narrower than its
/// map level's node spacing, and the fit smooths over five nodes, so one
/// sample per two spacings (a mean of a near-plane over a square is its value
/// in the middle) -- at most [`FOOTPRINT_SAMPLES`], at least two up to a quad
/// of 64, and the old `q` itself (every column of a quad up to
/// [`EXACT_TOP_QUAD`], where the far terrain meets the voxels) below that. `footprint_samples_report`
/// measures it against the old 4 x 4: at most 0.15 px at the far end of what a
/// quad of that width is drawn at, a quarter of the one pixel the selection
/// allows (0.25 px), for 16 fits a vertex becoming 1 to 4. **One definition**:
/// the vertices, the gaps against the finer level and the test that measures
/// both read it.
fn footprint_samples(q: i64) -> i64 {
    use crate::worldgen::map::maps::lod_level;
    use crate::worldgen::map::SPACING;
    if q <= EXACT_TOP_QUAD {
        return q.clamp(1, FOOTPRINT_SAMPLES);
    }
    let cells = (q / SPACING[lod_level(q as i32)] as i64).clamp(1, FOOTPRINT_SAMPLES);
    (cells / 2).max(if q <= 64 { 2 } else { 1 })
}

/// [`footprint_mean`] on a grid of `samples` a side.
fn footprint_mean_with(gen: &WorldGen, x: i64, z: i64, q: i64, samples: i64) -> f32 {
    let step = q.max(1) / samples;
    let offset = |s: i64| s * step + step / 2 - q / 2;
    let mut sum = 0i64;
    for a in 0..samples {
        for b in 0..samples {
            sum += gen.surface_height((x + offset(a)) as i32, (z + offset(b)) as i32) as i64;
        }
    }
    // `+ 1`: the top face of the surface block.
    sum as f32 / (samples * samples) as f32 + 1.0
}

/// The gaps between what this patch draws and the vertex the next finer
/// patch has there: at every vertex (where the finer one averages half the
/// ground), at the middle of every quad edge, and at the middle of every quad.
fn finer_gap(gen: &WorldGen, heights: &[f32], ox: i64, oz: i64, q: i64) -> (f32, f32) {
    let h = |i: usize, j: usize| heights[j * PATCH_VERTS + i];
    let half = q / 2;
    let mut gaps = Vec::with_capacity(3 * PATCH_VERTS * PATCH_VERTS);
    let mut check = |x: i64, z: i64, blend: f32| {
        gaps.push((footprint_mean(gen, x, z, half) - blend).abs());
    };
    for j in 0..PATCH_VERTS {
        for i in 0..PATCH_VERTS {
            let (x, z) = (ox + i as i64 * q, oz + j as i64 * q);
            // The finer patch has a vertex here too, averaged over half the
            // ground: a peak narrower than a quad shows up here, not between
            // vertices (found in review of #284 -- 3.9 times the p90 gap).
            check(x, z, h(i, j));
            if i < PATCH_QUADS {
                check(x + half, z, (h(i, j) + h(i + 1, j)) / 2.0);
            }
            if j < PATCH_QUADS {
                check(x, z + half, (h(i, j) + h(i, j + 1)) / 2.0);
            }
            if i < PATCH_QUADS && j < PATCH_QUADS {
                let centre = (h(i, j) + h(i + 1, j) + h(i, j + 1) + h(i + 1, j + 1)) / 4.0;
                check(x + half, z + half, centre);
            }
        }
    }
    gaps.sort_by(f32::total_cmp);
    (gaps[gaps.len() - 1], gaps[gaps.len() * 99 / 100])
}

/// Everything a one-shot caller needs -- a screenshot, the bench, a golden
/// test: select, generate what is new, select again, until nothing new is
/// asked for. The patches drawn, in [`select`]'s order.
///
/// On one thread. A live game streams instead, spreading the same loop over
/// frames and workers; a one-shot caller has one frame to be right in.
pub fn build(gen: &WorldGen, view: &FarView) -> Vec<PatchHeights> {
    build_with(gen, view, None)
}

/// [`build`], every patch generated [`generate_with`] `trees`.
pub fn build_with(gen: &WorldGen, view: &FarView, trees: Option<WithTrees>) -> Vec<PatchHeights> {
    let mut have = std::collections::HashMap::new();
    build_where(gen, view, trees, &mut have, |_| true)
        .iter()
        .filter_map(|k| have.remove(k))
        .collect()
}

/// [`build`]'s loop for the patches `wanted` lets through, generating into
/// (and from) `have`, each [`generate_with`] `trees`: the keys of those it
/// selects, in [`select`]'s order. A split reads only the patch's own error
/// and its ancestors' -- which hold its ground, so `wanted` passes them too
/// when it passes by ground -- so every patch it selects is one [`build`]
/// selects. For a test that draws a part of the view (`cubara-app`'s
/// `strip_standin`).
pub fn build_where(
    gen: &WorldGen,
    view: &FarView,
    trees: Option<WithTrees>,
    have: &mut std::collections::HashMap<PatchKey, PatchHeights>,
    wanted: impl Fn(PatchKey) -> bool,
) -> Vec<PatchKey> {
    loop {
        let keys = select(view, |k| have.get(&k).map(|p| p.error));
        let new: Vec<PatchKey> = keys
            .iter()
            .copied()
            .filter(|&k| wanted(k) && !have.contains_key(&k))
            .collect();
        if new.is_empty() {
            return keys.into_iter().filter(|&k| wanted(k)).collect();
        }
        for k in new {
            have.insert(k, generate_with(gen, k, trees));
        }
    }
}

/// Which way a [`Face`] looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FaceDir {
    /// A quad's flat top.
    Top,
    /// A wall, by the direction it faces: the side of the higher of two
    /// neighbouring tops, looking out over the lower.
    PosX,
    NegX,
    PosZ,
    NegZ,
}

/// One rectangle of a patch drawn as blocks: a flat top, or a wall.
///
/// In quads from the patch's low corner, so every corner is on the lattice
/// of `2^level` blocks. A top spans `i0..i1` by `j0..j1` at height `top`. A
/// wall stands on one quad line -- `i0 == i1` for one facing along x,
/// `j0 == j1` for one facing along z -- runs along the other axis, and hangs
/// from `top` down to [`bottom`](Self::bottom).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Face {
    pub dir: FaceDir,
    pub i0: u8,
    pub j0: u8,
    pub i1: u8,
    pub j1: u8,
    /// The height of a top, or of a wall's upper edge, in blocks.
    pub top: i32,
    /// A wall: how many blocks of step it shows -- the difference between
    /// the two tops it stands between, exactly. Zero for a top, and for a
    /// wall on the patch's edge whose neighbour is no lower.
    pub rise: u32,
    /// A wall on the patch's own edge: the step down to the neighbouring
    /// patch's quad as this level sees it (the apron), and the patch's skirt
    /// below that, because the neighbour drawn may be of another level and
    /// its top there a little different ([`PatchHeights::skirt_blocks`]).
    pub border: bool,
    /// The share of the face, in 255ths, that is the surface block (its side
    /// on a wall, its top on a top) and that is soil; the rest is stone. A
    /// wall's is [`QuadGround::sides`] for the quad it belongs to and the
    /// way it faces; a top's is [`QuadGround::top`].
    pub mix: [u8; 2],
    /// How open the face is to the sky, in 255ths ([`QuadGround`]).
    pub open: u8,
    /// A top: how wooded its quads are ([`QuadGround::trees`]). Zero for a
    /// wall: a tree stands on a top.
    pub trees: u8,
    /// **The face is water** (issue #342): the top of a wet quad
    /// ([`standing`]), or a wall of one -- the side of its water, where the
    /// quad beside it stands lower, and along the patch's edge. `top` is
    /// then the quad's water top and the face's upper edge is drawn
    /// [`WATER_SURFACE_16THS`] above it; a wall's lower edge is where
    /// [`bottom`](Self::bottom) says, as any wall's. It shows water, open
    /// to the sky: `mix` and `open` are [`QuadGround::WATER`]'s. A top's
    /// `trees` are still the quad's: a tree that stands in the water is
    /// drawn standing in it by the voxels, and tints the far water as it
    /// would the ground (`a_fading_wood_keeps_its_colour_out_to_20_km`).
    pub water: bool,
    /// **The colour of the face's stone** (§12.21.9): 0 for plain stone, else
    /// one more than the index into `cubara_voxel::rock::ROCKS` of the
    /// rock the face shows -- the layer of its top block for a top,
    /// and for a wall the one layer it lies in ([`mesh_rock`] cuts a wall at
    /// the bands' edges). Always 0 for a face that shows no stone, and for
    /// water.
    pub rock: u8,
    /// **The ground the face wears** ([`QuadGround::surface`], a [`SurfaceId`]): 0 for
    /// the land's own, and for a face that shows nothing of another's own.
    pub surface: u8,
    /// How much of the mean of all rock is in that colour, of
    /// [`MEAN_WHOLE`](crate::far_rock::MEAN_WHOLE) (`docs/ROCK_LAYERS.md` §3); the rest
    /// is the rock's own. A far face in rock that winds covers more beds than one, and
    /// this is how it shows their mean colour. 0 at a canyon, whose beds lie straight
    /// and are drawn one by one.
    pub mean: u8,
}

impl Face {
    /// A wall's lower edge, in blocks, for a patch whose skirt is `skirt`
    /// deep. A top's own height.
    pub fn bottom(&self, skirt: i32) -> i32 {
        self.top - self.rise as i32 - if self.border { skirt } else { 0 }
    }
}

/// No face crosses a line of this many blocks, on either ground axis, and a
/// top that touches one is a single quad deep: a chunk.
///
/// The voxel rings' box -- the hole the far terrain leaves -- has its sides
/// on chunk edges (`node::covered_box_3d`: whole nodes of the schedule's
/// coarsest level, 128 blocks in the game and as little as one chunk for a
/// small bench or test scene), and the join there
/// (`cubara_render::far::join`) works on the first quad inside the box. A
/// face merged across the side, or a wide one against it, would be half in
/// the hole and half out. So the mesher keeps to the lines everywhere, since
/// any of them can be the box's side next.
///
/// A quad a chunk wide or wider (level 4 and up) is a cell of its own: it
/// merges with nothing. That costs little, measured: on the generated
/// terrain more than half of all quad edges carry a step at every level, and
/// two tops merge only if they are as open to the sky as each other, so
/// there is next to nothing to merge (`measure::blocks_against_smooth`).
pub const JOIN_GRID: i64 = 16;

/// What may merge with what: two quads are in the same group when one face
/// may cover both. Within a [`JOIN_GRID`] cell that is its inner quads
/// together, each of its four edge rows on its own, and each corner quad
/// alone.
fn merge_groups(key: PatchKey) -> Vec<u32> {
    // Quads a cell; a quad wider than a cell is one itself.
    let n = (JOIN_GRID / key.quad()).max(1);
    // Where a quad is in its cell along one axis: the cell, and whether it
    // is the cell's first (1) or last (2) quad, or neither (0).
    let along = |patch: i32, k: usize| {
        let g = patch as i64 * PATCH_QUADS as i64 + k as i64;
        let (cell, at) = (g.div_euclid(n), g.rem_euclid(n));
        let cell = (cell - (patch as i64 * PATCH_QUADS as i64).div_euclid(n)) as u32;
        let edge = if at == 0 {
            1
        } else if at == n - 1 {
            2
        } else {
            0
        };
        (cell, edge)
    };
    let mut groups = Vec::with_capacity(PATCH_QUADS * PATCH_QUADS);
    for j in 0..PATCH_QUADS {
        for i in 0..PATCH_QUADS {
            let ((ci, ei), (cj, ej)) = (along(key.x, i), along(key.z, j));
            groups.push(if ei != 0 && ej != 0 {
                // A corner quad: alone.
                0x8000_0000 | (j * PATCH_QUADS + i) as u32
            } else {
                ci | cj << 6 | ei << 12 | ej << 14
            });
        }
    }
    groups
}

/// Whether quad lines `k` and `k + 1` along one axis of a patch at `patch`
/// on its level's grid are in the same [`JOIN_GRID`] cell -- whether a wall
/// may run across the quad line between them.
fn same_cell(key: PatchKey, patch: i32, k: usize) -> bool {
    let n = (JOIN_GRID / key.quad()).max(1);
    let g = patch as i64 * PATCH_QUADS as i64 + k as i64;
    g.div_euclid(n) == (g + 1).div_euclid(n)
}

/// **A patch as blocks** (issue #422): from the tops of its quads and of the
/// ring of neighbours around them (`tops`, [`TOPS_SIDE`] a side, as
/// [`PatchHeights::tops`]) and their water tops (`water`, laid out the same,
/// [`PatchHeights::water`]), the faces a voxel mesher would make of the same
/// columns.
///
/// - **Where a quad stands** is [`standing`]'s to say: at its top, or --
///   a wet quad, issue #342 -- at its water top, as water. Everything below
///   is by where the quads stand, so water is meshed by the rules ground is.
/// - **Tops.** Every quad is flat where it stands. Neighbours of the same
///   height that wear the same and are as open to the sky merge into one
///   rectangle, greedily, row by row -- within the limits of [`JOIN_GRID`].
///   Water merges with water of the same level, and never with ground.
/// - **Walls.** Wherever two neighbouring quads are drawn at different
///   heights there is a wall standing on the line between them, belonging
///   to the higher and facing the lower, exactly as tall as the step between
///   where the two stand. Between two quads of ground that is the `k`
///   blocks their tops differ by. A bank over water hangs down to where the
///   water stands, [`WATER_SURFACE_16THS`] under its surface; water over
///   lower water, or over ground no higher than it stands, has a wall of
///   its own, water's ([`Face::water`]). Between two quads of one water
///   there is none. Walls in a row with the same top and the same height
///   merge.
/// - **The edge.** Along the patch's own edge every quad has a wall facing
///   out, whether or not the neighbour is lower: what the skirt was. It
///   shows the step down to the neighbour's quad as this level knows it,
///   and hangs a skirt's depth below that ([`Face::border`]). Both patches
///   on an edge draw one, back to back; whichever is higher covers the step.
///
/// Every coordinate is a whole number of quads and blocks, so the faces of
/// one patch meet exactly, and so do those of two patches of one level.
/// Deterministic: the faces come out tops first, then the walls facing along
/// x line by line, then those along z.
pub fn mesh(key: PatchKey, tops: &[i32], water: &[i32], ground: &[QuadGround]) -> Vec<Face> {
    mesh_rock(key, tops, water, ground, None)
}

/// **The most faces one patch has.** A mesh without rock has at most 3,136: a
/// top a quad, and a wall on every quad line beside every quad, both ways. A
/// canyon's rock cuts a wall at its bands' edges ([`mesh_rock`]), so a patch
/// over one has more; [`mesh_rock`] keeps it under this. Chosen, not derived:
/// twice what the walls of the test canyons reach
/// (`canyon::tests_far::a_canyons_patches_have_room_for_their_faces`), and the
/// renderer's `FAR_MAX_FACES`.
pub const PATCH_MAX_FACES: usize = 16_384;

/// **The tallest one wall face says**: what the renderer's thirteen bits of a
/// face's rise hold (`FarFace::pack`; `docs/BIOMES.md` §10). The world spans
/// more, 10,596 blocks from the deepest sea floor to the highest ground, so a
/// wall taller than this is drawn as faces one above the other.
pub const FACE_MAX_RISE: u32 = 8_191;

/// Put `face` in `faces`, as more than one where it is too tall for one: from
/// the top down, only the lowest keeping `border`, for the skirt hangs from the
/// wall's foot.
fn push_face(faces: &mut Vec<Face>, mut face: Face) {
    while face.rise > FACE_MAX_RISE {
        faces.push(Face {
            rise: FACE_MAX_RISE,
            border: false,
            ..face
        });
        face.top -= FACE_MAX_RISE as i32;
        face.rise -= FACE_MAX_RISE;
    }
    faces.push(face);
}

/// Which ground a face that shows the share `mix` of the surface block and of soil
/// names, on a quad that wears `surface`: none (0) where it shows nothing of that
/// ground's own. The soil under a ground every world has is the land's own, so such a
/// one is named only for its surface block.
fn named(mix: [u8; 2], surface: u8) -> u8 {
    let biomes = surface >= SurfaceId::COMMON.0;
    let shown = mix[0] > 0 || (biomes && mix[1] > 0);
    if shown {
        surface
    } else {
        0
    }
}

/// Whether a face that shows the share `mix` of the surface block and of soil shows
/// any stone.
pub(crate) fn shows_stone(mix: [u8; 2]) -> bool {
    u32::from(mix[0]) + u32::from(mix[1]) < 255
}

/// [`mesh`] in a world with the giant canyons' rock (§12.21.9), or with its rock in
/// layers (`docs/ROCK_LAYERS.md` §3). Where the [`Rock`] is known and a face shows
/// stone, **a top wears what its top block shows, and a wall is cut at the bands'
/// edges** into one face a band, each in that band's colour. Which rock stands behind a
/// wall `Rock::wall` says: not always that of the quad it hangs from. Only the lowest of
/// a cut wall's faces keeps `border`: the skirt hangs from the wall's foot. With `rock`
/// `None`, or where no quad has rock, the faces are [`mesh`]'s to the bit.
///
/// **Never more than [`PATCH_MAX_FACES`]**: a patch whose cut walls would go
/// over it draws each wall whole, in the colour of its top block. No land of
/// the game comes near that; without the rule such a patch could not be drawn
/// at all.
pub fn mesh_rock(
    key: PatchKey,
    tops: &[i32],
    water: &[i32],
    ground: &[QuadGround],
    rock: Option<Rock>,
) -> Vec<Face> {
    let faces = mesh_walls(key, tops, water, ground, rock, true);
    if faces.len() <= PATCH_MAX_FACES {
        return faces;
    }
    mesh_walls(key, tops, water, ground, rock, false)
}

/// [`mesh_rock`], its walls of rock cut at the bands' edges (`cut`) or whole.
fn mesh_walls(
    key: PatchKey,
    tops: &[i32],
    water: &[i32],
    ground: &[QuadGround],
    rock: Option<Rock>,
    cut: bool,
) -> Vec<Face> {
    assert_eq!(tops.len(), TOPS_SIDE * TOPS_SIDE, "a patch's tops");
    assert_eq!(water.len(), TOPS_SIDE * TOPS_SIDE, "a patch's water tops");
    assert_eq!(ground.len(), PATCH_QUADS * PATCH_QUADS, "a patch's ground");
    const N: usize = PATCH_QUADS;
    // By quad, -1 and N being the apron: where it stands, and whether as
    // water.
    let stand = |i: i32, j: i32| {
        let at = (j + 1) as usize * TOPS_SIDE + (i + 1) as usize;
        standing(tops[at], water[at])
    };
    // What a quad of the patch shows: its ground's, or water's -- with the
    // trees that stand in it, which the voxels draw standing in theirs.
    let shows = |i: usize, j: usize| {
        if stand(i as i32, j as i32).1 {
            QuadGround {
                trees: ground[j * N + i].trees,
                ..QuadGround::WATER
            }
        } else {
            ground[j * N + i]
        }
    };
    let groups = merge_groups(key);
    let mut faces = Vec::new();
    if let Some(Rock::Canyons { tilts, .. }) = rock {
        assert_eq!(tilts.len(), TOPS_SIDE * TOPS_SIDE, "a patch's tilts");
    }
    // What a quad's top shows of the rock: the colour of its top block.
    let top_rock = |i: usize, j: usize| {
        let quad = [i as i32, j as i32];
        let (top, wet) = stand(quad[0], quad[1]);
        rock.filter(|_| !wet && shows_stone(shows(i, j).top))
            .and_then(|rock| rock.top(quad, top - 1))
            .unwrap_or((0, 0))
    };

    // Tops: the widest run of equal quads along x, then as many equal rows
    // of it along z as there are.
    let mut done = [false; N * N];
    let same = |a: usize, b: usize, done: &[bool]| {
        let (ga, gb) = (shows(a % N, a / N), shows(b % N, b / N));
        !done[b]
            && groups[a] == groups[b]
            && ga.top == gb.top
            && ga.top_open == gb.top_open
            && ga.trees == gb.trees
            && ga.surface == gb.surface
            && top_rock(a % N, a / N) == top_rock(b % N, b / N)
            && stand((a % N) as i32, (a / N) as i32) == stand((b % N) as i32, (b / N) as i32)
    };
    for j in 0..N {
        for i in 0..N {
            let first = j * N + i;
            if done[first] {
                continue;
            }
            let mut w = 1;
            while i + w < N && same(first, first + w, &done) {
                w += 1;
            }
            let mut d = 1;
            while j + d < N && (0..w).all(|k| same(first, (j + d) * N + i + k, &done)) {
                d += 1;
            }
            for dj in 0..d {
                for di in 0..w {
                    done[(j + dj) * N + i + di] = true;
                }
            }
            let (top, water) = stand(i as i32, j as i32);
            let shown = shows(i, j);
            let (rock, mean) = top_rock(i, j);
            faces.push(Face {
                dir: FaceDir::Top,
                i0: i as u8,
                j0: j as u8,
                i1: (i + w) as u8,
                j1: (j + d) as u8,
                top,
                rise: 0,
                border: false,
                mix: shown.top,
                open: shown.top_open,
                trees: shown.trees,
                water,
                rock,
                mean,
                surface: named(shown.top, shown.surface),
            });
        }
    }

    // Walls. `along_x`: the walls facing along x, standing on the lines of
    // constant x and running along z; otherwise the other way round.
    for along_x in [true, false] {
        let (patch_run, pos, neg) = if along_x {
            (key.z, FaceDir::PosX, FaceDir::NegX)
        } else {
            (key.x, FaceDir::PosZ, FaceDir::NegZ)
        };
        // What the quad `at` along the run, on the low (`false`) or high
        // side of `line`, shows on a wall facing `dir`: the wall is that
        // quad's.
        let shown = |line: i32, k: usize, high: bool, dir: FaceDir| {
            let (across, other) = if high {
                (line, line - 1)
            } else {
                (line - 1, line)
            };
            let quad = |across: i32| match along_x {
                true => (across, k as i32),
                false => (k as i32, across),
            };
            let ((i, j), (oi, oj)) = (quad(across), quad(other));
            let g = shows(i as usize, j as usize);
            let d = dir as usize - 1;
            // The rock only where the wall shows it: two walls that show
            // none merge as they did.
            let (stands, wet) = stand(i, j);
            let lower = stand(oi, oj).0 < stands;
            let rock = rock
                .filter(|_| !wet && shows_stone(g.sides[d]))
                .and_then(|rock| rock.wall([i, j], [oi, oj], lower));
            // (A side has no trees: lush grass is grass there.)
            let surface = match named(g.sides[d], g.surface) {
                LUSH => 0,
                surface => surface,
            };
            ((g.sides[d], surface), g.side_open[d], rock)
        };
        for line in 0..=N as i32 {
            // The wall on this line beside quad `k` of the run, if any:
            // (direction, top, rise, border, water, what it shows).
            let wall = |k: usize| {
                let (below, above) = if along_x {
                    (stand(line - 1, k as i32), stand(line, k as i32))
                } else {
                    (stand(k as i32, line - 1), stand(k as i32, line))
                };
                // Which of the two is drawn higher: where it stands, and of
                // two that stand level the water, whose surface is drawn a
                // part of a block above where it stands.
                let higher =
                    |a: (i32, bool), b: (i32, bool)| a.0 > b.0 || (a.0 == b.0 && a.1 && !b.1);
                if line == 0 {
                    // This patch's quad is the one above the line.
                    let rise = (above.0 - below.0).max(0) as u32;
                    let shown = shown(line, k, true, neg);
                    Some((neg, above.0, rise, true, above.1, shown))
                } else if line == N as i32 {
                    let rise = (below.0 - above.0).max(0) as u32;
                    let shown = shown(line, k, false, pos);
                    Some((pos, below.0, rise, true, below.1, shown))
                } else if higher(below, above) {
                    let rise = (below.0 - above.0) as u32;
                    let shown = shown(line, k, false, pos);
                    Some((pos, below.0, rise, false, below.1, shown))
                } else if higher(above, below) {
                    let rise = (above.0 - below.0) as u32;
                    let shown = shown(line, k, true, neg);
                    Some((neg, above.0, rise, false, above.1, shown))
                } else {
                    None
                }
            };
            let mut k = 0;
            while k < N {
                let Some(this) = wall(k) else {
                    k += 1;
                    continue;
                };
                let (dir, top, rise, border, water, ((mix, surface), open, rock)) = this;
                let foot = top - rise as i32;
                // The wall goes on along the run where the next is the same one.
                let goes_on = |next: usize| {
                    let Some(next) = wall(next) else {
                        return false;
                    };
                    let (.., (shows, next_open, next_rock)) = next;
                    (next.0, next.1, next.2, next.3, next.4) == (dir, top, rise, border, water)
                        && (shows, next_open) == ((mix, surface), open)
                        && match (rock, next_rock) {
                            (None, None) => true,
                            (Some(rock), Some(next)) => {
                                rock.is_alike(&next, [foot.min(top - 1), top - 1])
                            }
                            _ => false,
                        }
                };
                let mut end = k + 1;
                while end < N && same_cell(key, patch_run, end - 1) && goes_on(end) {
                    end += 1;
                }
                let (line, k0, k1) = (line as u8, k as u8, end as u8);
                let (i0, j0, i1, j1) = if along_x {
                    (line, k0, line, k1)
                } else {
                    (k0, line, k1, line)
                };
                let face = |top: i32, rise: u32, border: bool, (rock, mean): (u8, u8)| Face {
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
                    trees: 0,
                    water,
                    rock,
                    surface,
                    mean,
                };
                match rock {
                    // A border's wall with no rise is there for its skirt
                    // alone: the layer of the block under its foot. One that
                    // is not cut wears its top block's.
                    Some(rock) if rise == 0 || !cut => {
                        push_face(&mut faces, face(top, rise, border, rock.band(top - 1).0));
                    }
                    // Rock: one face a layer, from the top down.
                    Some(rock) => {
                        let mut y = top - 1;
                        loop {
                            let (shown, lowest) = rock.band(y);
                            let lowest = lowest.max(foot);
                            let last = lowest == foot;
                            let rise = (y + 1 - lowest) as u32;
                            push_face(&mut faces, face(y + 1, rise, border && last, shown));
                            if last {
                                break;
                            }
                            y = lowest - 1;
                        }
                    }
                    None => push_face(&mut faces, face(top, rise, border, (0, 0))),
                }
                k = end;
            }
        }
    }
    faces
}

impl PatchHeights {
    /// The top of the quad `(i, j)`, in whole blocks; `-1` and
    /// [`PATCH_QUADS`] are the neighbouring patches' nearest quads.
    pub fn top(&self, i: i32, j: i32) -> i32 {
        self.tops[(j + 1) as usize * TOPS_SIDE + (i + 1) as usize]
    }

    /// The water top the quad `(i, j)` is drawn at, where it is drawn as
    /// water ([`standing`]): `None` for a quad of ground. `-1` and
    /// [`PATCH_QUADS`] are the neighbouring patches' nearest quads.
    pub fn water_at(&self, i: i32, j: i32) -> Option<i32> {
        let (stands, wet) = self.stands(i, j);
        wet.then_some(stands)
    }

    /// Where the quad `(i, j)` stands, in whole blocks, and whether as
    /// water ([`standing`]): its top, or its water top. `-1` and
    /// [`PATCH_QUADS`] are the neighbouring patches' nearest quads.
    pub fn stands(&self, i: i32, j: i32) -> (i32, bool) {
        let at = (j + 1) as usize * TOPS_SIDE + (i + 1) as usize;
        standing(self.tops[at], self.water[at])
    }

    /// Whether [`envelope`](Self::envelope) is filled in
    /// ([`envelope_of`]): a patch cannot stand in without.
    pub fn has_envelope(&self) -> bool {
        self.envelope.len() == PATCH_QUADS * PATCH_QUADS
    }

    /// The quad `(i, j)`'s top while the patch stands in
    /// ([`envelope`](Self::envelope)); the patch's own quads only.
    pub fn envelope_top(&self, i: i32, j: i32) -> i32 {
        debug_assert!(self.has_envelope(), "the envelope was not asked for");
        self.envelope[j as usize * PATCH_QUADS + i as usize]
    }

    /// **The patch as blocks while it stands in for something finer** (issue
    /// #478): [`mesh`] of its tops with every quad `raised` picks standing
    /// on its envelope instead -- all of them for a patch drawn in place of
    /// its finer ones, those of the strip for one drawn in place of the
    /// voxels' nodes there. The one mesher makes it, so it is closed as the
    /// resting patch is: a wall wherever two tops differ, as tall as the
    /// step.
    ///
    /// The apron stays the neighbours' resting tops. A wall on the patch's
    /// edge is drawn by both patches, each down to the other's quad as it
    /// knows it; down to the neighbour's *resting* top it closes the step
    /// whether the neighbour stands in or not, since a neighbour standing in
    /// is no lower than that.
    pub fn faces_standing_in(&self, raised: impl Fn(i32, i32) -> bool) -> Vec<Face> {
        let mut tops = self.tops.clone();
        for j in 0..PATCH_QUADS as i32 {
            for i in 0..PATCH_QUADS as i32 {
                if raised(i, j) {
                    tops[(j + 1) as usize * TOPS_SIDE + (i + 1) as usize] = self.envelope_top(i, j);
                }
            }
        }
        self.mesh_of(&tops)
    }

    /// [`mesh_rock`] of this patch standing on `tops`: its own water, ground
    /// and rock.
    pub fn mesh_of(&self, tops: &[i32]) -> Vec<Face> {
        let canyons = self.rock.as_ref().filter(|_| !self.tilts.is_empty());
        let rock = match &self.beds {
            Some(beds) => Some(Rock::Layers(beds)),
            None => canyons.map(|rock| Rock::Canyons {
                stack: rock.stack(),
                tilts: &self.tilts,
            }),
        };
        let faces = mesh_rock(self.key, tops, &self.water, &self.ground, rock);
        if self.stands.is_empty() {
            return faces;
        }
        crate::far_wood::clad(self.key, faces, tops, &self.stands)
    }

    /// [`skirt`](Self::skirt) in whole blocks, rounded up: how far a wall on
    /// the patch's edge hangs below the step it shows.
    pub fn skirt_blocks(&self) -> i32 {
        self.skirt().ceil() as i32
    }

    /// How far the patch's skirt drops below its edge, in blocks: enough to
    /// cover the gap to a neighbour two levels coarser (a split for roughness
    /// can put one there), whose edge is a straight line across four of this
    /// patch's quads -- a slope of one block per block opens at most that --
    /// plus this patch's own worst gap to its finer self.
    pub fn skirt(&self) -> f32 {
        4.0 * self.key.quad() as f32 + self.error_max
    }

    /// The drawn surface at block column `(x, z)`: the bilinear blend of the
    /// four vertices around it, which is what the rasterizer draws between
    /// them (to within the diagonal each quad is split along).
    pub fn height_at(&self, x: f64, z: f64) -> f64 {
        let [ox, oz] = self.key.origin();
        let q = self.key.quad() as f64;
        let fx = ((x - ox as f64) / q).clamp(0.0, PATCH_QUADS as f64);
        let fz = ((z - oz as f64) / q).clamp(0.0, PATCH_QUADS as f64);
        let (i, j) = (
            (fx.floor() as usize).min(PATCH_QUADS - 1),
            (fz.floor() as usize).min(PATCH_QUADS - 1),
        );
        let (tx, tz) = (fx - i as f64, fz - j as f64);
        let h = |i: usize, j: usize| self.heights[j * PATCH_VERTS + i] as f64;
        let top = h(i, j) * (1.0 - tx) + h(i + 1, j) * tx;
        let bottom = h(i, j + 1) * (1.0 - tx) + h(i + 1, j + 1) * tx;
        top * (1.0 - tz) + bottom * tz
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;

    const SEED: u64 = 0x005E_ED00_00C0_FFEE;

    /// A face names its quad's ground where it shows something of that ground's own.
    /// The soil under a ground every world has is the land's own, so a face that shows
    /// soil alone names it only on a ground of the biomes.
    #[test]
    fn a_face_names_the_ground_it_shows_something_of() {
        let (common, of_a_biome) = (1, SurfaceId::COMMON.0);
        assert_eq!(named([255, 0], common), common);
        assert_eq!(named([0, 255], common), 0);
        assert_eq!(named([255, 0], of_a_biome), of_a_biome);
        assert_eq!(named([0, 255], of_a_biome), of_a_biome);
        assert_eq!(named([0, 0], of_a_biome), 0);
    }

    /// A near patch asks its columns for their height and again for what stands beside
    /// them and on them: its generator remembers each (`patch_gen_for`), or every one
    /// is worked out over and over.
    #[test]
    fn a_near_patch_works_each_column_out_once() {
        let gen = crate::WorldGen::new(SEED);
        for level in [1, 3, 4] {
            let key = PatchKey::new(level, 0, 0);
            let job = patch_gen_for(&gen, key, key.quad());
            assert_eq!(job.columns_worked_out(), Some(0), "level {level}");
        }
    }

    /// 1080p, the 60° field of view the camera uses, quads of 8 px.
    fn ratio() -> f64 {
        split_ratio_for(8.0, 1080.0, 60f64.to_radians())
    }

    fn view(eye: [f64; 3], radius: f64) -> FarView {
        FarView {
            eye,
            split_ratio: ratio(),
            max_error: PIXEL,
            min_quad: 2.0 * PIXEL,
            radius,
            hole: None,
        }
    }

    /// One pixel at 1080p with a 60° field of view, in radians.
    const PIXEL: f64 = std::f64::consts::FRAC_PI_3 / 1080.0;

    /// **[`build_where`] selects what [`build`] does, of the patches it lets
    /// through**: let through only the patches over one quarter of the
    /// ground, it selects the patches of [`build`]'s selection over that
    /// quarter -- each split by its own error and its ancestors', which
    /// hold its ground and so are let through too -- and generates nothing
    /// else. Not vacuous: the quarter's selection is split for roughness
    /// somewhere (it differs from the selection by distance alone).
    ///
    /// At the ground's corners in the game's world, the pits first, until one
    /// is split for its roughness, and at least [`CORNERS`]. The selection
    /// reads a patch's error and nothing else of its world, so more worlds
    /// show it nothing new: until 2026-12-23 this walked every corner of two
    /// worlds, 36 minutes of a CI run, most of it making the second's land.
    #[test]
    fn building_a_part_of_the_view_selects_what_building_it_all_does() {
        const CORNERS: usize = 3;
        let gen = WorldGen::new(SEED);
        let corners = crate::worldgen::tests::ground_corners(&gen);
        let mut split_somewhere = false;
        for (tried, &(mx, mz)) in corners.iter().rev().enumerate() {
            if split_somewhere && tried >= CORNERS {
                break;
            }
            // Wide quads, out to 2 km: few patches, some split for roughness. The
            // eye is 90 over a corner of the ground, found by rule: where
            // the ground is rough depends on the maps.
            let eye = [
                mx as f64 + 8.0,
                gen.surface_height(mx, mz) as f64 + 90.0,
                mz as f64 + 8.0,
            ];
            let view = FarView {
                split_ratio: split_ratio_for(32.0, 1080.0, std::f64::consts::FRAC_PI_3),
                max_error: 4.0 * PIXEL,
                min_quad: 8.0 * PIXEL,
                ..view(eye, 2_000.0)
            };
            let whole: Vec<PatchKey> = build(&gen, &view).iter().map(|p| p.key).collect();
            // The part is the quarter of the view beyond the corner, +x +z.
            let quarter = |k: PatchKey| {
                let [x, z] = k.origin();
                x + k.size() > mx as i64 && z + k.size() > mz as i64
            };
            let mut have = HashMap::new();
            let part = build_where(&gen, &view, None, &mut have, quarter);
            let expected: Vec<PatchKey> = whole.iter().copied().filter(|&k| quarter(k)).collect();
            assert_eq!(part, expected);
            assert!(
                have.keys().all(|&k| quarter(k)),
                "a patch outside the part was generated"
            );
            let by_distance: Vec<PatchKey> = select(&view, |_| None)
                .into_iter()
                .filter(|&k| quarter(k))
                .collect();
            split_somewhere |= part != by_distance;
        }
        assert!(
            split_somewhere,
            "nothing at any of the ground's corners was split for its roughness"
        );
    }

    /// **No ground any level draws stands outside [`ground_range`]**: every
    /// far face's top and every wall's foot, at quads of 8 to 64 over the
    /// pitted mountains, the spawn and a valley, and every column's top
    /// there. Whether the strip can be stood in for is judged by it
    /// (`cubara-app`'s `far_streaming::standin_keys`), so a top outside it
    /// would let a stand-in draw ground the voxels' box does not hold.
    #[test]
    fn every_top_stands_in_the_ground_range() {
        let gen = WorldGen::new(SEED);
        let (lo, hi) = ground_range();
        let (mut lowest, mut highest) = (f64::INFINITY, f64::NEG_INFINITY);
        for (x, z) in [(-848, 4832), (0, 0), (2_000, -3_000), (-6_000, 1_500)] {
            for level in FINEST_LEVEL..=6 {
                let patch = generate(&gen, PatchKey::containing(level, x, z));
                for f in &patch.faces {
                    for y in [f.top as f64, (f.top - f.rise as i32) as f64] {
                        lowest = lowest.min(y);
                        highest = highest.max(y);
                    }
                }
            }
            for dz in (-256..256).step_by(4) {
                for dx in (-256..256).step_by(4) {
                    let y = gen.column_top(x as i32 + dx, z as i32 + dz) as f64 + 1.0;
                    lowest = lowest.min(y);
                    highest = highest.max(y);
                }
            }
        }
        assert!(
            lo <= lowest && highest <= hi,
            "tops from {lowest} to {highest}, outside {lo}..={hi}"
        );
        // Its top is the highest surface's top face, as the far terrain's
        // patches are assumed to span before their heights are known.
        assert_eq!(hi, surface_bounds().1, "the highest top");
    }

    /// What a streaming caller does: select, generate what is new, select
    /// again, until nothing new is asked for.
    pub(super) fn converge(
        gen: &WorldGen,
        view: &FarView,
    ) -> (Vec<PatchKey>, HashMap<PatchKey, PatchHeights>) {
        let mut have: HashMap<PatchKey, PatchHeights> = HashMap::new();
        loop {
            let keys = select(view, |k| have.get(&k).map(|p| p.error));
            let new: Vec<PatchKey> = keys
                .iter()
                .copied()
                .filter(|k| !have.contains_key(k))
                .collect();
            if new.is_empty() {
                return (keys, have);
            }
            // A selection that never settles fails here rather than running
            // until somebody notices (a broken distance splits to level 0).
            assert!(
                have.len() < 20_000,
                "{} patches and still asking",
                have.len()
            );
            for k in new {
                have.insert(k, generate(gen, k));
            }
        }
    }

    /// Which selected patch covers each ground cell of `cell` blocks.
    fn coverage(keys: &[PatchKey], cell: i64, lo: i64, hi: i64) -> HashMap<(i64, i64), usize> {
        let mut map: HashMap<(i64, i64), usize> = HashMap::new();
        for k in keys {
            let [ox, oz] = k.origin();
            let s = k.size();
            let mut x = (ox.max(lo)).div_euclid(cell) * cell;
            while x < (ox + s).min(hi) {
                let mut z = (oz.max(lo)).div_euclid(cell) * cell;
                while z < (oz + s).min(hi) {
                    if x >= ox && z >= oz {
                        *map.entry((x, z)).or_default() += 1;
                    }
                    z += cell;
                }
                x += cell;
            }
        }
        map
    }

    #[test]
    fn a_ratio_gives_quads_of_the_asked_size() {
        // 8 px at 1080p / 60 degrees: a pixel is 0.97 mrad, a quad 7.8 mrad.
        let r = ratio();
        let quad_angle = 1.0 / (r * PATCH_QUADS as f64);
        let pixel = 60f64.to_radians() / 1080.0;
        assert!(
            (quad_angle / pixel - 8.0).abs() < 1e-9,
            "{}",
            quad_angle / pixel
        );
    }

    /// Every patch drawn, other than the finest, is at least `split_ratio`
    /// widths away -- so none of its quads looks wider than asked. This is
    /// the pixel bound the proposal's criterion rests on (§3.1).
    #[test]
    fn no_quad_is_drawn_wider_than_asked() {
        for eye in [[8.0, 40.0, 8.0], [8.0, 300.0, 8.0], [8.0, 3000.0, 8.0]] {
            let v = view(eye, 262_144.0);
            for key in select(&v, |_| None) {
                // The finest patches are the join's: never finer than the
                // voxel rings' coarsest cell, so as wide as they are.
                if key.level <= FINEST_LEVEL {
                    continue;
                }
                let (min, max) = patch_box(key, None);
                let d = distance(eye, min, max);
                let angle = key.quad() as f64 / d;
                let limit = 1.0 / (v.split_ratio * PATCH_QUADS as f64);
                assert!(
                    angle <= limit * (1.0 + 1e-9),
                    "{key:?} from {eye:?}: quad {angle} rad, limit {limit}"
                );
            }
        }
    }

    /// The patches tile the ground: every cell within the radius belongs to
    /// exactly one of them.
    #[test]
    fn the_patches_tile_the_ground_exactly_once() {
        let eye = [8.0, 300.0, 8.0];
        let radius = 20_000.0;
        let keys = select(&view(eye, radius), |_| None);
        // Cells of 512 blocks, out to where the view certainly reaches. A
        // multiple of the cell, so the cells checked are the cells counted.
        let reach = 12_288;
        let map = coverage(&keys, 512, -reach, reach);
        for x in (-reach..reach).step_by(512) {
            for z in (-reach..reach).step_by(512) {
                let n = map.get(&(x, z)).copied().unwrap_or(0);
                assert_eq!(n, 1, "cell ({x}, {z}) covered {n} times");
            }
        }
    }

    /// Neighbouring patches differ by at most one level, which is what lets
    /// a vertex on a shared edge blend toward its coarser neighbour without a
    /// crack (the geomorphing in `PROPOSAL_FAR_VIEW.md` §3.2).
    #[test]
    fn neighbours_differ_by_at_most_one_level() {
        // By distance alone. A split for roughness can put a fine patch next
        // to a coarse one two levels up; the skirts cover that edge, and the
        // error bound keeps what it hides under a pixel.
        let keys = select(&view([8.0, 40.0, 8.0], 60_000.0), |_| None);
        // Level of each 32-block cell along both axes through the eye, and a
        // diagonal line, sampled finely enough to see every boundary.
        let level_at = |x: i64, z: i64| {
            keys.iter()
                .find(|k| {
                    let [ox, oz] = k.origin();
                    (ox..ox + k.size()).contains(&x) && (oz..oz + k.size()).contains(&z)
                })
                .map(|k| i64::from(k.level))
        };
        for line in [(1, 0), (0, 1), (1, 1)] {
            let mut prev: Option<i64> = None;
            for t in (-50_000i64..50_000).step_by(32) {
                let here = level_at(t * line.0, t * line.1);
                if let (Some(a), Some(b)) = (prev, here) {
                    assert!(
                        (a - b).abs() <= 1,
                        "levels {a} and {b} meet at {t} on {line:?}"
                    );
                }
                prev = here;
            }
        }
    }

    /// **A far patch reads the ground in bulk**: where its quads sample the
    /// lattice densely it is read from one tile of the patch's area, and at no
    /// level does it read a column on its own or open more than one view for
    /// its own width (two at a switch, the finer level's for the error).
    #[test]
    fn a_far_patch_reads_its_ground_in_bulk() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let maps = gen.maps().clone();
        for level in [3u32, 4, 6, 9] {
            let key = PatchKey::containing(level, 0, 0);
            prepare(&gen, key);
            let (s0, v0) = (maps.single_reads(), maps.views_opened());
            let patch_gen = patch_gen(&gen, key);
            if key.quad() <= 16 {
                let fits = patch_gen
                    .tile_fits()
                    .expect("a dense patch is read from a tile");
                let (min, max) = patch_area(key);
                let side = ((max[0] - min[0]) / 4 + 4) as usize;
                assert!(fits <= side * side, "level {level}: {fits} fits");
            }
            generate_with(&gen, key, None);
            assert_eq!(maps.single_reads() - s0, 0, "level {level}: single reads");
            assert!(maps.views_opened() - v0 <= 3, "level {level}: views");
        }
    }

    /// **A lake far away is drawn as water** (the lakes' half of #355): over the
    /// largest lake of map level 0 on seed 1000, at every level of far quads, the
    /// quads well inside the lake are water standing at the lake's top. Before the
    /// lakes reached the quads wider than a tile's lattice, a lake was bare ground at
    /// its water's height from 64 blocks up: no water, no pit.
    #[test]
    fn a_far_lake_is_water_at_its_top() {
        use crate::worldgen::map::cache::RegionKey;
        use crate::worldgen::map::maps::Maps;
        let seed = 1000u64;
        let gen = WorldGen::with_maps(
            seed ^ crate::worldgen::CONTINENT_SEED_MIX,
            Maps::with_lakes(seed),
        );
        let mut lakes = Vec::new();
        for rz in -1..=1 {
            for rx in -1..=1 {
                for l in gen.maps().made(RegionKey::new(0, rx, rz)).lakes.iter() {
                    if l.level == 0 && !l.dry {
                        lakes.push(*l);
                    }
                }
            }
        }
        lakes.sort_by(|a, b| b.r.total_cmp(&a.r));
        let l = lakes[0];
        let top = crate::worldgen::hydro::lake_top(&l)
            .unwrap()
            .div_euclid(256);
        for level in 5..=9u32 {
            let key = PatchKey::containing(level, l.x as i64, l.z as i64);
            prepare(&gen, key);
            let patch = generate(&gen, key);
            let q = key.quad();
            let [ox, oz] = key.origin();
            let (mut inside, mut wet) = (0, 0);
            for j in 0..PATCH_QUADS as i32 {
                for i in 0..PATCH_QUADS as i32 {
                    let (cx, cz) = (ox + (i as i64 * q + q / 2), oz + (j as i64 * q + q / 2));
                    if l.sdf(cx as f64, cz as f64) >= -3.0 * q as f64
                        || gen.maps().ground(cx as i32, cz as i32) < 0
                    {
                        continue;
                    }
                    inside += 1;
                    let at = (j + 1) as usize * TOPS_SIDE + (i + 1) as usize;
                    let (y, is_water) = standing(patch.tops[at], patch.water[at]);
                    wet += (is_water && y == crate::SEA_LEVEL + top) as u32;
                }
            }
            println!("quad {q}: {wet} of {inside} quads well inside the lake are water at its top");
            assert!(
                inside >= if level < 9 { 20 } else { 1 },
                "level {level}: {inside} quads inside"
            );
            assert_eq!(wet, inside, "level {level}");
        }
    }

    /// How far a footprint mean on fewer samples lies from the one on the old 4 x 4,
    /// per quad width, on mountains, a shore and plains (`--ignored --nocapture`).
    #[test]
    #[ignore = "a measurement; prints its table"]
    fn footprint_samples_report() {
        use crate::worldgen::map::maps::lod_level;
        use crate::worldgen::map::SPACING;
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let places = [
            ("mountains", -13_000i64, -11_250i64),
            ("shore", 22_672, -22_672),
            ("plains", 8_000, -4_000),
        ];
        for q in [32i64, 64, 128, 256, 512, 1024, 2048, 4096] {
            let sp = SPACING[lod_level(q as i32)] as i64;
            let cells = (q / sp).clamp(1, 4);
            for (name, per) in [
                ("one a cell", cells),
                ("one a two cells", (cells / 2).max(1)),
                ("the rule", footprint_samples(q)),
            ] {
                let mut errs: Vec<f64> = Vec::new();
                for (_, px, pz) in places {
                    let area = [px as i32 - 2048, pz as i32 - 2048];
                    gen.maps().prepare(
                        area,
                        [area[0] + 4 * q as i32 + 4096, area[1] + 4 * q as i32 + 4096],
                        q as i32,
                    );
                    let g = gen.lod(
                        q as i32,
                        [area[0], area[1]],
                        [area[0] + 20 * q as i32, area[1] + 20 * q as i32],
                    );
                    for j in 0..12 {
                        for i in 0..12 {
                            let (x, z) = (
                                area[0] as i64 + 4 * q + i * q,
                                area[1] as i64 + 4 * q + j * q,
                            );
                            let a = footprint_mean_with(&g, x, z, q, q.clamp(1, FOOTPRINT_SAMPLES));
                            let b = footprint_mean_with(&g, x, z, q, per);
                            errs.push(f64::from((a - b).abs()));
                        }
                    }
                }
                errs.sort_by(f64::total_cmp);
                let (p99, max) = (errs[errs.len() * 99 / 100], errs[errs.len() - 1]);
                // At the farthest a quad of this width is still drawn: a pixel is q/4 blocks.
                eprintln!(
                    "SAMPLES q {q:5} {name}: {per} a side, p99 {p99:.2} max {max:.2} blocks = {:.3} / {:.3} px at the far end",
                    p99 * 4.0 / q as f64,
                    max * 4.0 / q as f64
                );
            }
        }
    }

    #[test]
    fn nothing_is_selected_inside_the_hole() {
        let hole = Hole {
            min: [-1024.0, -512.0, -1024.0],
            max: [1024.0, 512.0, 1024.0],
        };
        let keys = select(
            &FarView {
                hole: Some(hole),
                ..view([8.0, 40.0, 8.0], 20_000.0)
            },
            |_| None,
        );
        assert!(!keys.is_empty());
        for k in &keys {
            let (min, max) = patch_box(*k, None);
            assert!(
                !hole.contains_box(min, max),
                "{k:?} lies wholly in the hole"
            );
        }
        // And something still covers the hole's edge, where the rings end.
        let map = coverage(&keys, 64, 960, 1088);
        assert!(map.contains_key(&(1024, 1024)), "a gap where the rings end");
    }

    /// Out to sea from the shore, away from the origin, until a square of
    /// 4,096 round the place is sea on a 256 grid, and so lies 2,000 off any
    /// coast.
    fn open_sea(gen: &WorldGen) -> [i32; 2] {
        let (cx, cz) = gen.shore_chunk();
        let shore = [cx * 16, cz * 16];
        let sea = |x: i32, z: i32| gen.maps().land_field(x as f64, z as f64).0 < 0.0;
        let (sx, sz) = (f64::from(shore[0]), f64::from(shore[1]));
        let len = (sx * sx + sz * sz).sqrt().max(1.0);
        let dir = [f64::from(shore[0]) / len, f64::from(shore[1]) / len];
        let mut eye = None;
        for step in 1..400 {
            let d = 500.0 + 256.0 * f64::from(step);
            let e = [
                (f64::from(shore[0]) + dir[0] * d) as i32,
                (f64::from(shore[1]) + dir[1] * d) as i32,
            ];
            // And no lone island in the patch of level 4 that holds it (4,096
            // wide): the bound of an area that wide is raised where one may
            // stand (`Maps::lone_island_in`, #569), as it has to be.
            let wide = PatchKey::containing(4, i64::from(e[0]), i64::from(e[1]));
            let [wx, wz] = wide.origin().map(|v| v as i32);
            let last = wide.size() as i32 - 1;
            // Nor an island of a group, which the land field alone does not
            // show: the ground itself, every 128 blocks.
            let no_island = || {
                !gen.maps().lone_island_in([wx, wz], [wx + last, wz + last])
                    && (0..=last).step_by(128).all(|a| {
                        (0..=last)
                            .step_by(128)
                            .all(|b| gen.surface_height(wx + a, wz + b) < crate::SEA_LEVEL)
                    })
            };
            // Sea for 5 km each way (2 km until #569): the bound of a patch
            // 4,096 wide reads the nodes of a square that reaches some 4 km
            // beyond it, and the arms of the decided land are narrower than
            // the seas before them.
            if (-5120..=5120)
                .step_by(512)
                .all(|a| (-5120..=5120).step_by(512).all(|b| sea(e[0] + a, e[1] + b)))
                && no_island()
            {
                eye = Some(e);
                break;
            }
        }
        eye.expect("open sea within 100 km of the shore")
    }

    /// **A far patch over the sea is drawn at the water, not at the floor**
    /// (it draws no ground, [`standing`]), so the box it is measured by to
    /// the voxels' hole reaches down to the water, not to the deepest floor
    /// the maps allow. With the floor in the box, no patch over the sea ever
    /// lay inside the hole and the far water was drawn twice under the
    /// voxels: a dark rectangle in the sea. An eye 60 blocks above the sea,
    /// 500 blocks off a coast, with the voxels' box round it: no patch whose
    /// square lies inside the hole's ground may be selected.
    #[test]
    fn far_water_inside_the_hole_is_not_drawn() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let eye = open_sea(&gen);
        let sea_y = f64::from(crate::SEA_LEVEL);
        let hole = Hole {
            min: [
                f64::from(eye[0]) - 1024.0,
                sea_y - 1024.0,
                f64::from(eye[1]) - 1024.0,
            ],
            max: [
                f64::from(eye[0]) + 1024.0,
                sea_y + 1024.0,
                f64::from(eye[1]) + 1024.0,
            ],
        };
        // Make the regions the walk will look up, as the workers do.
        for a in (-4096..4096).step_by(256) {
            for b in (-4096..4096).step_by(256) {
                let min = [eye[0] + a, eye[1] + b];
                gen.maps().surface_bound(min, [min[0] + 255, min[1] + 255]);
            }
        }
        let bound = maps_bound(&gen);
        let sel = select_walk_bounded(
            &FarView {
                hole: Some(hole),
                ..view(
                    [f64::from(eye[0]), sea_y + 60.0, f64::from(eye[1])],
                    20_000.0,
                )
            },
            |_| None,
            &bound,
        );
        let inside = |k: &PatchKey| {
            let [ox, oz] = k.origin();
            let s = k.size() as f64;
            hole.min[0] <= ox as f64
                && ox as f64 + s <= hole.max[0]
                && hole.min[2] <= oz as f64
                && oz as f64 + s <= hole.max[2]
        };
        assert!(!sel.patches.is_empty());
        let bad: Vec<_> = sel.patches.iter().filter(|k| inside(k)).collect();
        assert!(bad.is_empty(), "patches over the hole's ground: {bad:?}");
    }

    /// The bound of `key` ([`maps_bound`]) with the regions it reads made
    /// first, as the far workers do.
    fn made_bound(gen: &WorldGen, key: PatchKey) -> (f64, f64) {
        let [ox, oz] = key.origin();
        let last = key.size() - 1;
        gen.maps().surface_bound(
            [ox as i32, oz as i32],
            [(ox + last) as i32, (oz + last) as i32],
        );
        maps_bound(gen)(key).expect("its regions are made")
    }

    /// The lowest foot and the highest top of what `patch` draws, skirts
    /// left out.
    fn drawn_range(patch: &PatchHeights) -> (i32, i32) {
        patch
            .faces
            .iter()
            .fold((i32::MAX, i32::MIN), |(lo, hi), f| {
                (lo.min(f.top - f.rise as i32), hi.max(f.top))
            })
    }

    /// **A patch's box holds all it draws** ([`maps_bound`]): what the walk
    /// measures to the eye and to the voxels' hole. The pit allowance was
    /// added to the lowest ground where it is to be taken off (#537), so a
    /// box started 256 blocks *over* its lowest ground, often over its own
    /// top; and a dry pit under the sea level was taken for water. The
    /// patches of the finest level and the two above it round the default
    /// world's start -- coast, lowland, hills -- with what [`generate`]
    /// draws there, and the patches over six pits.
    #[test]
    fn a_patchs_box_holds_all_it_draws() {
        let gen = WorldGen::new(crate::World::new().seed());
        let mut lowest = f64::INFINITY;
        for (level, side) in [(FINEST_LEVEL, 4), (4, 4), (5, 2)] {
            for x in -side..side {
                for z in -side..side {
                    let key = PatchKey::new(level, x, z);
                    let (lo, hi) = made_bound(&gen, key);
                    let (foot, top) = drawn_range(&generate(&gen, key));
                    assert!(
                        lo <= f64::from(foot) && f64::from(top) <= hi,
                        "{key:?} draws {foot} to {top}, its box is {lo} to {hi}"
                    );
                    lowest = lowest.min(lo);
                }
            }
        }
        // Over a pit: the floor its sky sees, the ground's own lowest.
        let pits = crate::worldgen::places::pits(&gen, 6);
        assert!(!pits.is_empty(), "no pits: vacuous");
        for (x, z) in pits {
            let c = gen.column(x, z);
            assert!(c.top < c.surface, "({x}, {z}) is no pit");
            let key = PatchKey::containing(FINEST_LEVEL, i64::from(x), i64::from(z));
            let (lo, _) = made_bound(&gen, key);
            assert!(
                lo <= f64::from(c.top),
                "the pit at ({x}, {z}) has its floor at {}, {key:?} its box from {lo}",
                c.top
            );
            lowest = lowest.min(lo);
        }
        // Over the open sea: the water, and neither its floor nor less.
        let [x, z] = open_sea(&gen).map(i64::from);
        for key in [FINEST_LEVEL, 4].map(|level| PatchKey::containing(level, x, z)) {
            let (lo, hi) = made_bound(&gen, key);
            let (foot, top) = drawn_range(&generate(&gen, key));
            assert!(
                lo <= f64::from(foot) && f64::from(top) <= hi && hi - lo < 16.0,
                "{key:?} draws {foot} to {top}, its box is {lo} to {hi}"
            );
        }
        // Whatever lies under the sea, no box reaches down to its floor.
        let water = f64::from(crate::SEA_LEVEL - 1);
        assert!(lowest >= water - 256.0, "{lowest}");
    }

    /// **A river's water lies inside its patch's box** ([`maps_bound`]), on
    /// the game's land and the rock world's: the box is the maps' ground,
    /// and a river (#354) cuts into it with its water over the sea's level.
    /// Why it holds: a river's water never stands over the land before the
    /// rivers (the maps' plane) at its own column, and the box holds that
    /// land. Water that did -- a river held up by its banks, a lake's level
    /// (#353) -- would need its own number in the box.
    /// On the two levels that draw a river (quads of 8 and 16), round a
    /// river 4 or more across -- the nine patches of the finer level about
    /// a point of its line, and the coarser patch that holds the point --
    /// each patch holds what it draws, and every river column's water in
    /// it, its top block whole.
    #[test]
    fn a_patchs_box_holds_a_rivers_water() {
        for (name, gen) in crate::worldgen::tests::worlds() {
            let line = crate::worldgen::places::wide_river(&gen, 2.0, 12).expect("a river by rule");
            let (px, pz) = (line[0][0] as i64, line[0][1] as i64);
            let at = PatchKey::containing(FINEST_LEVEL, px, pz);
            let keys = (0..9)
                .map(|k| PatchKey::new(FINEST_LEVEL, at.x + k % 3 - 1, at.z + k / 3 - 1))
                .chain([PatchKey::containing(FINEST_LEVEL + 1, px, pz)]);
            let (mut columns, mut over_the_sea) = (0, 0);
            // The least room between a river's water and its box, under and over.
            let (mut under, mut over) = (f64::INFINITY, f64::INFINITY);
            for key in keys {
                let (lo, hi) = made_bound(&gen, key);
                let (foot, top) = drawn_range(&generate(&gen, key));
                assert!(
                    lo <= f64::from(foot) && f64::from(top) <= hi,
                    "{name}: {key:?} draws {foot} to {top}, its box is {lo} to {hi}"
                );
                // Every other column of the patch, read from a tile of it.
                let [ox, oz] = key.origin().map(|v| v as i32);
                let half = key.size() as i32 / 2;
                let tile = gen.tiled([ox, oz], [ox + 2 * half - 1, oz + 2 * half - 1]);
                for k in 0..half * half {
                    let (x, z) = (ox + k % half * 2, oz + k / half * 2);
                    let ground = tile.ground_at(x, z);
                    let Some(water) = ground.water.filter(|_| ground.flow != 0) else {
                        continue;
                    };
                    columns += 1;
                    over_the_sea += usize::from(water > crate::SEA_LEVEL);
                    under = under.min(f64::from(water) - lo);
                    over = over.min(hi - f64::from(water + 1));
                    let plane = tile.plane_height(x, z);
                    // One block over it is the rounding of a river's bed against that of
                    // the ground fitted through it, on steep rock.
                    assert!(
                        water <= plane + 1,
                        "{name}: a river's water at ({x}, {z}) stands at {water}, \
                         over the land before the rivers at {plane}"
                    );
                    assert!(
                        lo <= f64::from(water) && f64::from(water + 1) <= hi,
                        "{name}: a river's water at ({x}, {z}) stands at {water}, \
                         {key:?}'s box is {lo} to {hi}"
                    );
                }
            }
            println!(
                "{name}: 10 patches, {columns} river columns, {over_the_sea} over the sea; \
                 the least room to the box's foot {under}, to its top {over}"
            );
            assert!(
                over_the_sea > 100,
                "{name}: only {over_the_sea} river columns over the sea"
            );
        }
    }

    /// **Ground under the floor of the voxels' box is the far terrain's**,
    /// for an eye high over it: the voxels draw nothing there, and the walk
    /// left the patch out as one wholly inside the box ([`maps_bound`]'s
    /// sign, above). Seen as ground showing nothing while the box opened
    /// after a jump -- its floor passes through the ground then at any
    /// height -- and at rest for an eye a kilometre up, which is this test:
    /// no patch of the finest level under the box draws anything below its
    /// floor without a selected patch over it.
    #[test]
    fn ground_under_the_floor_of_the_voxels_box_is_selected() {
        let gen = WorldGen::new(crate::World::new().seed());
        let ground = f64::from(gen.surface_height(8, 8));
        let (mut under, mut patches) = (0, 0);
        for up in [1_040.0, 1_100.0, 1_200.0] {
            let eye = [8.0, ground + up, 8.0];
            let center = cubara_voxel::ChunkCoord::from_world_pos(eye.map(|v| v as f32));
            let (min, max) =
                crate::node::covered_box_3d(center, crate::node::DEFAULT_RING_SCHEDULE);
            let hole = Hole {
                min: min.map(|c| f64::from(c * 16)),
                max: max.map(|c| f64::from(c * 16)),
            };
            let size = PatchKey::new(FINEST_LEVEL, 0, 0).size();
            let squares = |a: usize| {
                (hole.min[a] as i64).div_euclid(size)..(hole.max[a] as i64).div_euclid(size)
            };
            let keys: Vec<PatchKey> = squares(0)
                .flat_map(|x| {
                    squares(2).map(move |z| PatchKey::new(FINEST_LEVEL, x as i32, z as i32))
                })
                .collect();
            for &k in &keys {
                made_bound(&gen, k);
            }
            let selected: std::collections::HashSet<PatchKey> = select_walk_bounded(
                &FarView {
                    hole: Some(hole),
                    ..view(eye, 20_000.0)
                },
                |_| None,
                maps_bound(&gen),
            )
            .patches
            .into_iter()
            .collect();
            for &k in &keys {
                patches += 1;
                let (foot, _) = drawn_range(&generate(&gen, k));
                if f64::from(foot) >= hole.min[1] {
                    continue;
                }
                under += 1;
                let [ox, oz] = k.origin();
                assert!(
                    (FINEST_LEVEL..=root_level_for(20_000.0))
                        .any(|l| selected.contains(&PatchKey::containing(l, ox, oz))),
                    "an eye {up} up: {k:?} draws ground at {foot}, under the box's floor {}, \
                     and no patch over it is selected",
                    hole.min[1]
                );
            }
        }
        assert!(
            under > 20 && under < patches,
            "{under} of {patches} patches reach under the floor: the floors do not pass \
             through the ground"
        );
    }

    /// **The far terrain's finest quad is the voxel rings' coarsest cell**,
    /// at any screen height (#422, the review of #423): on a tall display the
    /// pixel floor lets quads of 4 reach out to 1,589 blocks, finer than the
    /// level-3 cells at the join, which made a fine band between two coarse
    /// ones. Rough ground everywhere (`error_of` huge) is the worst case.
    #[test]
    fn the_far_terrain_is_never_finer_than_the_join() {
        let hole = Hole {
            min: [-1024.0, -1024.0, -1024.0],
            max: [1024.0, 1024.0, 1024.0],
        };
        // The coarsest voxel cell is 8 blocks: the level the far terrain stops at.
        assert_eq!(1i64 << FINEST_LEVEL, 8);
        for rows in [1080.0, 1664.0, 2880.0, 4320.0] {
            let pixel = std::f64::consts::FRAC_PI_3 / rows;
            let keys = select(
                &FarView {
                    eye: [8.0, 40.0, 8.0],
                    split_ratio: split_ratio_for(16.0, rows, std::f64::consts::FRAC_PI_3),
                    max_error: 0.0,
                    min_quad: 4.0 * pixel,
                    radius: 20_000.0,
                    hole: Some(hole),
                },
                |_| Some(1e9),
            );
            assert!(!keys.is_empty());
            let finest = keys.iter().map(|k| k.level).min().expect("patches");
            assert_eq!(finest, FINEST_LEVEL, "{rows} rows");
        }
    }

    /// From 3 km up the voxel rings reach nothing, and the far terrain is all
    /// there is below: it must reach right under the eye.
    #[test]
    fn from_high_up_the_ground_below_is_covered() {
        let keys = select(&view([8.0, 3000.0, 8.0], 262_144.0), |_| None);
        let under = keys.iter().any(|k| {
            let [ox, oz] = k.origin();
            (ox..ox + k.size()).contains(&8) && (oz..oz + k.size()).contains(&8)
        });
        assert!(under, "nothing covers the ground under the eye");
    }

    /// At level 0 a vertex is one column, exactly: the top face of its surface
    /// block. Every coarser level averages this, so an offset here is an
    /// offset everywhere -- one block, which the pixel tests below would call
    /// close enough at a kilometre.
    #[test]
    fn a_level_0_vertex_is_the_top_of_its_column() {
        let gen = WorldGen::new(SEED);
        for key in [PatchKey::new(0, 0, 0), PatchKey::new(0, -3, 7)] {
            let patch = generate(&gen, key);
            let [ox, oz] = key.origin();
            for (i, j) in [(0, 0), (5, 17), (PATCH_QUADS, PATCH_QUADS)] {
                let top = gen.surface_height((ox + i as i64) as i32, (oz + j as i64) as i32) + 1;
                assert_eq!(
                    patch.heights[j * PATCH_VERTS + i],
                    top as f32,
                    "{key:?} ({i}, {j})"
                );
            }
            assert_eq!(patch.heights.len(), (PATCH_QUADS + 1) * (PATCH_QUADS + 1));
        }
    }

    /// `error_max` is the worst gap, found independently: at every vertex,
    /// quad centre and edge midpoint, the finer footprint's mean against this
    /// patch's surface there. The skirt is sized from it, so a smaller number here is
    /// a seam that opens on the roughest edge.
    #[test]
    fn error_max_is_the_worst_gap_there_is() {
        let gen = WorldGen::new(SEED);
        // A patch in the mountains, where the gaps are uneven.
        let key = PatchKey::containing(5, -848, 4832);
        let p = generate(&gen, key);
        let [ox, oz] = key.origin();
        let q = key.quad();
        let h = |i: usize, j: usize| p.heights[j * PATCH_VERTS + i];
        let mut worst = 0f32;
        for j in 0..PATCH_VERTS {
            for i in 0..PATCH_VERTS {
                let (x, z) = (ox + i as i64 * q, oz + j as i64 * q);
                worst = worst.max((footprint_mean(&gen, x, z, q / 2) - h(i, j)).abs());
            }
        }
        for j in 0..PATCH_QUADS {
            for i in 0..PATCH_QUADS {
                let (x, z) = (ox + i as i64 * q, oz + j as i64 * q);
                let centre = (h(i, j) + h(i + 1, j) + h(i, j + 1) + h(i + 1, j + 1)) / 4.0;
                for (fx, fz, blend) in [
                    (x + q / 2, z, (h(i, j) + h(i + 1, j)) / 2.0),
                    (x, z + q / 2, (h(i, j) + h(i, j + 1)) / 2.0),
                    (x + q / 2, z + q / 2, centre),
                ] {
                    worst = worst.max((footprint_mean(&gen, fx, fz, q / 2) - blend).abs());
                }
            }
        }
        assert!(
            worst > 1.0,
            "a mountain patch with no gap to speak of: {worst}"
        );
        assert_eq!(p.error_max, worst);
        assert!(p.error <= p.error_max);
    }

    /// Two patches side by side share an edge, and must agree on it height
    /// for height, or the seam between them opens. At every level.
    #[test]
    fn neighbouring_patches_agree_along_their_shared_edge() {
        let gen = WorldGen::new(SEED);
        for level in [0, 3, 7] {
            let a = generate(&gen, PatchKey::new(level, 2, 5));
            let east = generate(&gen, PatchKey::new(level, 3, 5));
            let south = generate(&gen, PatchKey::new(level, 2, 6));
            for k in 0..PATCH_VERTS {
                let at = |p: &PatchHeights, i: usize, j: usize| p.heights[j * PATCH_VERTS + i];
                assert_eq!(
                    at(&a, PATCH_QUADS, k),
                    at(&east, 0, k),
                    "level {level}, east edge {k}"
                );
                assert_eq!(
                    at(&a, k, PATCH_QUADS),
                    at(&south, k, 0),
                    "level {level}, south edge {k}"
                );
            }
        }
    }

    /// Where the far terrain starts: the voxel rings draw everything nearer
    /// (`PROPOSAL_FAR_VIEW.md` §3.2), so no patch is ever seen from closer.
    const FAR_TERRAIN_STARTS: f64 = 1024.0;

    /// A patch whose error would show is split -- and stops splitting once
    /// its quads would get narrower than `min_quad`, however rough the land.
    #[test]
    fn rough_patches_are_split_down_to_the_floor_and_no_further() {
        let v = FarView {
            radius: 40_000.0,
            ..view([8.0, 300.0, 8.0], 40_000.0)
        };
        let flat = select(&v, |_| Some(0.0));
        let rough = select(&v, |_| Some(1.0e9));
        // Measured 5,300 against 1,690: rough land gets about three times the
        // patches, and the floor is what stops it at three rather than more.
        assert!(
            rough.len() > flat.len() * 2,
            "{} vs {}",
            rough.len(),
            flat.len()
        );
        for key in &rough {
            let (min, max) = patch_box(*key, None);
            let d = distance(v.eye, min, max);
            // Its children would have been narrower than the floor.
            assert!(
                key.level <= FINEST_LEVEL || (key.quad() as f64 / 2.0) < v.min_quad * d,
                "{key:?} could have been split and was not"
            );
            // And the floor is honoured by the patch itself.
            assert!(
                key.quad() as f64 >= v.min_quad * d / 2.0 || key.level <= FINEST_LEVEL,
                "{key:?} split below the floor"
            );
        }
    }

    /// Per level, the far terrain's height against the ground a pixel covers,
    /// in pixels, at the nearest distance that level is drawn from: sampled
    /// over a grid of columns across flat land and mountains alike.
    fn height_error_px(gen: &WorldGen, view: &FarView) -> Vec<f64> {
        let (keys, have) = converge(gen, view);
        let mut errors = Vec::new();
        for sx in 0..24i64 {
            for sz in 0..24i64 {
                let (x, z) = (sx * 1579 - 18_000, sz * 1433 - 17_000);
                let Some(key) = keys.iter().find(|k| {
                    let [ox, oz] = k.origin();
                    (ox..ox + k.size()).contains(&x) && (oz..oz + k.size()).contains(&z)
                }) else {
                    continue;
                };
                let drawn = have[key].height_at(x as f64, z as f64);
                let d = {
                    let dx = x as f64 - view.eye[0];
                    let dz = z as f64 - view.eye[2];
                    (dx * dx + dz * dz).sqrt().max(FAR_TERRAIN_STARTS)
                };
                // The ground one pixel covers there, averaged.
                let foot = (d * PIXEL).max(1.0) as i64;
                let n = foot.min(8);
                let step = (foot / n).max(1);
                let mut sum = 0.0;
                for a in 0..n {
                    for b in 0..n {
                        sum += gen.surface_height((x + a * step) as i32, (z + b * step) as i32)
                            as f64
                            + 1.0;
                    }
                }
                errors.push((drawn - sum / (n * n) as f64).abs() / (d * PIXEL));
            }
        }
        errors.sort_by(f64::total_cmp);
        errors
    }

    #[test]
    #[ignore]
    fn print_error_per_config() {
        let gen = WorldGen::new(SEED);
        for (px, err) in [
            (32.0, f64::INFINITY),
            (32.0, 2.0),
            (16.0, f64::INFINITY),
            (16.0, 2.0),
            (16.0, 1.0),
            (8.0, f64::INFINITY),
            (8.0, 1.0),
            (4.0, f64::INFINITY),
        ] {
            let v = FarView {
                max_error: err * PIXEL,
                split_ratio: split_ratio_for(px, 1080.0, std::f64::consts::FRAC_PI_3),
                ..view([8.0, 300.0, 8.0], 25_000.0)
            };
            let e = height_error_px(&gen, &v);
            let mean = e.iter().sum::<f64>() / e.len() as f64;
            println!(
                "{px} px / {err} px: mean {mean:.2}, p90 {:.2}, p99 {:.2}, max {:.2}",
                e[e.len() * 9 / 10],
                e[e.len() * 99 / 100],
                e[e.len() - 1]
            );
        }
    }

    /// **The point of this module** (`PROPOSAL_FAR_VIEW.md` §2A, table B): a
    /// cube-shaped LOD node drew plain ground at y = 28 as 48-64 at 1-8 km --
    /// 20-36 blocks, up to 25 px -- and at y = 0 from 8 km. Here, with 16 px
    /// quads and a 1 px height bound, the drawn height is under a pixel from
    /// the ground it stands for in nine columns out of ten, out to 25 km in
    /// every direction, mountains included. With the shipped settings -- 2 px
    /// on each patch's 99th-percentile gap, quads no narrower than 4 px --
    /// measured: mean 0.39 px, p90 1.05, p99 2.72, worst 3.60.
    #[test]
    fn the_drawn_height_is_within_a_pixel_of_the_ground() {
        let gen = WorldGen::new(SEED);
        let v = FarView {
            max_error: 2.0 * PIXEL,
            min_quad: 4.0 * PIXEL,
            split_ratio: split_ratio_for(16.0, 1080.0, std::f64::consts::FRAC_PI_3),
            ..view([8.0, 300.0, 8.0], 25_000.0)
        };
        let e = height_error_px(&gen, &v);
        let mean = e.iter().sum::<f64>() / e.len() as f64;
        let p90 = e[e.len() * 9 / 10];
        assert!(e.len() > 400, "only {} columns sampled", e.len());
        let p99 = e[e.len() * 99 / 100];
        assert!(mean < 0.45, "mean {mean:.2} px");
        assert!(p90 < 1.2, "p90 {p90:.2} px");
        assert!(p99 < 3.0, "p99 {p99:.2} px");
    }

    /// And the height bound is what keeps it there: the same view with
    /// patches chosen by distance alone is measurably worse. Without this,
    /// the test above could pass with the error never consulted.
    #[test]
    fn the_height_bound_is_what_keeps_the_error_down() {
        // On one spot: the rock world's mountain. A patch over it that
        // distance alone keeps whole, at a distance where its recorded
        // error is more than `max_error` allows: with the bound it is split
        // and its children are drawn; without, it stays. Each is measured
        // against the ground over a 16 x 16 grid of columns inside it.
        let (_, gen) = crate::worldgen::tests::worlds().remove(1);
        let (mx, mz) = crate::worldgen::places::mountain(&gen);
        let (max_error, min_quad) = (2.0 * PIXEL, 4.0 * PIXEL);
        let split_ratio = split_ratio_for(16.0, 1080.0, std::f64::consts::FRAC_PI_3);
        // The first level whose patch over the mountain can be judged by its
        // error alone: far enough not to be split for being near, near enough
        // to be split for its error, its children wide enough.
        let (patch, coarse, d) = (6..=8)
            .find_map(|level| {
                let key = PatchKey::containing(level, mx as i64, mz as i64);
                let p = generate(&gen, key);
                let d = 0.8 * p.error as f64 / max_error;
                let far_enough = d >= 1.2 * split_ratio * key.size() as f64;
                let wide = key.quad() as f64 / 2.0 >= min_quad * d;
                (far_enough && wide).then_some((key, p, d))
            })
            .expect("a level of patch whose error splits it");
        let [ox, oz] = patch.origin();
        let eye = [
            ox as f64 - d,
            gen.surface_height(mx, mz) as f64 + 50.0,
            oz as f64 + patch.size() as f64 / 2.0,
        ];
        let view = |max_error: f64| FarView {
            split_ratio,
            max_error,
            min_quad,
            ..view(eye, d + 2.0 * patch.size() as f64)
        };
        let kids = patch.children();
        let mut have = HashMap::new();
        have.insert(patch, coarse);
        for k in kids {
            have.insert(k, generate(&gen, k));
        }
        let inside = |k: &PatchKey| {
            let [x, z] = k.origin();
            x >= ox
                && z >= oz
                && x + k.size() <= ox + patch.size()
                && z + k.size() <= oz + patch.size()
        };
        let known = |k: PatchKey| (k == patch).then(|| have[&patch].error);
        let unbounded: Vec<PatchKey> = select(&view(f64::INFINITY), known)
            .into_iter()
            .filter(inside)
            .collect();
        let bounded: Vec<PatchKey> = select(&view(max_error), known)
            .into_iter()
            .filter(inside)
            .collect();
        assert_eq!(
            unbounded,
            vec![patch],
            "without the bound the patch is kept"
        );
        assert_eq!(
            bounded,
            kids.to_vec(),
            "with the bound it is split into its children"
        );
        let error_px = |keys: &[PatchKey]| {
            let mut e = vec![];
            for i in 0..16 {
                for j in 0..16 {
                    let x = ox as f64 + (i as f64 + 0.5) * patch.size() as f64 / 16.0;
                    let z = oz as f64 + (j as f64 + 0.5) * patch.size() as f64 / 16.0;
                    let k = keys
                        .iter()
                        .find(|k| {
                            let [kx, kz] = k.origin();
                            (kx as f64..(kx + k.size()) as f64).contains(&x)
                                && (kz as f64..(kz + k.size()) as f64).contains(&z)
                        })
                        .unwrap();
                    let dist = ((x - eye[0]).powi(2) + (z - eye[2]).powi(2)).sqrt();
                    let foot = (dist * PIXEL).max(1.0) as i64;
                    let n = foot.min(8);
                    let step = (foot / n).max(1);
                    let mut sum = 0.0;
                    for a in 0..n {
                        for b in 0..n {
                            sum += gen.surface_height(
                                (x as i64 + a * step) as i32,
                                (z as i64 + b * step) as i32,
                            ) as f64
                                + 1.0;
                        }
                    }
                    e.push((have[k].height_at(x, z) - sum / (n * n) as f64).abs() / (dist * PIXEL));
                }
            }
            e.sort_by(f64::total_cmp);
            e[e.len() * 9 / 10]
        };
        let (whole, split) = (error_px(&[patch]), error_px(&kids));
        println!(
            "level {} patch at distance {d:.0}: p90 {whole:.2} px whole, {split:.2} px split",
            patch.level
        );
        assert!(
            whole > split * 1.4,
            "whole p90 {whole:.2} px, split {split:.2} px"
        );
    }

    /// A fixed, cheap stand-in for a patch's error: 0 to 8 blocks from a
    /// small integer hash of its key. Known for every patch, so the pin does
    /// not need generated heights.
    fn pinned_error(key: PatchKey) -> Option<f32> {
        let h = (key.level as u64)
            .wrapping_mul(0x9E37_79B9)
            .wrapping_add((key.x as i64 as u64).wrapping_mul(0x85EB_CA6B))
            .wrapping_add((key.z as i64 as u64).wrapping_mul(0xC2B2_AE35));
        Some(((h >> 7) % 9) as f32)
    }

    /// FNV-1a over each key's level, x and z as little-endian bytes, in order.
    fn fnv1a(keys: &[PatchKey]) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for k in keys {
            let bytes = k
                .level
                .to_le_bytes()
                .into_iter()
                .chain(k.x.to_le_bytes())
                .chain(k.z.to_le_bytes());
            for b in bytes {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        h
    }

    /// Rule 6: `select` is shared by the game, `far::build`, the screenshot,
    /// the census and the bench, and the streaming work of #398 touches how it
    /// is called. Its output, for eyes the game uses and a few it does not
    /// (the origin, a half-block off it, far from it), is pinned as a count
    /// and a hash of the keys in order. The constants were recorded by
    /// running this on `main`'s `select`, before any change -- and re-recorded
    /// deliberately twice since. For #422: no patch is finer than the voxel
    /// rings' coarsest cell ([`FINEST_LEVEL`]), which removes every level 0
    /// to 2 patch (the counts fell from 3,000 and more to 1,300 and 2,100).
    /// For #398: the walk starts from every root within reach of the eye
    /// itself, not of the eye cut to whole blocks, and one more on every
    /// side (the slack needs it, `following_the_slack_keeps_...`). Two pins
    /// of twelve moved, both at the game's radius and the eye at the
    /// origin, by four patches each: roots whose ground starts exactly at
    /// the radius (the eye at 0) or half a block inside it (the eye at
    /// -0.5), which the old range left out -- 262 km off, past where the
    /// fog ends (`fog_finishes_inside_the_far_terrain`), so nothing on
    /// screen changes.
    #[test]
    fn select_output_is_pinned() {
        let eyes = [
            [8.0, 120.0, 8.0],
            [8.0, 400.0, 8.0],
            [8.0, 450.0, 8.0],
            [0.0, 120.0, 0.0],
            [-0.5, 120.0, -0.5],
            [100000.3, 300.0, -70000.6],
        ];
        let mut got = Vec::new();
        for radius in [20_000.0, 262_144.0] {
            for eye in eyes {
                let keys = select(&view(eye, radius), pinned_error);
                got.push((keys.len(), fnv1a(&keys)));
            }
        }
        println!("{got:#?}");
        assert_eq!(got, PINNED.to_vec());
    }

    /// The sizes the game draws at (High, quads of 16 pixels, an error
    /// bound of 2 and a floor of 4, three times as wide: the app's
    /// `FAR_QUAD_SCALE`), which this crate cannot read (Rule 3). Coarser
    /// than [`view`]'s: fewer patches, and thresholds further apart.
    pub(crate) fn game_view(eye: [f64; 3], radius: f64) -> FarView {
        FarView {
            split_ratio: split_ratio_for(48.0, 1080.0, std::f64::consts::FRAC_PI_3),
            max_error: 6.0 * PIXEL,
            min_quad: 12.0 * PIXEL,
            hole: Some(voxel_box()),
            ..view(eye, radius)
        }
    }

    /// The voxels' box around the low flight's start, in blocks.
    fn voxel_box() -> Hole {
        Hole {
            min: [-1024.0, -1024.0, -1024.0],
            max: [1152.0, 1024.0, 1152.0],
        }
    }

    /// **Holding a selection until the eye has moved its slack keeps it
    /// exact at every step** (#398's plan A): along lines of flight at the
    /// flight's 0.4 block a frame, a selection is worked out again only
    /// once the eye has moved as far as the last one's slack, and at every
    /// step in between the held one is what the eye there selects. Each of
    /// the walk's thresholds gets a flight that crosses it: three of the
    /// gate's lines with the errors pinned (the split distance and the
    /// error's), the low flight over ground rough everywhere (the width
    /// floor decides every split beyond the split distance), and a radius
    /// of 1,500 blocks the flight moves across. Not vacuous: the selection
    /// changes on the way, and fewer selections are made than steps.
    #[test]
    fn following_the_slack_keeps_the_selection_exact_at_every_step() {
        fn rough_everywhere(_: PatchKey) -> Option<f32> {
            Some(1e9)
        }
        type ErrorOf = fn(PatchKey) -> Option<f32>;
        type ViewAt<'a> = &'a dyn Fn([f64; 3]) -> FarView;
        type Flight<'a> = ([f64; 3], [f64; 3], ViewAt<'a>, ErrorOf);
        let gate = |eye: [f64; 3]| game_view(eye, 20_000.0);
        let small = |eye: [f64; 3]| FarView {
            hole: None,
            ..game_view(eye, 1_500.0)
        };
        let flights: [Flight; 5] = [
            ([8.0, 120.0, 8.0], [1.0, -0.15, 0.3], &gate, pinned_error),
            (
                [300.5, 90.0, -41.25],
                [-0.7, 0.2, 0.68],
                &gate,
                pinned_error,
            ),
            ([8.0, 450.0, 8.0], [0.4, -0.8, 0.2], &gate, pinned_error),
            (
                [8.0, 120.0, 8.0],
                [1.0, -0.15, 0.3],
                &gate,
                rough_everywhere,
            ),
            ([8.0, 120.0, 8.0], [1.0, 0.0, 0.0], &small, pinned_error),
        ];
        for (start, dir, at_eye, error_of) in flights {
            let n = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
            let eye_at = |step: usize| [0, 1, 2].map(|a| start[a] + dir[a] / n * 0.4 * step as f64);
            let mut held = select_walk(&at_eye(start), error_of);
            let mut held_at = start;
            let (mut selects, mut changes) = (1, 0);
            let steps = 1500;
            for step in 1..=steps {
                let eye = eye_at(step);
                let moved = (0..3)
                    .map(|a| (eye[a] - held_at[a]).powi(2))
                    .sum::<f64>()
                    .sqrt();
                if moved >= held.slack {
                    let new = select_walk(&at_eye(eye), error_of);
                    changes += usize::from(new.patches != held.patches);
                    selects += 1;
                    held = new;
                    held_at = eye;
                }
                assert_eq!(
                    held.patches,
                    select(&at_eye(eye), error_of),
                    "{start:?} along {dir:?}, step {step}: the held selection is not the \
                     eye's own ({moved} blocks from where it was made, slack {})",
                    held.slack
                );
            }
            println!(
                "{start:?} along {dir:?}: {selects} selections in {steps} steps, {changes} \
                 changes"
            );
            assert!(
                selects < steps / 2,
                "{start:?}: {selects} selections in {steps} steps -- a slack this small \
                 holds nothing, and the test tests nothing"
            );
            assert!(
                changes >= 1,
                "{start:?} along {dir:?}: the selection never changed"
            );
        }
    }

    /// **The slack is the smallest gap of a decision that can change, and
    /// no other**: with a radius of 200 blocks every root is a level-3
    /// patch, which no distance splits, so the walk's only decisions are
    /// which roots the radius drops, and its slack is the nearest root's
    /// gap to the radius -- worked out here by hand. The eye stands 0.1
    /// block from the split distance of the root beside it: a slack that
    /// counted a level-3 patch's split thresholds would be 0.1 (found by
    /// `check-tests-can-fail.sh`: nothing saw `if splittable` go).
    #[test]
    fn the_slack_counts_only_decisions_that_can_change() {
        let eye = [84.0, 100.0, 128.0];
        let radius = 200.0;
        let v = FarView {
            hole: None,
            ..game_view(eye, radius)
        };
        assert_eq!(root_level_for(radius), FINEST_LEVEL, "roots of level 3");
        let near_within = v.split_ratio * PatchKey::new(FINEST_LEVEL, 1, 0).size() as f64;
        assert!(
            (256.0 - eye[0] - near_within).abs() < 0.2,
            "the root at +x is not at its split distance ({near_within})"
        );
        let (lo, hi) = surface_bounds();
        assert!(
            (lo..hi).contains(&eye[1]),
            "the eye is outside the roots' height"
        );
        let mut gap = f64::INFINITY;
        for x in -2i64..=2 {
            for z in -2i64..=2 {
                let (x0, z0) = ((x * 256) as f64, (z * 256) as f64);
                let dx = (x0 - eye[0]).max(eye[0] - (x0 + 256.0)).max(0.0);
                let dz = (z0 - eye[2]).max(eye[2] - (z0 + 256.0)).max(0.0);
                gap = gap.min(((dx * dx + dz * dz).sqrt() - radius).abs());
            }
        }
        let s = select_walk(&v, pinned_error);
        assert!(
            (s.slack - gap).abs() < 1e-9,
            "slack {} where the nearest root is {gap} from the radius",
            s.slack
        );
        assert!(
            gap > 10.0,
            "the radius's gap {gap} hides the split distance's"
        );
    }

    /// The patches a walk split are exactly the ancestors of its patches
    /// that it did not drop: every patch's parent is among them (but for the
    /// roots), each of them has its four children among the patches, the
    /// split or the dropped, and no patch is both.
    #[test]
    fn the_split_patches_are_the_ancestors_the_walk_kept() {
        let v = FarView {
            hole: Some(voxel_box()),
            ..view([8.0, 120.0, 8.0], 20_000.0)
        };
        let s = select_walk(&v, pinned_error);
        let root = root_level_for(v.radius);
        let split: std::collections::HashSet<PatchKey> = s.split.iter().copied().collect();
        let patches: std::collections::HashSet<PatchKey> = s.patches.iter().copied().collect();
        assert_eq!(split.len(), s.split.len(), "a patch split twice");
        assert!(split.is_disjoint(&patches), "a patch both kept and split");
        let parent = |k: PatchKey| PatchKey::new(k.level + 1, k.x >> 1, k.z >> 1);
        for k in s.patches.iter().chain(&s.split) {
            if k.level < root {
                assert!(split.contains(&parent(*k)), "{k:?}'s parent was not split");
            }
        }
        let dropped = |k: PatchKey| {
            let (min, max) = patch_box(k, None);
            ground_distance(v.eye, min, max) > v.radius
                || v.hole.is_some_and(|h| h.contains_box(min, max))
        };
        for k in &s.split {
            for c in k.children() {
                assert!(
                    patches.contains(&c) || split.contains(&c) || dropped(c),
                    "{c:?}, a child of the split {k:?}, is nowhere"
                );
            }
        }
        assert!(s.split.len() > 20, "{} split", s.split.len());
    }

    /// `Hole::grown_across` moves `x` and `z` and never `y`, and a box shrunk
    /// to nothing is none.
    #[test]
    fn a_box_grows_across_the_ground_only() {
        let b = Hole {
            min: [0.0, 5.0, 10.0],
            max: [100.0, 50.0, 30.0],
        };
        let g = b.grown_across(8.0).unwrap();
        assert_eq!((g.min, g.max), ([-8.0, 5.0, 2.0], [108.0, 50.0, 38.0]));
        let s = b.grown_across(-5.0).unwrap();
        assert_eq!((s.min, s.max), ([5.0, 5.0, 15.0], [95.0, 50.0, 25.0]));
        assert_eq!(b.grown_across(-10.0), None, "z shrinks to nothing");
    }

    /// **Four of the twelve moved with #350** (the eyes at y 400 and 450, at
    /// both radii; the other eight are as they were): old (1351,
    /// 0x5eb0a082c904d27f), (1342, 0xa5355f221dec017a), (2103,
    /// 0x35464759fed1d207), (2094, 0x1cc170268a38e04a). A patch whose heights
    /// are not known is judged as tall as the world can be
    /// ([`surface_bounds`]): 10 to 258 before the maps, now the sea floor to
    /// 4,096 over the sea. The eyes at y 120, 400 and 450 all lie inside that
    /// height now and select alike (the first entry), where 400 and 450 lay
    /// 140 and 190 above it.
    const PINNED: [(usize, u64); 12] = [
        (1354, 0x978e180d13ca8d0c),
        (1354, 0x978e180d13ca8d0c),
        (1354, 0x978e180d13ca8d0c),
        (1342, 0x51d201868e34f8b4),
        (1342, 0x51d201868e34f8b4),
        (1355, 0x515ee101814d02d6),
        (2106, 0xa6596bd608972c34),
        (2106, 0xa6596bd608972c34),
        (2106, 0xa6596bd608972c34),
        (2098, 0x8e80c3edccb13d74),
        (2094, 0x0edd665fec8c136c),
        (2097, 0x18b30fa785776798),
    ];
}

#[cfg(test)]
mod measure {
    use super::*;

    /// Measurement, not a check: how often a quad's top stands above its
    /// parent quad's, and by how much, per level of the child. Up to
    /// [`EXACT_TOP_QUAD`] a top is exact and a parent is the highest of its
    /// children; beyond it both are sampled, and a child looks at columns
    /// its parent skips. Where it happens, a far patch swapping for its
    /// coarser parent lowers that ground by this much.
    #[test]
    #[ignore]
    fn a_child_above_its_parent() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        println!("| child level | quad | parent quads | a child above | mean excess | worst |");
        println!("|--:|--:|--:|--:|--:|--:|");
        for level in 2..11u32 {
            let (mut parents, mut above, mut sum, mut worst) = (0u32, 0u32, 0i64, 0i32);
            // Plain and mountains alike: patches from the origin to the range.
            for (x, z) in [(8, 8), (-848, 4832), (5000, -3000), (-20_000, 9000)] {
                let parent = PatchKey::containing(level + 1, x, z);
                let child = parent.children()[0];
                for j in 0..PATCH_QUADS as i32 / 2 {
                    for i in 0..PATCH_QUADS as i32 / 2 {
                        let up = quad_top(&gen, parent, i, j);
                        let down = [(0, 0), (1, 0), (0, 1), (1, 1)]
                            .map(|(a, b)| quad_top(&gen, child, 2 * i + a, 2 * j + b))
                            .into_iter()
                            .max()
                            .unwrap();
                        parents += 1;
                        if down > up {
                            above += 1;
                            sum += (down - up) as i64;
                            worst = worst.max(down - up);
                        }
                    }
                }
            }
            println!(
                "| {level} | {} | {parents} | {:.1}% | {:.1} | {worst} |",
                1 << level,
                100.0 * above as f64 / parents as f64,
                if above > 0 {
                    sum as f64 / above as f64
                } else {
                    0.0
                },
            );
        }
    }

    /// Issue #478's rule, on the CPU: a far patch drawn in place of the
    /// next finer level -- its own finer patches, or at quads of 16 the
    /// voxels' coarsest cells -- stands every quad no lower than any quad
    /// that replaces it. Over plain, hills and the mountain range, at every
    /// level looked at. The resting tops do not hold it (the mean does not
    /// nest, `a_child_above_its_parent`), which the test says too, so that
    /// it cannot pass on ground where the rule asks nothing.
    #[test]
    fn a_quad_standing_in_is_never_below_the_finer_level_it_stands_in_for() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let mut resting_below = 0u32;
        for level in FINEST_LEVEL + 1..FINEST_LEVEL + 5 {
            for (x, z) in [(8, 8), (-848, 4832), (5000, -3000), (-20_000, 9000)] {
                let key = PatchKey::containing(level, x, z);
                let mut patch = generate(&gen, key);
                assert!(!patch.has_envelope(), "generate works the envelope out");
                patch.envelope = envelope_of(&gen, key);
                // A corner of the patch: 8 x 8 quads over 16 x 16 finer ones.
                let child = key.children()[0];
                for j in 0..8 {
                    for i in 0..8 {
                        let finer = [(0, 0), (1, 0), (0, 1), (1, 1)]
                            .map(|(a, b)| quad_top(&gen, child, 2 * i + a, 2 * j + b))
                            .into_iter()
                            .max()
                            .unwrap();
                        assert!(
                            patch.envelope_top(i, j) >= finer,
                            "level {level} quad ({i}, {j}) of {key:?} stands in at {} \
                             under a finer quad at {finer}",
                            patch.envelope_top(i, j),
                        );
                        assert!(patch.envelope_top(i, j) >= patch.top(i, j));
                        resting_below += (patch.top(i, j) < finer) as u32;
                    }
                }
            }
        }
        assert!(
            resting_below > 50,
            "the resting tops already stood over the finer ones ({resting_below} under)"
        );
    }

    /// At quads of twice [`EXACT_TOP_QUAD`] the envelope reads every column:
    /// it is the voxels' own envelope (`WorldGen::cell_envelope`, §9.23), so
    /// nothing any finer level draws stands above it -- the strip's level-3
    /// cells, and those cells standing late themselves.
    #[test]
    fn a_quad_of_16_stands_in_at_its_highest_column() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let key = PatchKey::containing(FINEST_LEVEL + 1, -848, 4832);
        assert_eq!(key.quad(), 2 * EXACT_TOP_QUAD);
        let [ox, oz] = key.origin();
        let mut raised = 0;
        for (i, j) in [(0, 0), (5, 9), (17, 3), (31, 31)] {
            let (x0, z0) = ((ox + i as i64 * 16) as i32, (oz + j as i64 * 16) as i32);
            let envelope = quad_envelope(&gen, key, i, j);
            assert_eq!(envelope, gen.cell_envelope(x0, z0, 16) + 1);
            raised += (envelope > quad_top(&gen, key, i, j)) as u32;
        }
        assert!(raised > 0, "no quad looked at rises");
    }

    /// **A stand-in is never below its own water** (issue #478 on #342): a
    /// wet quad raised to its envelope is still water while that envelope is
    /// under its water, drawn at the water; one raised out of its water is
    /// ground, drawn at the envelope -- never a bed under its own surface.
    #[test]
    fn a_wet_quad_standing_in_is_never_below_its_water() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let key = PatchKey::containing(FINEST_LEVEL + 1, -848, 4832);
        let mut patch = generate(&gen, key);
        patch.tops = vec![10; TOPS_SIDE * TOPS_SIDE];
        patch.water = vec![DRY; TOPS_SIDE * TOPS_SIDE];
        patch.envelope = vec![10; PATCH_QUADS * PATCH_QUADS];
        let at = |i: usize, j: usize| (j + 1) * TOPS_SIDE + (i + 1);
        // (2, 2): wet, raised to 15 under its water at 20. (4, 4): wet at
        // 12, raised to 30 out of it.
        patch.water[at(2, 2)] = 20;
        patch.envelope[2 * PATCH_QUADS + 2] = 15;
        patch.water[at(4, 4)] = 12;
        patch.envelope[4 * PATCH_QUADS + 4] = 30;
        let top_of = |faces: &[Face], i: u8, j: u8| {
            *faces
                .iter()
                .find(|f| {
                    f.dir == FaceDir::Top && (f.i0..f.i1).contains(&i) && (f.j0..f.j1).contains(&j)
                })
                .expect("every quad is under a top")
        };
        let faces = patch.faces_standing_in(|i, j| (i, j) == (2, 2) || (i, j) == (4, 4));
        let still = top_of(&faces, 2, 2);
        assert!(still.water && still.top == 20, "{still:?}");
        let out = top_of(&faces, 4, 4);
        assert!(!out.water && out.top == 30, "{out:?}");
    }

    /// The stand-in's mesh is the patch's own with the raised quads on
    /// their envelope: the tops asked for stand there and the others where
    /// they stood, every quad still under exactly one top, and with nothing
    /// raised it is the resting mesh, face for face.
    #[test]
    fn a_patch_standing_in_draws_the_raised_quads_on_their_envelope() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let key = PatchKey::containing(FINEST_LEVEL + 1, -848, 4832);
        let mut patch = generate(&gen, key);
        patch.envelope = envelope_of(&gen, key);
        assert_eq!(patch.faces_standing_in(|_, _| false), patch.faces);
        let strip = |i: i32, _j: i32| i >= 16;
        let faces = patch.faces_standing_in(strip);
        let mut seen = vec![None; PATCH_QUADS * PATCH_QUADS];
        for f in faces.iter().filter(|f| f.dir == FaceDir::Top) {
            for j in f.j0..f.j1 {
                for i in f.i0..f.i1 {
                    let at = &mut seen[j as usize * PATCH_QUADS + i as usize];
                    assert!(at.is_none(), "quad ({i}, {j}) under two tops");
                    *at = Some(f.top);
                }
            }
        }
        let mut raised = 0;
        for j in 0..PATCH_QUADS as i32 {
            for i in 0..PATCH_QUADS as i32 {
                let want = if strip(i, j) {
                    patch.envelope_top(i, j)
                } else {
                    patch.top(i, j)
                };
                assert_eq!(seen[j as usize * PATCH_QUADS + i as usize], Some(want));
                raised += (want > patch.top(i, j)) as u32;
            }
        }
        assert!(raised > 0, "no quad of the strip rises");
    }

    /// Measurement, not a check: triangles per level, the smooth surface
    /// (2,312 a patch, skirt included) against the blocks, over everything
    /// the three eyes select at High.
    #[test]
    #[ignore]
    fn blocks_against_smooth() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let pixel = std::f64::consts::FRAC_PI_3 / 1080.0;
        for eye in [[8.0, 40.0, 8.0], [8.0, 300.0, 8.0], [8.0, 3000.0, 8.0]] {
            let view = FarView {
                eye,
                split_ratio: split_ratio_for(16.0, 1080.0, std::f64::consts::FRAC_PI_3),
                max_error: 2.0 * pixel,
                min_quad: 4.0 * pixel,
                radius: 262_144.0,
                hole: Some(Hole {
                    min: [-1024.0, eye[1] - 1024.0, -1024.0],
                    max: [1152.0, eye[1] + 1024.0, 1152.0],
                }),
            };
            let patches = build(&gen, &view);
            let mut by_level = std::collections::BTreeMap::<u32, [usize; 4]>::new();
            for p in &patches {
                let e = by_level.entry(p.key.level).or_default();
                let count = |f: &dyn Fn(&Face) -> bool| p.faces.iter().filter(|x| f(x)).count();
                e[0] += 1;
                e[1] += count(&|f| f.dir == FaceDir::Top);
                e[2] += count(&|f| f.dir != FaceDir::Top && !f.border);
                e[3] += count(&|f| f.border);
            }
            let smooth = patches.len() * 2312;
            let blocks: usize = patches.iter().map(|p| p.faces.len() * 2).sum();
            println!(
                "eye {eye:?}: {} patches, smooth {smooth}, blocks {blocks} ({:+.0}%)",
                patches.len(),
                100.0 * (blocks as f64 / smooth as f64 - 1.0)
            );
            for (l, [n, t, w, b]) in by_level {
                println!(
                    "  level {l:>2}: {n:>4} patches; a patch: {:>5} tops {:>5} walls {:>4} edge \
                     = {:>5} triangles",
                    t / n,
                    w / n,
                    b / n,
                    2 * (t + w + b) / n
                );
            }
        }
    }

    /// Measurement, not a check: what the three gate eyes select at 262 km,
    /// with the voxel rings' cube as the hole. How much of it is in view at
    /// once is the bench's to measure, with the real frustum (Rule 1 keeps
    /// trigonometry out of this crate).
    #[test]
    #[ignore]
    fn what_the_gate_eyes_select() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        let pixel = std::f64::consts::FRAC_PI_3 / 1080.0;
        // (quad px by distance, height error px -- 0 for none)
        for (px, err) in [
            (8.0, 0.0),
            (16.0, 0.0),
            (16.0, 1.0),
            (16.0, 2.0),
            (8.0, 1.0),
        ] {
            for eye in [[8.0, 40.0, 8.0], [8.0, 300.0, 8.0], [8.0, 3000.0, 8.0]] {
                let view = FarView {
                    eye,
                    split_ratio: split_ratio_for(px, 1080.0, std::f64::consts::FRAC_PI_3),
                    max_error: if err > 0.0 {
                        err * pixel
                    } else {
                        f64::INFINITY
                    },
                    min_quad: 2.0 * pixel,
                    radius: 262_144.0,
                    hole: Some(Hole {
                        min: [-1024.0, eye[1] - 512.0, -1024.0],
                        max: [1040.0, eye[1] + 528.0, 1040.0],
                    }),
                };
                let (keys, have) = super::tests::converge(&gen, &view);
                let tris = |n: usize| (n * PATCH_QUADS * PATCH_QUADS * 2) as f64 / 1e6;
                println!(
                    "{px:>4} px, error {err} px, eye y {:>5}: {:>5} patches ({:.1}M tris); {} generated",
                    eye[1],
                    keys.len(),
                    tris(keys.len()),
                    have.len(),
                );
            }
        }
    }
}

/// The far terrain as blocks (issue #422): [`quad_top`], [`mesh`], and what
/// holds two patches together.
#[cfg(test)]
mod block_tests {
    use super::*;
    use crate::far_rock::rock_band;
    use crate::worldgen::map::rock::Stack;

    const SEED: u64 = 0x005E_ED00_00C0_FFEE;

    /// [`mesh`] of ground about which nothing but its tops is known.
    fn mesh_plain(key: PatchKey, tops: &[i32]) -> Vec<Face> {
        mesh(key, tops, &NO_WATER, &PLAIN)
    }

    /// A patch none of whose quads, nor its neighbours', holds water.
    const NO_WATER: [i32; TOPS_SIDE * TOPS_SIDE] = [DRY; TOPS_SIDE * TOPS_SIDE];
    /// A patch about whose ground nothing is known.
    static PLAIN: [QuadGround; PATCH_QUADS * PATCH_QUADS] =
        [QuadGround::PLAIN; PATCH_QUADS * PATCH_QUADS];

    /// A patch's tops, apron and all, from a function of the quad.
    /// **No patch has more faces than [`PATCH_MAX_FACES`]**, whatever its
    /// land: towers of 3,000 blocks on every second quad, all bare rock, whose
    /// cut walls go far over it, come out whole -- a top a quad and a wall a
    /// line, in the colours of their top blocks, every wall its full height.
    #[test]
    fn a_patch_of_towers_draws_its_walls_whole() {
        let key = PatchKey {
            level: 0,
            x: 0,
            z: 0,
        };
        let stack = Stack::new(4000, false);
        let tops: Vec<i32> = (0..TOPS_SIDE * TOPS_SIDE)
            .map(|at| {
                if (at % TOPS_SIDE + at / TOPS_SIDE).is_multiple_of(2) {
                    3_000
                } else {
                    0
                }
            })
            .collect();
        let bare = QuadGround {
            top: [0, 0],
            sides: [[0, 0]; 4],
            ..QuadGround::WATER
        };
        let ground = vec![bare; PATCH_QUADS * PATCH_QUADS];
        let rock = Rock::Canyons {
            stack: &stack,
            tilts: &[Some(0); TOPS_SIDE * TOPS_SIDE],
        };
        let cut = mesh_walls(key, &tops, &NO_WATER, &ground, Some(rock), true);
        assert!(
            cut.len() > PATCH_MAX_FACES,
            "{} faces are no test",
            cut.len()
        );
        let faces = mesh_rock(key, &tops, &NO_WATER, &ground, Some(rock));
        assert_eq!(
            faces.len(),
            PATCH_QUADS * PATCH_QUADS + 2 * (PATCH_QUADS + 1) * PATCH_QUADS
        );
        for f in &faces {
            assert_eq!(f.rock, rock_band(&stack, 0, f.top - 1).0, "{f:?}");
            assert!(f.rise == 0 || f.rise == 3_000, "{f:?}");
        }
        // The walls of both cover the same height.
        let height = |faces: &[Face]| faces.iter().map(|f| u64::from(f.rise)).sum::<u64>();
        assert_eq!(height(&faces), height(&cut));
    }

    /// **A wall too tall for one face is two** (§10): from the deepest sea floor
    /// beside the highest ground, every face fits the renderer's bits, the walls
    /// cover the same height, and only the lowest keeps the skirt.
    #[test]
    fn a_wall_too_tall_for_a_face_is_two() {
        let key = PatchKey {
            level: 9,
            x: 0,
            z: 0,
        };
        let (lo, hi) = (-6_480, 4_116);
        let tops: Vec<i32> = (0..TOPS_SIDE * TOPS_SIDE)
            .map(|at| if at % TOPS_SIDE < 16 { hi } else { lo })
            .collect();
        let ground = vec![QuadGround::WATER; PATCH_QUADS * PATCH_QUADS];
        let faces = mesh(key, &tops, &NO_WATER, &ground);
        let walls: Vec<&Face> = faces.iter().filter(|f| f.rise > 0).collect();
        assert!(walls.iter().all(|f| f.rise <= FACE_MAX_RISE), "{walls:?}");
        let tall: Vec<&&Face> = walls.iter().filter(|f| f.top == hi).collect();
        assert!(!tall.is_empty(), "no wall from the top");
        for upper in tall {
            let under = walls.iter().find(|f| {
                f.top == hi - FACE_MAX_RISE as i32
                    && (f.dir, f.i0, f.j0, f.i1, f.j1)
                        == (upper.dir, upper.i0, upper.j0, upper.i1, upper.j1)
            });
            let under = under.expect("the rest of the wall");
            assert_eq!(under.top - under.rise as i32, lo, "{under:?}");
            assert!(!upper.border, "{upper:?}");
        }
    }

    /// **A wall of a canyon's rock is one face a band, in that band's
    /// colour** (§12.21.9): every block of a 200-block cliff is covered by
    /// exactly one face, which wears the colour level 0's block wears there
    /// at the tilt of the quad the wall stands on, the lower one -- the ring's
    /// on the patch's edge -- however the rock behind the rim lies; the faces
    /// of a wall are as many as the layers it crosses; a top wears its top
    /// block's colour at its own quad's tilt; and of a cut wall on the patch's
    /// edge only the lowest face keeps the skirt. Two rows of another tilt are
    /// cut at other heights.
    #[test]
    fn a_wall_of_rock_is_cut_at_its_layers_edges() {
        use crate::worldgen::rock_height;
        const N: i32 = PATCH_QUADS as i32;
        let stack = Stack::new(4000, false);
        let key = PatchKey::new(5, 0, 0);
        // Bare rock: a cliff of 200 along quad line 16, and land outside the
        // patch's west edge 50 below it. The rows from 16 on tilt otherwise.
        // The ring's tilt is its own, and behind the cliff's rim it is 0.
        let tilt_of = |i: i32, j: i32| match (i, if j < 16 { 900 } else { -2_700 }) {
            (i, row) if i < 0 => row + 1_300,
            (i, row) if i < 16 => row,
            _ => 0,
        };
        let tilts: Vec<_> = tops_from(tilt_of).into_iter().map(Some).collect();
        let rock = Rock::Canyons {
            stack: &stack,
            tilts: &tilts,
        };
        let ground: Vec<QuadGround> = (0..N * N)
            .map(|_| QuadGround {
                top: [0, 0],
                sides: [[0, 0]; 4],
                ..QuadGround::PLAIN
            })
            .collect();
        let tops = tops_from(|i, _| match i {
            i if i < 0 => 10,
            i if i < 16 => 60,
            _ => 260,
        });
        let wears = |i: i32, j: i32, y: i32| {
            stack.colour_at(rock_height(y) - i64::from(tilt_of(i, j))) as u8 + 1
        };
        let faces = mesh_rock(key, &tops, &NO_WATER, &ground, Some(rock));
        let on = |line: u8, j: i32| {
            faces
                .iter()
                .filter(move |f| {
                    f.dir == FaceDir::NegX
                        && f.i0 == line
                        && i32::from(f.j0) <= j
                        && j < i32::from(f.j1)
                })
                .collect::<Vec<_>>()
        };
        let mut cuts = Vec::new();
        for j in [5, 20] {
            for (line, foot, top) in [(16u8, 60, 260), (0, 10, 60)] {
                // The quad the wall stands on.
                let on_quad = i32::from(line) - 1;
                let wall = on(line, j);
                for y in foot..top {
                    let over: Vec<_> = wall
                        .iter()
                        .filter(|f| f.top - f.rise as i32 <= y && y < f.top)
                        .collect();
                    assert_eq!(over.len(), 1, "row {j}, line {line}, block {y}: {over:?}");
                    assert_eq!(
                        over[0].rock,
                        wears(on_quad, j, y),
                        "row {j}, line {line}, block {y}"
                    );
                }
                assert!(wall.iter().all(|f| f.rise > 0 && f.top <= top));
                // As many faces as layers: a new one where the layer changes.
                let layers = 1
                    + (foot + 1..top)
                        .filter(|&y| {
                            let w = |y: i32| rock_height(y) - i64::from(tilt_of(on_quad, j));
                            stack.band_at(w(y)).0 != stack.band_at(w(y - 1)).0
                        })
                        .count();
                assert_eq!(wall.len(), layers, "row {j}, line {line}");
                // The skirt hangs from the foot alone, on the edge alone.
                let skirts: Vec<_> = wall.iter().filter(|f| f.border).collect();
                if line == 0 {
                    assert_eq!(skirts.len(), 1);
                    assert_eq!(skirts[0].top - skirts[0].rise as i32, foot);
                } else {
                    assert!(skirts.is_empty());
                    cuts.push(wall.iter().map(|f| f.top).collect::<Vec<_>>());
                }
            }
        }
        assert!(
            cuts[0].len() >= 3,
            "a cliff of 200 in {} layers",
            cuts[0].len()
        );
        assert_ne!(cuts[0], cuts[1], "another tilt, the same cuts");
        // A top wears its top block's colour; a wall on the edge with no rise
        // the layer under its foot.
        for f in &faces {
            let (i, j) = match f.dir {
                FaceDir::PosX => (i32::from(f.i0) - 1, i32::from(f.j0)),
                FaceDir::PosZ => (i32::from(f.i0), i32::from(f.j0) - 1),
                _ => (i32::from(f.i0), i32::from(f.j0)),
            };
            if f.dir == FaceDir::Top {
                assert_eq!(f.rock, wears(i, j, f.top - 1), "{f:?}");
            } else if f.rise == 0 {
                assert!(f.border);
                assert_eq!(f.rock, wears(i, j, f.top - 1), "{f:?}");
            }
        }
        // Nothing is lost in the cut, and without the rock the mesh is the
        // plain one: no stack, no quad of rock, or no stone to show.
        let plain = mesh(key, &tops, &NO_WATER, &ground);
        let area = |faces: &[Face]| -> u32 {
            faces
                .iter()
                .filter(|f| f.dir != FaceDir::Top)
                .map(|f| f.rise * u32::from((f.i1 - f.i0).max(f.j1 - f.j0)))
                .sum()
        };
        assert_eq!(area(&faces), area(&plain));
        assert!(faces.len() > plain.len());
        assert!(plain.iter().all(|f| f.rock == 0));
        let no_rock = Rock::Canyons {
            stack: &stack,
            tilts: &[None; TOPS_SIDE * TOPS_SIDE],
        };
        assert_eq!(
            mesh_rock(key, &tops, &NO_WATER, &ground, Some(no_rock)),
            plain
        );
        let grass = vec![QuadGround::PLAIN; PATCH_QUADS * PATCH_QUADS];
        assert_eq!(
            mesh_rock(key, &tops, &NO_WATER, &grass, Some(rock)),
            mesh(key, &tops, &NO_WATER, &grass)
        );
    }

    fn tops_from(f: impl Fn(i32, i32) -> i32) -> Vec<i32> {
        let mut tops = Vec::with_capacity(TOPS_SIDE * TOPS_SIDE);
        for j in -1..=PATCH_QUADS as i32 {
            for i in -1..=PATCH_QUADS as i32 {
                tops.push(f(i, j));
            }
        }
        tops
    }

    /// A cheap, fixed hash of a quad, for tops with steps of every size.
    fn rough(seed: u64, span: i32) -> impl Fn(i32, i32) -> i32 {
        move |i, j| {
            let h = (i as i64 as u64)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .wrapping_add((j as i64 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F))
                .wrapping_add(seed)
                .wrapping_mul(0x2545_F491_4F6C_DD1D);
            20 + ((h >> 40) % span as u64) as i32
        }
    }

    /// The keys the properties are tried on: levels with whole cells of
    /// [`JOIN_GRID`] inside a patch, the level where every quad is a cell,
    /// and two above the grid altogether.
    const KEYS: [PatchKey; 5] = [
        PatchKey::new(0, 1, 2),
        PatchKey::new(2, -3, 7),
        PatchKey::new(4, 0, 0),
        PatchKey::new(7, 2, -1),
        PatchKey::new(9, 1, 1),
    ];

    fn walls(faces: &[Face]) -> impl Iterator<Item = &Face> {
        faces.iter().filter(|f| f.dir != FaceDir::Top)
    }

    /// **One ground for every level** (issue #423): a quad's top is the top
    /// face of the voxel cell over the same columns (`WorldGen::cell_top`,
    /// whatever that rule is: the mean, and a summit at its highest half's
    /// mean since #437), never above the highest of them and the column's
    /// own top at level 0 (what the sky sees of it, `column_top`: the floor
    /// of a pit under one a cave has opened, §9.9) -- in the mountains,
    /// where the three differ.
    #[test]
    fn a_quads_top_is_the_voxel_cells_top() {
        quads_stand_as_the_cells(WorldGen::new(SEED));
        // And on the picture tests' land, which is full of pits.
        let sunk = quads_stand_as_the_cells(WorldGen::over_test_land(SEED));
        assert!(sunk >= 20, "only {sunk} quads of 8 stand lower for a pit");
    }

    /// That, on one land; how many quads of 8 stand lower for a pit.
    fn quads_stand_as_the_cells(gen: WorldGen) -> u32 {
        let highest = |x0: i64, z0: i64, q: i64| {
            let mut top = i32::MIN;
            for z in z0..z0 + q {
                for x in x0..x0 + q {
                    top = top.max(gen.column_top(x as i32, z as i32));
                }
            }
            top
        };
        // Levels 0 to 2: whole blocks, exactly: a column's own top at
        // level 0, and the voxel cell's `cell_top` (never above the highest
        // column) at levels 1 and 2.
        for level in 0..3 {
            let key = PatchKey::containing(level, -848, 4832);
            let (q, [ox, oz]) = (key.quad(), key.origin());
            for (i, j) in [(-1, 3), (0, 0), (7, 19), (31, 31), (32, 8)] {
                let (x0, z0) = (ox + i as i64 * q, oz + j as i64 * q);
                let top = quad_top(&gen, key, i, j);
                assert_eq!(top, gen.cell_top(x0 as i32, z0 as i32, q as i32) + 1);
                assert!(top <= highest(x0, z0, q) + 1);
                if level == 0 {
                    assert_eq!(top, highest(x0, z0, q) + 1);
                }
            }
        }
        // Level 3: eight columns a side, every one looked at -- the level-3
        // voxel cell over the same columns, `cell_top(.., 8)`. Quads that a
        // pit sinks are among them (§9.9): under the same rule over the
        // surfaces, which is what a quad's top was until then, they stand
        // higher.
        let key = PatchKey::containing(3, -848, 4832);
        let [ox, oz] = key.origin();
        let mut sunk = 0;
        for j in -1..=PATCH_QUADS as i32 {
            for i in -1..=PATCH_QUADS as i32 {
                let (x0, z0) = (ox + i as i64 * 8, oz + j as i64 * 8);
                let top = quad_top(&gen, key, i, j);
                assert_eq!(top, gen.cell_top(x0 as i32, z0 as i32, 8) + 1);
                assert!(top <= highest(x0, z0, 8) + 1, "({i}, {j}): {top}");
                let whole = WorldGen::top_over(
                    &|x, z| gen.surface_height(x, z),
                    x0 as i32,
                    z0 as i32,
                    8,
                    8,
                );
                sunk += (top < whole + 1) as u32;
            }
        }
        // Wider: the sampled form of the same rule.
        let key = PatchKey::containing(6, -848, 4832);
        let [ox, oz] = key.origin();
        for (i, j) in [(0, 0), (9, 30), (31, 2)] {
            let (x0, z0) = (ox + i as i64 * 64, oz + j as i64 * 64);
            let top = quad_top(&gen, key, i, j);
            assert_eq!(
                top,
                gen.cell_top_sampled(x0 as i32, z0 as i32, 64, TOP_SAMPLES) + 1
            );
        }
        sunk
    }

    /// **A far crest grows few towers** (#422 on #437's summit rule). The
    /// zoom pairs of 2026-11-21 saw "thin vertical spires on peak tops and
    /// ridges" in the far terrain at 1,200 blocks: quads that held a summit
    /// stood at their highest column while their neighbours stood at their
    /// means. A quad's top is the voxel cell's ([`quad_top`]), so the far
    /// terrain follows the voxels' rule to the highest half's mean with
    /// nothing changed here -- and this holds it there, at the far terrain's
    /// own widths, the sampled ones included: over 1,792 blocks square
    /// around the default seed's highest peak, the quads that stand at
    /// least their own width above all four quads beside them.
    ///
    /// Measured: 12, 8 and 5 at quads of 8, 16 and 32. Under the highest
    /// column (#432's rule, which this is red on) they were 53, 24 and 9.
    ///
    /// A quad is held against what the four beside it draw of the ground
    /// with no cave in it (the rule over the surfaces): a quad beside one a
    /// pit has sunk stands over the pit at level 0 too, and that is the
    /// pit's wall, not a tower (§9.9; the voxels'
    /// `a_coarse_crest_grows_few_towers` says the same).
    #[test]
    fn a_far_crest_grows_few_towers() {
        /// Per far level, the most towers allowed. **Chosen, not derived**:
        /// the measured counts with a little room.
        const MOST: [(u32, usize); 3] = [(3, 14), (4, 10), (5, 6)];
        const SPAN: i32 = 1792;
        let gen = WorldGen::new(SEED);
        let (x_lo, z_lo) = (-3072 - 1024, -3232 - 1120);
        for (level, most) in MOST {
            let key = PatchKey::new(level, 0, 0);
            let q = key.quad() as i32;
            let n = SPAN / q;
            // Any quad of the level's grid, counted from the patch at the
            // origin: `quad_top` takes them all.
            let tops: Vec<i32> = (0..n * n)
                .map(|k| quad_top(&gen, key, x_lo / q + k % n, z_lo / q + k / n))
                .collect();
            let at = |i: i32, j: i32| tops[(j * n + i) as usize];
            // The top face the quad `(i, j)` would have with no cave in the
            // ground: the same rule, on the same samples, over the surfaces.
            let [ox, oz] = key.origin();
            let ground = |i: i32, j: i32| {
                WorldGen::top_over(
                    &|x, z| gen.surface_height(x, z),
                    ox as i32 + (x_lo / q + i) * q,
                    oz as i32 + (z_lo / q + j) * q,
                    q,
                    top_samples(key),
                ) + 1
            };
            let towers = (1..n - 1)
                .flat_map(|j| (1..n - 1).map(move |i| (i, j)))
                .filter(|&(i, j)| {
                    let beside = [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)];
                    beside.iter().all(|&(a, b)| at(i, j) - at(a, b) >= q)
                        && beside.iter().all(|&(a, b)| at(i, j) - ground(a, b) >= q)
                })
                .count();
            println!("quads of {q}: {towers} towers");
            assert!(
                towers <= most,
                "quads of {q}: {towers} quads stand alone at least {q} blocks above all four beside them, allowed {most}"
            );
        }
    }

    /// Where the voxels' own pit test measures, on the picture tests' land: its ground is
    /// full of pits (`worldgen`'s `a_coarse_top_shows_pit_floors_in_the_share_level_0_does`).
    const PITS: (i32, i32) = (-848, 4832);

    /// **A far quad of 8 wears what the level-3 cell over the same columns
    /// wears** (#422 on the colour morph's `top_block`): the same pick of
    /// the same column, so where the far terrain hands the ground to level 3
    /// no top changes colour -- a pit's floor stays where it was. Held
    /// against the node the game generates, cell by cell, over four level-3
    /// nodes of the pitted mountains, and round sinkholes of the game; both
    /// kinds of top must turn up.
    #[test]
    fn a_far_top_wears_what_the_voxel_cell_wears() {
        use crate::worldgen::{OreSet, TerrainBlocks};
        use cubara_voxel::{BlockId, Chunk};
        let blocks = TerrainBlocks {
            oak: None,
            ores: OreSet::EMPTY,
            grass: BlockId(1),
            soil: BlockId(2),
            stone: BlockId(3),
            rock: TerrainBlocks::plain_rock(BlockId(3)),
            ore: TerrainBlocks::plain_rock(BlockId(3)),
            loose: TerrainBlocks::no_loose(BlockId(3)),
            plant: cubara_voxel::BlockId::AIR,
            other_plants: [cubara_voxel::BlockId::AIR; 5],
            torches: TerrainBlocks::NO_TORCHES,
            water: cubara_voxel::BlockId(u16::MAX),
            moving_water: TerrainBlocks::STILL_WATER,
        };
        let (step, v) = (8, 4);
        assert_eq!(1i64 << FINEST_LEVEL, step as i64, "level 3's cell");
        let size = Chunk::SIZE as i32 * step;
        // How many tops round a place wear the surface block, and how many do not.
        let worn = |gen: &WorldGen, (mx, mz): (i32, i32)| {
            let (mut surface, mut others) = (0, 0);
            let mut nodes = std::collections::BTreeMap::new();
            for (nx, nz) in [(-1, -1), (0, -1), (-1, 0), (0, 0)] {
                let (ox, oz) = (
                    mx.div_euclid(size) * size + nx * size,
                    mz.div_euclid(size) * size + nz * size,
                );
                for lz in 0..Chunk::SIZE as i32 {
                    for lx in 0..Chunk::SIZE as i32 {
                        let (x0, z0) = (ox + lx * step, oz + lz * step);
                        // A river's cell is under water whichever of its columns is
                        // picked, and the far land draws its water over it.
                        if gen.touches_a_river(x0, z0, step)
                            || gen.river_cell(x0, z0, step).is_some()
                        {
                            continue;
                        }
                        let top = gen.cell_top(x0, z0, step);
                        let oy = top.div_euclid(size) * size;
                        let node = nodes
                            .entry((ox, oy, oz))
                            .or_insert_with(|| gen.generate_aniso([ox, oy, oz], step, v, blocks));
                        let block = node.get(lx as usize, ((top - oy) / v) as usize, lz as usize);
                        if !blocks.is_solid(block) {
                            continue; // every column a pit: level 3 draws the hole
                        }
                        let key = PatchKey::containing(FINEST_LEVEL, x0 as i64, z0 as i64);
                        let [px, pz] = key.origin();
                        let (i, j) = (
                            ((x0 as i64 - px) / step as i64) as i32,
                            ((z0 as i64 - pz) / step as i64) as i32,
                        );
                        let top = quad_top(gen, key, i, j);
                        let far = QuadGround::of(gen, key, [i, j], top, [top; 4], None).top;
                        let voxel = match block {
                            b if b == blocks.grass => [255, 0],
                            b if b == blocks.soil => [0, 255],
                            _ => [0, 0],
                        };
                        assert_eq!(
                            far, voxel,
                            "the cell at ({x0}, {z0}): level 3 wears {block:?} on top"
                        );
                        if far == [255, 0] {
                            surface += 1;
                        } else {
                            others += 1;
                        }
                    }
                }
            }
            [surface, others]
        };
        let [surface, floors] = worn(&WorldGen::over_test_land(SEED), PITS);
        assert!(
            surface > 500 && floors > 30,
            "{surface} tops wear the surface block, {floors} a pit's floor"
        );
        // And in the game, round three sinkholes: grass, and the bare rock of their walls.
        let game = WorldGen::new(SEED);
        let round = crate::worldgen::places::pits(&game, 3);
        let round: Vec<[i32; 2]> = round.into_iter().map(|at| worn(&game, at)).collect();
        assert!(
            round.iter().all(|n| n[0] > 500) && round.iter().any(|n| n[1] > 0),
            "{round:?} tops wear the surface block, and do not"
        );
    }

    /// **A far top shows a pit's floor in the share level 0's columns are
    /// pits**, at every quad width (#422 on `WorldGen::top_block`'s rule):
    /// over 1,024 blocks square of the pitted mountains, the tops that wear
    /// something other than the surface block number what the pit share of
    /// the ground says -- every column of it counted, so a sampled quad is
    /// held to the ground and not to its own samples. Before the rule the
    /// far terrain showed none.
    #[test]
    fn a_far_top_shows_pit_floors_in_the_share_level_0_does() {
        /// Per far level, how far the count may be from the expectation, as
        /// a share of it. **Chosen, not derived**: the pick is a hash per
        /// quad, so the count is a sample -- 1,010.5, 252.6 and 63.2 quads
        /// expected here at 8, 16 and 32 blocks (6.17% of the columns are
        /// pit), 1,010, 261 and 66 measured; the bounds are about three
        /// standard deviations of a count that size.
        const WITHIN: [(u32, f64); 3] = [(3, 0.1), (4, 0.2), (5, 0.35)];
        const SPAN: i32 = 1024;
        let gen = WorldGen::over_test_land(SEED);
        let (x_lo, z_lo) = (
            PITS.0.div_euclid(SPAN) * SPAN - SPAN / 2,
            PITS.1.div_euclid(SPAN) * SPAN - SPAN / 2,
        );
        let pit: Vec<bool> = (0..SPAN * SPAN)
            .map(|k| {
                let (x, z) = (x_lo + k % SPAN, z_lo + k / SPAN);
                gen.pit_floor(x, z, gen.surface_height(x, z)).is_some()
            })
            .collect();
        let expected_share = pit.iter().filter(|p| **p).count() as f64 / pit.len() as f64;
        for (level, within) in WITHIN {
            let q = 1i32 << level;
            let quads = (SPAN / q) * (SPAN / q);
            let expected = expected_share * quads as f64;
            let mut shown = 0;
            for k in 0..quads {
                let (x0, z0) = (x_lo + k % (SPAN / q) * q, z_lo + k / (SPAN / q) * q);
                let key = PatchKey::containing(level, x0 as i64, z0 as i64);
                let [px, pz] = key.origin();
                let (i, j) = (
                    ((x0 as i64 - px) / q as i64) as i32,
                    ((z0 as i64 - pz) / q as i64) as i32,
                );
                let top = quad_top(&gen, key, i, j);
                let wears = QuadGround::of(&gen, key, [i, j], top, [top; 4], None).top;
                shown += (wears != [255, 0]) as u32;
            }
            println!(
                "quads of {q}: {shown} of {quads} tops show a pit's floor, {expected:.1} expected ({:.2}% of the columns are pit)",
                100.0 * expected_share
            );
            assert!(expected > 8.0, "quads of {q}: too few pits to measure");
            assert!(
                (shown as f64 - expected).abs() <= within * expected,
                "quads of {q}: {shown} tops show a pit's floor, {expected:.1} expected"
            );
        }
    }

    /// A quad over ground with no riser at all (a column no neighbour is
    /// lower than) shows the surface block's side on a wall facing any way:
    /// `QuadGround::of`'s last fallback, the one a division by no risers at
    /// all would turn into nothing.
    #[test]
    fn a_wall_over_ground_with_no_risers_is_the_surface_blocks_side() {
        let gen = WorldGen::new(SEED);
        let key = PatchKey::new(0, 0, 0);
        let mut found = 0;
        for j in 1..31 {
            for i in 1..31 {
                let [ox, oz] = key.origin();
                let (x, z) = (ox as i32 + i, oz as i32 + j);
                let h = gen.column_top(x, z);
                let level = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .all(|&(dx, dz)| gen.column_top(x + dx, z + dz) >= h);
                if level {
                    found += 1;
                    let top = quad_top(&gen, key, i, j);
                    assert_eq!(
                        QuadGround::of(&gen, key, [i, j], top, [top; 4], None).sides,
                        [[255, 0]; 4],
                        "the column at ({x}, {z})"
                    );
                }
            }
        }
        assert!(found > 20, "only {found} columns without a riser");
    }

    /// **A wall is what level 0's risers facing its way are made of**
    /// (issue #423 decision 2), not what its own height would suggest: the
    /// risers of all the ground it stands for, which is its quad's columns
    /// and those of the quad beside it on that side, each as much as there is
    /// of them (`WorldGen::ground_faces` of both). Not the neighbour's where
    /// it stands in water; nor, for a quad of the ring round the patch, where
    /// the wall between them has no height. By the higher quad alone, a
    /// cliff's lip dressed the whole drop in its own few steps of turf.
    #[test]
    fn a_wall_shows_what_level_0_shows_that_way() {
        use crate::worldgen::GroundLayer;
        let unit = |v: f32| (v * 255.0).round() as u8;
        let (mut below, mut differing, mut both, mut at_the_edge) = (0, 0, 0, 0);
        // The mountain of each world (`places::mountain`): the game's slopes,
        // and the rock world's cliffs. The exact comparison holds on both;
        // the counts that tell the rules apart are of both together. And the
        // canyon's rim and the cliff in quads of 32, wide enough for a quad's
        // fall to bare its top: it must not bare its walls.
        let mountains = crate::worldgen::tests::worlds()
            .into_iter()
            .map(|(_, gen)| {
                let (mx, mz) = crate::worldgen::places::mountain(&gen);
                let key = PatchKey::containing(3, mx as i64, mz as i64);
                (gen, key)
            });
        let wide = cliffs().into_iter().filter(|c| c.2.level == 3);
        let wide = wide.map(|(_, gen, key)| {
            let [x, z] = key.origin();
            let q = key.quad();
            (gen, PatchKey::containing(5, x + 16 * q, z + 16 * q))
        });
        for (gen, key) in mountains.chain(wide) {
            let patch = generate(&gen, key);
            let gen = patch_gen(&gen, key);
            let [ox, oz] = key.origin();
            let q = key.quad();
            let level0 = |i: i32, j: i32| {
                let [x, z] = [ox + i as i64 * q, oz + j as i64 * q];
                gen.ground_faces(x as i32, z as i32, q as i32, face_samples(key))
            };
            let stands = |i: i32, j: i32| {
                let (top, water) = quad_water(&gen, key, i, j);
                standing(top, water)
            };
            for f in &patch.faces {
                // A sheet of water shows the sea, not the ground under it: the
                // quad's ground mix is of the seabed (the coast of the rock
                // world is in this patch).
                if f.water {
                    continue;
                }
                // The quads the face belongs to: a wall's run along its line.
                let quads: Vec<(u8, u8)> = match f.dir {
                    FaceDir::Top => vec![(f.i0, f.j0)],
                    FaceDir::NegX => (f.j0..f.j1).map(|j| (f.i0, j)).collect(),
                    FaceDir::PosX => (f.j0..f.j1).map(|j| (f.i0 - 1, j)).collect(),
                    FaceDir::NegZ => (f.i0..f.i1).map(|i| (i, f.j0)).collect(),
                    FaceDir::PosZ => (f.i0..f.i1).map(|i| (i, f.j0 - 1)).collect(),
                };
                assert!(!quads.is_empty(), "{f:?}");
                for (i, j) in quads {
                    let g = patch.ground[j as usize * PATCH_QUADS + i as usize];
                    let (i, j) = (i as i32, j as i32);
                    let own = level0(i, j);
                    if f.dir == FaceDir::Top {
                        assert_eq!((f.mix, f.open), (g.top, unit(own.top_open)), "{f:?}");
                        continue;
                    }
                    let d = f.dir as usize - 1;
                    assert_eq!((f.mix, f.open), (g.sides[d], g.side_open[d]), "{f:?}");
                    let [dx, dz] = GROUND_DIRECTIONS[d];
                    let (a, b) = (i + dx, j + dz);
                    let inside = [a, b].iter().all(|v| (0..PATCH_QUADS as i32).contains(v));
                    let dry = !stands(a, b).1;
                    let counts = dry && (inside || stands(i, j).0 > stands(a, b).0);
                    let beyond = level0(a, b);
                    let area = |s: [f32; 3]| s[0] + s[1] + s[2];
                    let (mine, theirs) = (area(own.sides[d]), area(beyond.sides[d]));
                    let (mix, open) = if counts && theirs > 0.0 {
                        let all = mine + theirs;
                        let share = |l: usize| unit((own.sides[d][l] + beyond.sides[d][l]) / all);
                        let open = own.side_open[d] * mine + beyond.side_open[d] * theirs;
                        (Some([share(0), share(1)]), unit(open / all))
                    } else {
                        let alone = own.share(d, GroundLayer::Surface).map(|surface| {
                            let soil = own.share(d, GroundLayer::Soil).unwrap();
                            [unit(surface), unit(soil)]
                        });
                        (alone, unit(own.side_open[d]))
                    };
                    assert_eq!(f.open, open, "{f:?}");
                    let Some(mix) = mix else { continue };
                    assert_eq!(f.mix, mix, "{f:?}");
                    if f.mix[1] > 0 {
                        below += 1;
                    }
                    // Its direction's own mix, not another's.
                    if g.sides.iter().any(|s| *s != g.sides[d]) {
                        differing += 1;
                    }
                    // Not the quad's own alone.
                    let alone = own.share(d, GroundLayer::Surface).map(unit);
                    if alone != Some(f.mix[0]) {
                        both += 1;
                        if !inside {
                            at_the_edge += 1;
                        }
                    }
                }
            }
        }
        assert!(
            below > 200,
            "only {below} walls show anything under the surface block"
        );
        assert!(
            differing > 200,
            "only {differing} walls tell one direction from another"
        );
        assert!(
            both > 200 && at_the_edge > 5,
            "only {both} walls differ from their quad's own, {at_the_edge} at the edge"
        );
    }

    /// **A neighbour in water lends a wall nothing**: its risers are the
    /// bed's. The same neighbour dry does, so the test can tell.
    #[test]
    fn a_neighbour_in_water_lends_a_wall_no_stone() {
        const N: usize = PATCH_QUADS;
        let gen = WorldGen::new(SEED);
        let key = PatchKey::new(3, 0, 0);
        let east = GROUND_DIRECTIONS.iter().position(|d| *d == [1, 0]).unwrap();
        // Quad (0, 0) with a riser of turf, the one east of it with three of
        // stone.
        let mut risers = vec![Risers([[0.0; 4]; 4]); N * N];
        risers[0] = Risers([[1.0, 0.0, 1.0, 0.0]; 4]);
        risers[1] = Risers([[0.0, 0.0, 3.0, 0.0]; 4]);
        let tops = [10; TOPS_SIDE * TOPS_SIDE];
        for (level, turf) in [(100, 255), (DRY, 64)] {
            let mut water = [DRY; TOPS_SIDE * TOPS_SIDE];
            water[TOPS_SIDE + 2] = level;
            let turfed = QuadGround {
                sides: [[255, 0]; 4],
                ..QuadGround::WATER
            };
            let mut ground = vec![turfed; N * N];
            stand_walls(&gen, key, &tops, &water, &[], &risers, &mut ground);
            assert_eq!(ground[0].sides[east], [turf, 0], "water at {level}");
        }
    }

    /// A wall of a far patch, over one quad of its run: its height in blocks
    /// and the share of it that is stone -- as drawn, by its quad alone (the
    /// rule before), and on level 0's risers facing its way between the
    /// middles of the two quads it stands between. Walls of no height, water,
    /// and walls where level 0 has no such riser there are left out.
    struct FarWall {
        rise: f64,
        drawn: f64,
        alone: f64,
        level0: f64,
    }

    fn far_walls(gen: &WorldGen, key: PatchKey) -> Vec<FarWall> {
        let patch = generate(gen, key);
        // (Remembered: the same columns are asked over and over.)
        let gen = &patch_gen(gen, key);
        let q = key.quad() as i32;
        let [ox, oz] = key.origin().map(|v| v as i32);
        let stone = |mix: [u8; 2]| 1.0 - (f64::from(mix[0]) + f64::from(mix[1])) / 255.0;
        let mut walls = Vec::new();
        for f in patch.faces.iter().filter(|f| !f.water && f.rise > 0) {
            let quads: Vec<(u8, u8)> = match f.dir {
                FaceDir::Top => continue,
                FaceDir::NegX => (f.j0..f.j1).map(|j| (f.i0, j)).collect(),
                FaceDir::PosX => (f.j0..f.j1).map(|j| (f.i0 - 1, j)).collect(),
                FaceDir::NegZ => (f.i0..f.i1).map(|i| (i, f.j0)).collect(),
                FaceDir::PosZ => (f.i0..f.i1).map(|i| (i, f.j0 - 1)).collect(),
            };
            let d = f.dir as usize - 1;
            let [dx, dz] = GROUND_DIRECTIONS[d];
            for (i, j) in quads {
                let (i, j) = (i as i32, j as i32);
                let from = [ox + i * q + dx * q / 2, oz + j * q + dz * q / 2];
                let [surface, soil, rock] = gen.ground_faces(from[0], from[1], q, q).sides[d];
                let area = surface + soil + rock;
                if area == 0.0 {
                    continue;
                }
                let at = (j + 1) as usize * TOPS_SIDE + (i + 1) as usize;
                let beside = GROUND_DIRECTIONS.map(|[dx, dz]| {
                    patch.tops[at.wrapping_add_signed((dz * TOPS_SIDE as i32 + dx) as isize)]
                });
                let own = QuadGround::of(gen, key, [i, j], patch.tops[at], beside, None);
                walls.push(FarWall {
                    rise: f64::from(f.rise),
                    drawn: stone(f.mix),
                    alone: stone(own.sides[d]),
                    level0: f64::from(rock / area),
                });
            }
        }
        walls
    }

    /// The share of stone by area of `walls`: drawn, by the quad alone, and
    /// level 0's; and how many there are.
    fn stone_of<'a>(walls: impl Iterator<Item = &'a FarWall>) -> ([f64; 3], usize) {
        let (mut sum, mut area, mut count) = ([0.0; 3], 0.0, 0);
        for w in walls {
            let add = [w.drawn, w.alone, w.level0];
            sum.iter_mut().zip(add).for_each(|(s, v)| *s += v * w.rise);
            area += w.rise;
            count += 1;
        }
        (sum.map(|s| s / area), count)
    }

    /// The highest step up of a canyon's wall: walking from its middle along
    /// the four ways, where the ground climbs most over 32 blocks.
    fn rim(gen: &WorldGen, [x, z]: [i32; 2]) -> [i32; 2] {
        let steps = (0..100).flat_map(|k| {
            GROUND_DIRECTIONS.map(|[dx, dz]| {
                let at = [x + dx * k * 32, z + dz * k * 32];
                let over = [at[0] + dx * 32, at[1] + dz * 32];
                let climb = gen.column_top(over[0], over[1]) - gen.column_top(at[0], at[1]);
                (climb, over)
            })
        });
        steps.max_by_key(|&(climb, _)| climb).expect("a step").1
    }

    /// The far patches the two tests below look at, found by rule: at the rim
    /// of a canyon (`places::canyon`, then [`rim`]: its walls are the sheer
    /// cliffs of the game's land) and at a face of rock (`places::face`), in
    /// quads of 8 and of 16.
    fn cliffs() -> Vec<(&'static str, WorldGen, PatchKey)> {
        use crate::worldgen::places;
        let mut out = Vec::new();
        // The canyon of the game's world, and the steepest of the land's own
        // slopes (the place `ground_tests::STEEPEST` found by
        // search): without a canyon or such a slope the walls are turf.
        let assets = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let registry = cubara_voxel::BlockRegistry::load(&assets.join("blocks")).unwrap();
        let surfaces = crate::worldgen::biome::Surfaces::load(&assets, &registry).unwrap();
        let surfaces = std::sync::Arc::new(surfaces);
        let game = crate::worldgen::tests::worlds().remove(0).1;
        let game = game.with_biomes(surfaces.clone());
        let steep = WorldGen::new(1_234).with_biomes(surfaces);
        let [x, z] = rim(&game, places::canyon(&game).expect("a canyon"));
        for level in [3, 4] {
            for (name, gen, x, z) in [("canyon", &game, x, z), ("cliff", &steep, 19_808, -23_008)] {
                let key = PatchKey::containing(level, x.into(), z.into());
                out.push((name, gen.clone(), key));
            }
        }
        out
    }

    /// **A tall wall at a canyon's rim and at a cliff shows the stone level 0
    /// does**: of the walls taller than their quad is wide, the share of
    /// stone is within 0.1 (chosen, not derived) of that of level 0's risers
    /// facing their way between the middles of their two quads. So are the
    /// **lips** among them, those whose higher quad alone shows under a
    /// quarter stone: by it alone they were far off, turf hung over the rock.
    #[test]
    fn a_cliffs_far_wall_wears_its_rock() {
        for name in ["canyon", "cliff"] {
            let mut walls = Vec::new();
            for (_, gen, key) in cliffs().into_iter().filter(|c| c.0 == name) {
                let q = key.quad() as f64;
                walls.extend(far_walls(&gen, key).into_iter().filter(|w| w.rise > q));
            }
            let ([drawn, alone, level0], count) = stone_of(walls.iter());
            // The lips: tall walls whose higher quad alone shows little stone.
            let ([lip, lip_alone, lip_level0], lips) =
                stone_of(walls.iter().filter(|w| w.alone < 0.25));
            eprintln!(
                "{name}: {count} tall walls, stone {drawn:.3} drawn, {alone:.3} by the higher quad \
                 alone, {level0:.3} level 0; {lips} lips: {lip:.3}, {lip_alone:.3}, {lip_level0:.3}"
            );
            assert!(count > 50, "{name}: only {count} tall walls");
            assert!(
                (drawn - level0).abs() <= 0.1,
                "{name}: {drawn} for {level0}"
            );
            assert!(lips >= 5, "{name}: only {lips} lips");
            assert!((lip - lip_level0).abs() <= 0.1, "{name}: lips {lip}");
            assert!((lip_alone - lip_level0).abs() > 0.3, "{name}: {lip_alone}");
        }
    }

    /// **Over whole patches the walls' stone, by area, is no further from
    /// level 0's than it was** by the higher quad alone: the gentle ground
    /// does not pay for the cliffs.
    #[test]
    fn a_patchs_walls_are_no_further_from_level_0s_stone() {
        for (name, gen, key) in cliffs() {
            let walls = far_walls(&gen, key);
            let ([drawn, alone, level0], count) = stone_of(walls.iter());
            eprintln!(
                "{name} at quads of {}: {count} walls, stone {drawn:.3} drawn, {alone:.3} by \
                 the higher quad alone, {level0:.3} level 0",
                key.quad()
            );
            // (A thousandth of play: a mix is rounded to 255ths.)
            assert!(
                (drawn - level0).abs() <= (alone - level0).abs() + 0.001,
                "{name}: {drawn} and {alone} for {level0}"
            );
        }
    }

    /// **A whole mountain's walls, level by level, against level 0**: the share
    /// of stone by area in every far wall over a square of 2,048 blocks, at
    /// quads of 8 to 128, and in all of level 0's risers over the same square.
    /// Nowhere more than 0.01 too rocky or 0.03 short of rock (both chosen,
    /// not derived): a mountain that is stone from afar and grass close by is
    /// the fault this must not bring back. And **a cliff keeps its rock**: at
    /// quads of 32 and 64 the walls of a canyon's rim and of a cliff show at
    /// least 0.7 (chosen) of level 0's stone.
    ///
    /// By hand, millions of columns are too many for the suite:
    /// `cargo test -p cubara-world --release --lib -- --ignored --nocapture
    /// a_whole_mountains_walls_from_afar`
    #[test]
    #[ignore = "a measurement over millions of columns; run with --release"]
    fn a_whole_mountains_walls_from_afar() {
        use crate::worldgen::{biome::Surfaces, places, tests::worlds};
        const WIDE: i32 = 2_048;
        let assets = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let registry = cubara_voxel::BlockRegistry::load(&assets.join("blocks")).unwrap();
        let surfaces = std::sync::Arc::new(Surfaces::load(&assets, &registry).unwrap());
        let mut failures = Vec::new();
        // Each world's highest summit; and in the game's, young ranges, old
        // ones and a plain.
        let mut squares = Vec::new();
        for (world, plain) in worlds() {
            let gen = plain.with_biomes(surfaces.clone());
            squares.push((world, "summit", gen.clone(), places::peaks(&gen, 1)[0]));
            if world == "game" {
                for (name, at) in [
                    ("young", (-1_536, 1_536)),
                    ("old", (20_992, -20_992)),
                    ("plain", (-17_408, -33_792)),
                ] {
                    squares.push((world, name, gen.clone(), at));
                }
            }
        }
        for (world, name, gen, (px, pz)) in squares {
            let [x0, z0] = [px, pz].map(|v| (v - WIDE / 2).div_euclid(128) * 128);
            let (mut stone, mut all) = (0.0, 0.0);
            for k in 0..(WIDE / 256) * (WIDE / 256) {
                let [x, z] = [x0 + k % (WIDE / 256) * 256, z0 + k / (WIDE / 256) * 256];
                let tile = gen.tiled([x - 2, z - 2], [x + 257, z + 257]).remembering();
                for side in tile.ground_faces(x, z, 256, 256).sides {
                    stone += f64::from(side[2]);
                    all += side.iter().map(|&a| f64::from(a)).sum::<f64>();
                }
            }
            let truth = stone / all;
            for level in 3..=7u32 {
                let q = 1i32 << level;
                let size = i64::from(32 * q);
                let inside =
                    |v: i64, from: i32| (i64::from(from)..i64::from(from + WIDE)).contains(&v);
                let (mut drawn, mut area) = (0.0, 0.0);
                let across = |from: i32| {
                    i64::from(from).div_euclid(size)..=i64::from(from + WIDE - 1).div_euclid(size)
                };
                for pz in across(z0) {
                    for px in across(x0) {
                        let key = PatchKey::new(level, px as i32, pz as i32);
                        let patch = generate(&gen, key);
                        let [ox, oz] = key.origin();
                        for f in patch.faces.iter().filter(|f| !f.water && f.rise > 0) {
                            let quads: Vec<(u8, u8)> = match f.dir {
                                FaceDir::Top => continue,
                                FaceDir::NegX => (f.j0..f.j1).map(|j| (f.i0, j)).collect(),
                                FaceDir::PosX => (f.j0..f.j1).map(|j| (f.i0 - 1, j)).collect(),
                                FaceDir::NegZ => (f.i0..f.i1).map(|i| (i, f.j0)).collect(),
                                FaceDir::PosZ => (f.i0..f.i1).map(|i| (i, f.j0 - 1)).collect(),
                            };
                            for (i, j) in quads {
                                if !inside(ox + i64::from(i32::from(i) * q), x0)
                                    || !inside(oz + i64::from(i32::from(j) * q), z0)
                                {
                                    continue;
                                }
                                let rock =
                                    1.0 - (f64::from(f.mix[0]) + f64::from(f.mix[1])) / 255.0;
                                drawn += rock * f64::from(f.rise);
                                area += f64::from(f.rise);
                            }
                        }
                    }
                }
                let drawn = drawn / area;
                let line = format!(
                    "MOUNTAIN {world} {name}, at ({px}, {pz}), quads of {q}: \
                     stone {drawn:.3} drawn, {truth:.3} level 0"
                );
                println!("{line}");
                if !(-0.03..=0.01).contains(&(drawn - truth)) {
                    failures.push(line);
                }
            }
        }
        for (name, gen, key) in cliffs() {
            // (The same places, at the wider quads.)
            let [x, z] = key.origin();
            let q = key.quad();
            let level = key.level + 2;
            let key = PatchKey::containing(level, x + 16 * q, z + 16 * q);
            let ([drawn, _, level0], count) = stone_of(far_walls(&gen, key).iter());
            let line = format!(
                "CLIFF {name} at quads of {}: {count} walls, stone {drawn:.3} drawn, {level0:.3} \
                 level 0",
                key.quad()
            );
            println!("{line}");
            if count == 0 || drawn < 0.7 * level0 {
                failures.push(line);
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// **The far terrain's blocks are on the world's block grid**, and on
    /// the grid of the voxel rings' coarse cells where the two meet: a quad
    /// of level `L` has its corners on multiples of `2^L` blocks, and at
    /// level 0 its top is the top face of the column it is.
    #[test]
    fn the_steps_are_on_the_block_grid() {
        let gen = WorldGen::new(SEED);
        for key in [
            PatchKey::new(0, 3, -2),
            PatchKey::new(3, -5, 1),
            PatchKey::new(6, 0, 0),
        ] {
            let [ox, oz] = key.origin();
            assert_eq!(ox.rem_euclid(key.quad()), 0);
            assert_eq!(oz.rem_euclid(key.quad()), 0);
        }
        // A level-3 quad is one 8-block cell of the coarsest voxel ring;
        // coarser quads are whole numbers of them.
        for level in 3..9 {
            assert_eq!(PatchKey::new(level, 1, 1).quad() % 8, 0);
        }
        let key = PatchKey::new(0, 3, -2);
        let patch = generate(&gen, key);
        let [ox, oz] = key.origin();
        for j in -1..=PATCH_QUADS as i32 {
            for i in -1..=PATCH_QUADS as i32 {
                let column = gen.column_top((ox + i as i64) as i32, (oz + j as i64) as i32);
                assert_eq!(patch.top(i, j), column + 1, "quad ({i}, {j})");
            }
        }
    }

    /// **A step of `k` blocks is a wall of exactly `k` blocks**: over tops
    /// with steps of every size, each line between two quads of a patch has
    /// one wall where they differ -- on the line, as tall as the difference,
    /// hanging from the higher, facing the lower -- and none where they are
    /// level.
    #[test]
    fn a_step_of_k_blocks_is_a_wall_of_exactly_k_blocks() {
        const N: i32 = PATCH_QUADS as i32;
        let mut steps = 0;
        for (n, key) in KEYS.into_iter().enumerate() {
            for span in [2, 3, 40] {
                let top = rough(n as u64 * 31 + span as u64, span);
                let faces = mesh_plain(key, &tops_from(&top));
                // Every wall, by the unit of quad line it stands on:
                // (faces along x?, line, quad along it) -> the wall.
                let mut on = std::collections::HashMap::new();
                for f in walls(&faces) {
                    let along_x = matches!(f.dir, FaceDir::PosX | FaceDir::NegX);
                    assert_eq!(f.i0 == f.i1, along_x, "{f:?}");
                    assert_eq!(f.j0 == f.j1, !along_x, "{f:?}");
                    let (line, run) = if along_x {
                        (f.i0, f.j0..f.j1)
                    } else {
                        (f.j0, f.i0..f.i1)
                    };
                    assert!(!run.is_empty(), "{f:?} has no length");
                    for k in run {
                        let before = on.insert((along_x, line as i32, k as i32), *f);
                        assert!(before.is_none(), "two walls on one line: {f:?} {before:?}");
                    }
                }
                for along_x in [true, false] {
                    for line in 1..N {
                        for k in 0..N {
                            let (below, above) = if along_x {
                                (top(line - 1, k), top(line, k))
                            } else {
                                (top(k, line - 1), top(k, line))
                            };
                            let wall = on.get(&(along_x, line, k));
                            if below == above {
                                assert!(wall.is_none(), "a wall between level quads: {wall:?}");
                                continue;
                            }
                            steps += 1;
                            let wall = wall.unwrap_or_else(|| {
                                panic!("{key:?}: no wall on line {line} at {k}, {below} to {above}")
                            });
                            let want = match (along_x, below > above) {
                                (true, true) => FaceDir::PosX,
                                (true, false) => FaceDir::NegX,
                                (false, true) => FaceDir::PosZ,
                                (false, false) => FaceDir::NegZ,
                            };
                            assert_eq!(wall.dir, want, "{wall:?}");
                            assert_eq!(wall.top, below.max(above), "{wall:?}");
                            assert_eq!(wall.rise, below.abs_diff(above), "{wall:?}");
                            assert!(!wall.border, "{wall:?}");
                            // Exactly the step: its foot is the lower top.
                            assert_eq!(wall.bottom(99), below.min(above), "{wall:?}");
                        }
                    }
                }
            }
        }
        assert!(steps > 20_000, "only {steps} steps tried");
    }

    /// The tops are the quads: each quad is under exactly one top, at its
    /// own height.
    #[test]
    fn every_quad_is_under_one_top_at_its_height() {
        for (n, key) in KEYS.into_iter().enumerate() {
            for span in [1, 2, 40] {
                let top = rough(n as u64 * 17 + span as u64, span);
                let faces = mesh_plain(key, &tops_from(&top));
                let mut under = [0u8; PATCH_QUADS * PATCH_QUADS];
                for f in faces.iter().filter(|f| f.dir == FaceDir::Top) {
                    assert!(f.i0 < f.i1 && f.j0 < f.j1, "{f:?}");
                    assert_eq!((f.rise, f.border), (0, false), "{f:?}");
                    for j in f.j0..f.j1 {
                        for i in f.i0..f.i1 {
                            under[j as usize * PATCH_QUADS + i as usize] += 1;
                            assert_eq!(f.top, top(i as i32, j as i32), "{f:?} over ({i}, {j})");
                        }
                    }
                }
                assert!(
                    under.iter().all(|&n| n == 1),
                    "{key:?}: a quad under {under:?}"
                );
            }
        }
    }

    /// **Equal neighbours merge**, within a cell of [`JOIN_GRID`]. A level-0
    /// patch is two cells by two: level ground is nine tops a cell -- its
    /// 14 x 14 inside as one, its four edge rows, its four corners -- where
    /// the unmerged cell has 256, and one wall along each cell's stretch of
    /// the patch's edge. Two plateaus are that again on either side of one
    /// wall a cell long. Ground with no two neighbours alike merges nothing.
    #[test]
    fn equal_neighbours_merge() {
        let key = PatchKey::new(0, 0, 0);
        let count = |faces: &[Face], dir: FaceDir| faces.iter().filter(|f| f.dir == dir).count();
        let flat = mesh_plain(key, &tops_from(|_, _| 30));
        assert_eq!(count(&flat, FaceDir::Top), 4 * 9);
        // The inside of the first cell, in one piece.
        assert!(
            flat.contains(&Face {
                dir: FaceDir::Top,
                i0: 1,
                j0: 1,
                i1: 15,
                j1: 15,
                top: 30,
                rise: 0,
                border: false,
                mix: [255, 0],
                open: 255,
                trees: 0,
                water: false,
                rock: 0,
                surface: 0,
                mean: 0,
            }),
            "{flat:?}"
        );
        assert_eq!(walls(&flat).count(), 8);
        for wall in walls(&flat) {
            assert!(wall.border && wall.rise == 0, "{wall:?}");
            assert_eq!(
                (wall.i1 - wall.i0) + (wall.j1 - wall.j0),
                16,
                "{wall:?} does not run its cell's length"
            );
        }

        // Two plateaus, the step along x = 5: inside the first cells, so
        // it cuts their insides in two and adds nothing else.
        let two = mesh_plain(key, &tops_from(|i, _| if i < 5 { 30 } else { 37 }));
        let inner: Vec<_> = walls(&two).filter(|f| !f.border).copied().collect();
        let wall = |j0: u8, j1: u8| Face {
            dir: FaceDir::NegX,
            i0: 5,
            j0,
            i1: 5,
            j1,
            top: 37,
            rise: 7,
            border: false,
            mix: [255, 0],
            open: 255,
            trees: 0,
            water: false,
            rock: 0,
            surface: 0,
            mean: 0,
        };
        assert_eq!(inner, vec![wall(0, 16), wall(16, 32)]);
        // Each of the two cells it crosses: the inside in two, and its two
        // edge rows along x in two.
        assert_eq!(count(&two, FaceDir::Top), 4 * 9 + 2 * 3);

        // Level ground of which one quad is shut in a little more than the
        // rest: that quad is a top of its own, with its own openness.
        let mut ground = [QuadGround::PLAIN; PATCH_QUADS * PATCH_QUADS];
        ground[5 * PATCH_QUADS + 7].top_open = 200;
        let shaded = mesh(key, &tops_from(|_, _| 30), &NO_WATER, &ground);
        let own: Vec<_> = shaded.iter().filter(|f| f.open == 200).collect();
        assert_eq!(own.len(), 1, "{own:?}");
        assert_eq!((own[0].i0, own[0].j0, own[0].i1, own[0].j1), (7, 5, 8, 6));
        assert!(count(&shaded, FaceDir::Top) > 4 * 9);

        // Level ground of which one quad shows a pit's floor: a top of its
        // own again, wearing the floor, and no other top wears it.
        let mut ground = [QuadGround::PLAIN; PATCH_QUADS * PATCH_QUADS];
        ground[9 * PATCH_QUADS + 3].top = [0, 0];
        let pitted = mesh(key, &tops_from(|_, _| 30), &NO_WATER, &ground);
        let own: Vec<_> = pitted
            .iter()
            .filter(|f| f.dir == FaceDir::Top && f.mix != [255, 0])
            .collect();
        assert_eq!(own.len(), 1, "{own:?}");
        assert_eq!(
            (own[0].i0, own[0].j0, own[0].i1, own[0].j1, own[0].mix),
            (3, 9, 4, 10, [0, 0])
        );
        assert!(count(&pitted, FaceDir::Top) > 4 * 9);

        // Above the grid a quad is a cell: level ground is a top a quad.
        let above = mesh_plain(PatchKey::new(4, 0, 0), &tops_from(|_, _| 30));
        assert_eq!(count(&above, FaceDir::Top), PATCH_QUADS * PATCH_QUADS);
        assert!(walls(&above).all(|f| f.border));

        // Nothing alike: a top a quad.
        let none = mesh_plain(key, &tops_from(|i, j| i * 40 + j));
        assert_eq!(count(&none, FaceDir::Top), PATCH_QUADS * PATCH_QUADS);
        assert_eq!(walls(&none).filter(|f| !f.border).count(), 2 * 31 * 32);
    }

    /// **No face crosses a line of [`JOIN_GRID`], and a top that touches one
    /// is a single quad deep there** -- what the join to the voxels rests on
    /// (`cubara_render::far::join` moves the corners a quad inside the box's
    /// side, and a wall is in the box or out of it as a whole). On level
    /// ground, where everything that may merge does.
    #[test]
    fn no_face_crosses_the_join_grid() {
        for key in [
            PatchKey::new(0, 3, 2),
            PatchKey::new(1, -1, 0),
            PatchKey::new(2, 5, -4),
            PatchKey::new(3, 0, 0),
            PatchKey::new(4, -2, 1),
            PatchKey::new(6, 0, 3),
        ] {
            let q = key.quad();
            let [ox, oz] = key.origin();
            let faces = mesh_plain(key, &tops_from(|_, _| 30));
            let mut merged = false;
            for f in &faces {
                // In blocks.
                let (x0, x1) = (ox + f.i0 as i64 * q, ox + f.i1 as i64 * q);
                let (z0, z1) = (oz + f.j0 as i64 * q, oz + f.j1 as i64 * q);
                // A quad wider than the grid crosses its lines as it is; a
                // face must not be more than one of those.
                let cell = JOIN_GRID.max(q);
                for (lo, hi) in [(x0, x1), (z0, z1)] {
                    assert!(
                        hi == lo || lo.div_euclid(cell) == (hi - 1).div_euclid(cell),
                        "{key:?}: {f:?} crosses a line, {lo}..{hi}"
                    );
                }
                merged |= (x1 - x0) > q || (z1 - z0) > q;
                if f.dir != FaceDir::Top {
                    continue;
                }
                let on_line = |v: i64| v.rem_euclid(JOIN_GRID) == 0;
                if on_line(x0) || on_line(x1) {
                    assert_eq!(x1 - x0, q, "{key:?}: {f:?} is wide against a line");
                }
                if on_line(z0) || on_line(z1) {
                    assert_eq!(z1 - z0, q, "{key:?}: {f:?} is deep against a line");
                }
            }
            // And the limits are limits, not a ban: below the level where a
            // quad is a cell, something did merge.
            assert_eq!(merged, key.level < 4, "{key:?}");
        }
    }

    /// Two patches of one level side by side agree on the quads along their
    /// shared edge: each one's apron is the other's own row. So the wall on
    /// that edge is exact, as inside a patch.
    #[test]
    fn neighbouring_patches_agree_on_the_quads_along_their_edge() {
        let gen = WorldGen::new(SEED);
        const N: i32 = PATCH_QUADS as i32;
        // (5, -27, 151) is in the mountains.
        for key in [
            PatchKey::new(0, 2, 5),
            PatchKey::new(3, 2, 5),
            PatchKey::new(5, -27, 151),
        ] {
            let a = generate(&gen, key);
            let east = generate(&gen, PatchKey::new(key.level, key.x + 1, key.z));
            let south = generate(&gen, PatchKey::new(key.level, key.x, key.z + 1));
            let mut differ = false;
            for k in 0..N {
                assert_eq!(a.top(N, k), east.top(0, k), "{key:?} east, {k}");
                assert_eq!(a.top(N - 1, k), east.top(-1, k), "{key:?} east, {k}");
                assert_eq!(a.top(k, N), south.top(k, 0), "{key:?} south, {k}");
                assert_eq!(a.top(k, N - 1), south.top(k, -1), "{key:?} south, {k}");
                differ |= a.top(N, k) != a.top(N - 1, k);
            }
            if key.level == 5 {
                assert!(differ, "level ground in the mountains proves nothing");
            }
        }
    }

    /// The patch covering the block column `(x, z)`, if any.
    fn patch_at(patches: &[PatchHeights], x: i64, z: i64) -> Option<&PatchHeights> {
        patches.iter().find(|p| {
            let [ox, oz] = p.key.origin();
            (ox..ox + p.key.size()).contains(&x) && (oz..oz + p.key.size()).contains(&z)
        })
    }

    /// Where the column `(x, z)` of `p` stands: its quad's top, or the
    /// water top of a quad of water (`PatchHeights::stands`).
    fn top_at(p: &PatchHeights, x: i64, z: i64) -> i32 {
        let [ox, oz] = p.key.origin();
        let q = p.key.quad();
        p.stands(((x - ox) / q) as i32, ((z - oz) / q) as i32).0
    }

    /// How far short of closing the worst edge falls, over everything a view
    /// selects: for every stretch of every patch's edge with another patch
    /// beyond it, the wall there must reach from this patch's top down to
    /// the other's, whatever the other's level. Returns `(stretches checked,
    /// of them between levels, the worst shortfall in blocks -- zero or less
    /// when all close)`. `skirt_of` is the skirt a patch's edge walls are
    /// given.
    fn worst_gap(
        patches: &[PatchHeights],
        skirt_of: impl Fn(&PatchHeights) -> i32,
    ) -> (usize, usize, i32) {
        const N: i64 = PATCH_QUADS as i64;
        let (mut checked, mut between, mut worst) = (0, 0, i32::MIN);
        for p in patches {
            let [ox, oz] = p.key.origin();
            let q = p.key.quad();
            // Each edge: the wall's direction, and for quad `k` along it, the
            // column just inside and the step to the column just outside.
            let edges = [
                (FaceDir::NegX, 0u8, true),
                (FaceDir::PosX, N as u8, true),
                (FaceDir::NegZ, 0u8, false),
                (FaceDir::PosZ, N as u8, false),
            ];
            for (dir, line, along_x) in edges {
                let inside = if line == 0 { 0 } else { N - 1 };
                let outside = if line == 0 { -1 } else { N * q };
                for k in 0..N {
                    // One face, or in a canyon's rock one a band, from the
                    // top down; only the lowest is the edge's and hangs a skirt.
                    let mut wall: Vec<&Face> = p
                        .faces
                        .iter()
                        .filter(|f| {
                            let (at, run) = if along_x {
                                (f.i0, f.j0..f.j1)
                            } else {
                                (f.j0, f.i0..f.i1)
                            };
                            f.dir == dir && at == line && run.contains(&(k as u8))
                        })
                        .collect();
                    wall.sort_by_key(|f| -f.top);
                    let (Some(highest), Some(lowest)) = (wall.first(), wall.last()) else {
                        panic!("{:?}: no wall on edge {dir:?} at {k}", p.key);
                    };
                    for w in wall.windows(2) {
                        let under = w[0].top - w[0].rise as i32;
                        assert_eq!(
                            (w[1].top, w[0].border),
                            (under, false),
                            "{:?}: {w:?}",
                            p.key
                        );
                    }
                    assert!(lowest.border, "{:?}: {lowest:?}", p.key);
                    let (mine, wet) = if along_x {
                        p.stands(inside as i32, k as i32)
                    } else {
                        p.stands(k as i32, inside as i32)
                    };
                    assert_eq!(
                        (highest.top, highest.water),
                        (mine, wet),
                        "{:?}: {wall:?}",
                        p.key
                    );
                    let foot = lowest.bottom(skirt_of(p));
                    // Along this quad's edge, every neighbour beyond it.
                    let mut s = 0;
                    while s < q {
                        let (x, z) = if along_x {
                            (ox + outside, oz + k * q + s)
                        } else {
                            (ox + k * q + s, oz + outside)
                        };
                        let Some(other) = patch_at(patches, x, z) else {
                            // The edge of the view, or the voxels' hole.
                            s += q;
                            continue;
                        };
                        let theirs = top_at(other, x, z);
                        checked += 1;
                        if other.key.level != p.key.level {
                            between += 1;
                        }
                        if mine > theirs {
                            worst = worst.max(foot - theirs);
                        }
                        s += q.min(other.key.quad());
                    }
                }
            }
        }
        (checked, between, worst)
    }

    /// The views the watertightness property is tried on: three seeds, an
    /// eye on the ground, one on a hill and one in flight, to 40 km, with
    /// the voxels' hole -- so rough land splits some patches two levels
    /// below their neighbours.
    fn watertight_views() -> Vec<(u64, FarView)> {
        let pixel = std::f64::consts::FRAC_PI_3 / 1080.0;
        let mut out = Vec::new();
        for (seed, eye) in [
            (SEED, [8.0, 40.0, 8.0]),
            (0x0BAD_5EED, [-3000.0, 300.0, 5200.0]),
            (1_881_928_537_856_268_101, [640.0, 900.0, -410.0]),
        ] {
            out.push((
                seed,
                FarView {
                    eye,
                    split_ratio: split_ratio_for(16.0, 1080.0, std::f64::consts::FRAC_PI_3),
                    max_error: 2.0 * pixel,
                    min_quad: 4.0 * pixel,
                    radius: 20_000.0,
                    hole: Some(Hole {
                        min: [eye[0] - 1024.0, eye[1] - 1024.0, eye[2] - 1024.0],
                        max: [eye[0] + 1024.0, eye[1] + 1024.0, eye[2] + 1024.0],
                    }),
                },
            ));
        }
        out
    }

    /// **Watertight between patches, whatever their levels** (issue #422
    /// decision 4: the skirts are walls). Over everything three seeded views
    /// select: along every edge shared by two patches, the higher one's wall
    /// reaches down to the lower one's top -- exactly, between two of one
    /// level, and through its skirt between two of different levels. With
    /// no skirt at all the same views leave gaps, so the test can tell.
    #[test]
    fn no_gap_between_patches_of_any_level() {
        let (mut checked, mut between) = (0, 0);
        let mut unskirted = i32::MIN;
        for (seed, view) in watertight_views() {
            let patches = build(&WorldGen::new(seed), &view);
            let (n, m, worst) = worst_gap(&patches, PatchHeights::skirt_blocks);
            assert!(
                worst <= 0,
                "seed {seed:#x}: an edge wall stops {worst} blocks above its neighbour's top"
            );
            checked += n;
            between += m;
            unskirted = unskirted.max(worst_gap(&patches, |_| 0).2);
            // Between two of one level the wall is exact: no skirt needed.
            let same: Vec<PatchHeights> = patches
                .iter()
                .filter(|p| p.key.level == patches[0].key.level)
                .cloned()
                .collect();
            let (_, m, worst) = worst_gap(&same, |_| 0);
            assert_eq!(m, 0);
            assert!(
                worst <= 0,
                "seed {seed:#x}: {worst} between two of one level"
            );
        }
        println!("{checked} stretches, {between} between levels; unskirted worst {unskirted}");
        assert!(between > 2_000, "only {between} stretches between levels");
        assert!(
            unskirted > 0,
            "no edge needed its skirt, so this proves nothing about it"
        );
    }

    /// The same edges have no T-junction left open in the geometry itself:
    /// every wall stands on whole quads of its own patch, and a finer
    /// patch's quads divide its coarser neighbour's exactly, so the corners
    /// of one lie on the lines of the other -- what is left is rounding in
    /// the projection, which `face.wgsl`'s `CRACK_SEAL` covers, as it does
    /// for the voxels' greedy mesh.
    #[test]
    fn a_finer_patchs_quads_divide_its_neighbours() {
        let (seed, view) = watertight_views().remove(1);
        let patches = build(&WorldGen::new(seed), &view);
        let mut levels = std::collections::BTreeSet::new();
        for p in &patches {
            levels.insert(p.key.level);
            let [ox, oz] = p.key.origin();
            let q = p.key.quad();
            // Its edges are on its own grid, and on every finer one.
            for finer in 0..=p.key.level {
                assert_eq!(ox.rem_euclid(1 << finer), 0);
                assert_eq!(oz.rem_euclid(1 << finer), 0);
                assert_eq!(q.rem_euclid(1 << finer), 0);
            }
            for coarser in &patches {
                if coarser.key.level <= p.key.level {
                    continue;
                }
                // A finer patch is inside one quad line pair of a coarser
                // one or outside it, never across.
                let cq = coarser.key.quad();
                let [cx, cz] = coarser.key.origin();
                let size = coarser.key.size();
                let overlaps = ox < cx + size && cx < ox + p.key.size();
                let overlaps_z = oz < cz + size && cz < oz + p.key.size();
                assert!(
                    !(overlaps && overlaps_z),
                    "{:?} over {:?}",
                    p.key,
                    coarser.key
                );
                assert_eq!((ox - cx).rem_euclid(cq.min(p.key.size())), 0);
                assert_eq!((oz - cz).rem_euclid(cq.min(p.key.size())), 0);
            }
        }
        assert!(levels.len() >= 5, "only levels {levels:?}");
    }
}

/// **The far terrain draws water** (issue #342, as amended for the block
/// steps of #422): a wet quad is water and nothing else, by the mesher that
/// makes the ground.
#[cfg(test)]
mod water_tests {
    use super::*;

    const SEED: u64 = 0x005E_ED00_00C0_FFEE;

    /// A coast of the seed's sea, found by rule (`worldgen::places::coast`):
    /// the nearest to the origin with open water 96 blocks off one side and
    /// dry land 96 off the other. Where the sea is depends on the seed's
    /// maps, so no coordinate is written down.
    fn lake(gen: &WorldGen) -> (i64, i64) {
        let (x, z) = crate::worldgen::places::coast(gen, 96);
        (x as i64, z as i64)
    }

    static PLAIN: [QuadGround; PATCH_QUADS * PATCH_QUADS] =
        [QuadGround::PLAIN; PATCH_QUADS * PATCH_QUADS];

    /// A patch's tops or water tops, apron and all, from a function of the
    /// quad.
    fn grid(f: impl Fn(i32, i32) -> i32) -> Vec<i32> {
        let mut out = Vec::with_capacity(TOPS_SIDE * TOPS_SIDE);
        for j in -1..=PATCH_QUADS as i32 {
            for i in -1..=PATCH_QUADS as i32 {
                out.push(f(i, j));
            }
        }
        out
    }

    /// The top over every quad of a patch's faces, row by row: exactly one
    /// each, or the test fails.
    fn tops_by_quad(faces: &[Face]) -> Vec<Face> {
        let mut seen: Vec<Option<Face>> = vec![None; PATCH_QUADS * PATCH_QUADS];
        for f in faces.iter().filter(|f| f.dir == FaceDir::Top) {
            for j in f.j0..f.j1 {
                for i in f.i0..f.i1 {
                    let at = &mut seen[j as usize * PATCH_QUADS + i as usize];
                    assert!(at.is_none(), "quad ({i}, {j}) is under two tops");
                    *at = Some(*f);
                }
            }
        }
        seen.into_iter()
            .enumerate()
            .map(|(k, f)| f.unwrap_or_else(|| panic!("quad {k} is under no top")))
            .collect()
    }

    /// The patches of `level` over the lake and round it.
    fn lake_patches(gen: &WorldGen, level: u32) -> Vec<PatchHeights> {
        let lake = lake(gen);
        let key = PatchKey::containing(level, lake.0, lake.1);
        let mut out = Vec::new();
        for dz in -1..=1 {
            for dx in -1..=1 {
                out.push(generate(gen, PatchKey::new(level, key.x + dx, key.z + dz)));
            }
        }
        out
    }

    /// The rule, in numbers: a quad is water where its top *block* is under
    /// its water top, and stands at the water top then; and the surface is
    /// drawn where the voxels draw theirs, 14/16 over the water top.
    #[test]
    fn a_quad_is_wet_where_its_top_block_is_under_its_water() {
        // The top face at 20 is the top block at 19: one block of water.
        assert_eq!(standing(20, 20), (20, true));
        assert_eq!(standing(14, 20), (20, true));
        // The top block at the water top itself: no water over it.
        assert_eq!(standing(21, 20), (21, false));
        assert_eq!(standing(40, 20), (40, false));
        // Dry columns only, however low the quad.
        assert_eq!(standing(-300, DRY), (-300, false));
        assert_eq!(standing(i32::MIN + 1, DRY), (i32::MIN + 1, false));
        assert_eq!(
            WATER_SURFACE_16THS + cubara_voxel::WATER_SURFACE_DROP_16THS,
            16
        );
        assert_eq!(WATER_SURFACE_16THS, 14);
    }

    /// **A wet quad carries the column record's level** (decision 4): over
    /// the lake, at the far terrain's finest level and the two above it,
    /// every quad's water top is the highest `Column::water_top` among the
    /// columns its top is judged on -- worked out here column by column --
    /// the quad is water exactly where its top block is under that, and the
    /// one face over it then stands at that level, flagged water. Both
    /// kinds turn up at every level.
    #[test]
    fn a_wet_quad_carries_the_column_records_level() {
        let gen = WorldGen::new(SEED);
        for level in FINEST_LEVEL..FINEST_LEVEL + 3 {
            let (mut wet, mut dry, mut shore, mut looked) = (0, 0, 0, 0);
            for patch in lake_patches(&gen, level) {
                let (key, q) = (patch.key, patch.key.quad());
                let [ox, oz] = key.origin();
                let tops = tops_by_quad(&patch.faces);
                for j in 0..PATCH_QUADS as i32 {
                    for i in 0..PATCH_QUADS as i32 {
                        let (x0, z0) = ((ox + i as i64 * q) as i32, (oz + j as i64 * q) as i32);
                        // A wide quad is drawn from the plain ground, the columns are
                        // the carved ground: they differ where a river is in reach, until
                        // #355 draws rivers on wide quads, and where a sinkhole is.
                        let max = [x0, z0].map(|v| v + q as i32 - 1);
                        if !WorldGen::far_quad_is_carved(q as i32)
                            && (gen.has_a_river_in_reach([x0, z0], max)
                                || !gen.sinkholes([x0, z0], max).is_empty())
                        {
                            continue;
                        }
                        looked += 1;
                        let columns: Vec<_> =
                            WorldGen::sample_columns(x0, z0, q as i32, top_samples(key))
                                .map(|(x, z)| gen.column(x, z))
                                .collect();
                        // The sea, whatever the samples; inland water (over the sea) in a
                        // sampled quad only where half of its samples hold it
                        // (`cell_top_and_water_sampled`, the review's point 3).
                        let sampled = top_samples(key) < q as i32;
                        let inland = columns
                            .iter()
                            .filter(|c| c.water_top.is_some_and(|w| w > crate::worldgen::SEA_LEVEL))
                            .count();
                        // A river's water is its cell's as a whole (`river_cell`): a
                        // river narrower than the quad is not drawn at the quad's width,
                        // so its columns' water is not the quad's. (On the land of world
                        // version 9 a river passes the lake's patches; before, none did.)
                        let rivers = gen.river_cell(x0, z0, q as i32);
                        let record = columns
                            .iter()
                            .filter(|c| sampled || c.flow == 0)
                            .filter_map(|c| c.water_top)
                            .filter(|&w| {
                                !sampled
                                    || w <= crate::worldgen::SEA_LEVEL
                                    || inland * 2 >= columns.len()
                            })
                            .max();
                        let record = if sampled { record } else { record.max(rivers) };
                        let top = quad_top(&gen, key, i, j);
                        let want = record.filter(|&w| top - 1 < w);
                        let at = format!("level {level} quad ({i}, {j}) of {key:?}");
                        assert_eq!(quad_water(&gen, key, i, j), (top, record.unwrap_or(DRY)));
                        assert_eq!(patch.water_at(i, j), want, "{at}");
                        let face = tops[j as usize * PATCH_QUADS + i as usize];
                        assert_eq!(face.water, want.is_some(), "{at}: {face:?}");
                        assert_eq!(face.top, want.unwrap_or(top), "{at}: {face:?}");
                        match want {
                            Some(_) => wet += 1,
                            None => dry += 1,
                        }
                        // A quad with water in its record that stands out
                        // of it: a shore, drawn as ground.
                        shore += (record.is_some() && want.is_none()) as u32;
                    }
                }
            }
            println!("level {level}: {wet} quads of water, {dry} of ground, {shore} of them shore");
            assert!(looked > 500, "level {level}: only {looked} quads looked at");
            assert!(
                wet >= 8 && dry > 100 && shore > 0,
                "level {level}: {wet} wet, {dry} dry, {shore} shore"
            );
        }
    }

    /// At quads no wider than [`EXACT_TOP_QUAD`] a quad holds the water the
    /// voxel cell over the same columns holds (`CellGround::water_top`) and
    /// is water where that cell is (`WorldGen::cell_holds_water`, in the row
    /// over its top): one rule, at the level the two meet in a stand-in.
    #[test]
    fn the_finest_quad_is_water_where_the_voxel_cell_is() {
        let gen = WorldGen::new(SEED);
        let (mut wet, mut dry) = (0, 0);
        for patch in lake_patches(&gen, FINEST_LEVEL) {
            let q = patch.key.quad();
            assert_eq!(q, EXACT_TOP_QUAD);
            let [ox, oz] = patch.key.origin();
            for j in 0..PATCH_QUADS as i32 {
                for i in 0..PATCH_QUADS as i32 {
                    let cell = gen.cell_ground(
                        (ox + i as i64 * q) as i32,
                        (oz + j as i64 * q) as i32,
                        q as i32,
                    );
                    let voxels = WorldGen::cell_holds_water(&cell, cell.top + 1, 4);
                    assert_eq!(
                        patch.water_at(i, j),
                        voxels.then(|| cell.water_top.expect("water in a cell that holds some")),
                        "quad ({i}, {j}) of {:?}: the cell's top {}, its water {:?}",
                        patch.key,
                        cell.top,
                        cell.water_top
                    );
                    if voxels {
                        wet += 1
                    } else {
                        dry += 1
                    }
                }
            }
        }
        assert!(wet > 100 && dry > 100, "{wet} wet, {dry} dry");
    }

    /// **A dry quad beside water keeps its step, and its wall hangs down to
    /// where the water stands**: 14/16 under the surface the water is drawn
    /// at, as a bank block's side is in the voxels -- not to the bed, and
    /// not short of the surface. A pond of 4 by 3 quads at 20 over a bed at
    /// 14, in ground at 26.
    #[test]
    fn a_dry_quad_beside_water_keeps_its_step_down_to_the_surface() {
        let key = PatchKey::new(4, 0, 0);
        let pond = |i: i32, j: i32| (10..14).contains(&i) && (5..8).contains(&j);
        let tops = grid(|i, j| if pond(i, j) { 15 } else { 26 });
        let water = grid(|i, j| if pond(i, j) { 20 } else { DRY });
        let faces = mesh(key, &tops, &water, &PLAIN);
        let inner: Vec<_> = faces
            .iter()
            .filter(|f| f.dir != FaceDir::Top && !f.border)
            .collect();
        // The banks: one quad of wall for every quad edge of the pond's
        // outline, 2 * (4 + 3) of them, each the ground's, from 26 down to
        // 20.
        assert_eq!(inner.len(), 14, "{inner:?}");
        for f in &inner {
            assert!(!f.water, "a bank is ground: {f:?}");
            assert_eq!((f.top, f.rise, f.bottom(0)), (26, 6, 20), "{f:?}");
            assert_eq!(f.mix, QuadGround::PLAIN.sides[0]);
        }
        // And they face the water: the pond's west bank looks east.
        let west: Vec<_> = inner
            .iter()
            .filter(|f| (f.i0, f.i1) == (10, 10))
            .map(|f| (f.dir, f.j0, f.j1))
            .collect();
        assert_eq!(
            west,
            (5..8)
                .map(|j| (FaceDir::PosX, j, j + 1))
                .collect::<Vec<_>>()
        );
        // The ground with no water in it has the same walls with the bed in
        // the pond's place, only taller: the step is kept, not the depth.
        let dry = mesh(key, &tops, &grid(|_, _| DRY), &PLAIN);
        let dry_inner: Vec<_> = dry
            .iter()
            .filter(|f| f.dir != FaceDir::Top && !f.border)
            .collect();
        assert_eq!(dry_inner.len(), 14);
        assert!(dry_inner.iter().all(|f| (f.top, f.rise) == (26, 11)));
    }

    /// **No ground is drawn under water**: over a wet quad there is one top,
    /// the water's, at the water top -- whatever the bed under it does --
    /// and between two quads of one water there is no wall. A lake of one
    /// level over a rough bed has the faces of a level plain; the same bed
    /// dry has a wall at nearly every quad edge.
    #[test]
    fn no_ground_is_drawn_under_water() {
        let rough = |i: i32, j: i32| 8 + (i * 7 + j * 13).rem_euclid(11);
        for key in [
            PatchKey::new(1, 0, 0),
            PatchKey::new(4, 0, 0),
            PatchKey::new(6, -2, 3),
        ] {
            let tops = grid(rough);
            let lake = mesh(key, &tops, &grid(|_, _| 20), &PLAIN);
            for f in &lake {
                assert!(f.water, "{key:?}: a face of ground in a lake: {f:?}");
                assert_eq!(f.top, 20, "{f:?}");
                assert_eq!((f.mix, f.open, f.trees), ([0, 0], 255, 0), "{f:?}");
                assert!(
                    f.dir == FaceDir::Top || f.border,
                    "a wall inside one water: {f:?}"
                );
            }
            assert!(tops_by_quad(&lake).iter().all(|f| f.water));
            // The level plain's faces, face for face but for what they show.
            let plain = mesh(key, &grid(|_, _| 20), &grid(|_, _| DRY), &PLAIN);
            let shape = |f: &Face| (f.dir, f.i0, f.j0, f.i1, f.j1, f.top, f.rise, f.border);
            assert_eq!(
                lake.iter().map(shape).collect::<Vec<_>>(),
                plain.iter().map(shape).collect::<Vec<_>>()
            );
            let bed = mesh(key, &tops, &grid(|_, _| DRY), &PLAIN);
            assert!(
                bed.len() > 2 * lake.len(),
                "{key:?}: the bed {} faces, the lake over it {}",
                bed.len(),
                lake.len()
            );
        }
    }

    /// **The trees that stand in a water still tint it**: a wet quad's top is
    /// water's in everything but its `trees`, which are the quad's -- the
    /// voxels draw a tree on a pond's bed standing in the pond, and the far
    /// terrain's tint is what is left of it at a distance. Its walls carry
    /// none, as no wall does, and nothing else of the ground shows.
    #[test]
    fn a_wet_quad_keeps_the_trees_that_stand_in_it() {
        let key = PatchKey::new(4, 0, 0);
        let wooded = QuadGround {
            top: [200, 100],
            top_open: 90,
            sides: [[150, 40]; 4],
            side_open: [120; 4],
            trees: 77,
            surface: 0,
        };
        // Wooded ground west of quad line 16, bare ground east of it; a lake
        // at 20 over both, with one island at (20, 20).
        let ground: Vec<QuadGround> = (0..PATCH_QUADS * PATCH_QUADS)
            .map(|at| {
                if at % PATCH_QUADS < 16 {
                    wooded
                } else {
                    QuadGround::PLAIN
                }
            })
            .collect();
        let tops = grid(|i, j| if (i, j) == (20, 20) { 30 } else { 12 });
        let faces = mesh(key, &tops, &grid(|_, _| 20), &ground);
        let by_quad = tops_by_quad(&faces);
        let mut tinted = 0;
        for j in 0..PATCH_QUADS {
            for i in 0..PATCH_QUADS {
                let top = by_quad[j * PATCH_QUADS + i];
                if (i, j) == (20, 20) {
                    assert!(!top.water, "the island is water");
                    continue;
                }
                assert!(top.water && top.top == 20, "({i}, {j}): {top:?}");
                assert_eq!(
                    (top.mix, top.open),
                    ([0, 0], 255),
                    "({i}, {j}) shows its bed"
                );
                assert_eq!(top.trees, if i < 16 { 77 } else { 0 }, "({i}, {j})");
                tinted += (top.trees > 0) as u32;
            }
        }
        assert_eq!(tinted, 16 * 32);
        for wall in faces.iter().filter(|f| f.dir != FaceDir::Top && f.water) {
            assert_eq!(
                (wall.mix, wall.open, wall.trees),
                ([0, 0], 255, 0),
                "{wall:?}"
            );
        }
    }

    /// Water of two levels side by side (a lake over the sea, #354), and
    /// water beside ground no higher than it stands (a pit on the shore):
    /// the higher water has a wall of water down to where the lower thing
    /// stands, so its raised surface never hangs open over the step.
    #[test]
    fn water_over_something_lower_has_a_wall_of_its_own() {
        let key = PatchKey::new(4, 0, 0);
        let walls_at = |faces: &[Face], line: u8| -> Vec<Face> {
            faces
                .iter()
                .filter(|f| f.dir != FaceDir::Top && !f.border && (f.i0, f.i1) == (line, line))
                .copied()
                .collect()
        };
        // A lake at 30 west of quad line 16, the sea at 20 east of it.
        let two = mesh(
            key,
            &grid(|_, _| 10),
            &grid(|i, _| if i < 16 { 30 } else { 20 }),
            &PLAIN,
        );
        let step = walls_at(&two, 16);
        assert_eq!(step.len(), PATCH_QUADS, "{step:?}");
        for f in &step {
            assert!(f.water, "{f:?}");
            assert_eq!(
                (f.dir, f.top, f.rise, f.bottom(0)),
                (FaceDir::PosX, 30, 10, 20)
            );
        }
        // Water at 20 west of the line; east of it dry ground whose top
        // face is at 20 too (a pit's floor: no column of it holds water).
        // The water's surface is drawn 14/16 over 20, so the water has a
        // wall there, no step tall: all of it is that 14/16.
        let level = mesh(
            key,
            &grid(|i, _| if i < 16 { 12 } else { 20 }),
            &grid(|i, _| if i < 16 { 20 } else { DRY }),
            &PLAIN,
        );
        let step = walls_at(&level, 16);
        assert_eq!(step.len(), PATCH_QUADS, "{step:?}");
        for f in &step {
            assert!(f.water, "{f:?}");
            assert_eq!((f.dir, f.top, f.rise), (FaceDir::PosX, 20, 0));
        }
        // And lower still: the wall is the water's, down to the floor.
        let over = mesh(
            key,
            &grid(|i, _| if i < 16 { 12 } else { 17 }),
            &grid(|i, _| if i < 16 { 20 } else { DRY }),
            &PLAIN,
        );
        for f in walls_at(&over, 16) {
            assert!(f.water, "{f:?}");
            assert_eq!(
                (f.dir, f.top, f.rise, f.bottom(0)),
                (FaceDir::PosX, 20, 3, 17)
            );
        }
        // On the patch's own edge a quad of water has its wall and skirt
        // like any quad, water's: what closes the seam between two levels.
        let edge: Vec<_> = two.iter().filter(|f| f.border).collect();
        assert_eq!(edge.len(), 4 * PATCH_QUADS);
        assert!(edge.iter().all(|f| f.water));
        assert!(edge.iter().all(|f| f.bottom(64) <= f.top - 64));
    }

    /// **Neighbouring patches agree on water along their shared edge**: each
    /// knows its neighbour's nearest quads as the neighbour knows them --
    /// top and water top -- so the walls the two draw back to back on the
    /// edge are of one step, and water that crosses the edge is one sheet.
    /// Over the lake, at three levels; the edges looked at cross water.
    #[test]
    fn neighbouring_patches_agree_on_water_along_their_shared_edge() {
        let gen = WorldGen::new(SEED);
        const N: i32 = PATCH_QUADS as i32;
        for level in FINEST_LEVEL..FINEST_LEVEL + 3 {
            let patches = lake_patches(&gen, level);
            let find = |x: i32, z: i32| patches.iter().find(|p| (p.key.x, p.key.z) == (x, z));
            let (mut pairs, mut wet, mut sheets) = (0, 0, 0);
            for a in &patches {
                for (b, along_x) in [
                    (find(a.key.x + 1, a.key.z), true),
                    (find(a.key.x, a.key.z + 1), false),
                ] {
                    let Some(b) = b else { continue };
                    pairs += 1;
                    for k in 0..N {
                        // `a`'s last quad and `b`'s first, each as itself
                        // and as the other's apron.
                        let (own_a, apron_b, own_b, apron_a) = if along_x {
                            ((N - 1, k), (-1, k), (0, k), (N, k))
                        } else {
                            ((k, N - 1), (k, -1), (k, 0), (k, N))
                        };
                        let at = format!("level {level}, {:?} | {:?}, quad {k}", a.key, b.key);
                        assert_eq!(
                            a.water_at(own_a.0, own_a.1),
                            b.water_at(apron_b.0, apron_b.1),
                            "{at}"
                        );
                        assert_eq!(
                            b.water_at(own_b.0, own_b.1),
                            a.water_at(apron_a.0, apron_a.1),
                            "{at}"
                        );
                        assert_eq!(a.top(own_a.0, own_a.1), b.top(apron_b.0, apron_b.1), "{at}");
                        let (wa, wb) = (a.water_at(own_a.0, own_a.1), b.water_at(own_b.0, own_b.1));
                        wet += (wa.is_some() || wb.is_some()) as u32;
                        if wa.is_some() && wa == wb {
                            // One sheet across the edge: both draw a wall of
                            // water there, each no step and a skirt deep.
                            sheets += 1;
                            for (p, own) in [(a, own_a), (b, own_b)] {
                                let wall = p
                                    .faces
                                    .iter()
                                    .find(|f| {
                                        f.border
                                            && if along_x {
                                                f.i0 == f.i1
                                                    && f.i0 as i32 == if own.0 == 0 { 0 } else { N }
                                                    && (f.j0 as i32..f.j1 as i32).contains(&k)
                                            } else {
                                                f.j0 == f.j1
                                                    && f.j0 as i32 == if own.1 == 0 { 0 } else { N }
                                                    && (f.i0 as i32..f.i1 as i32).contains(&k)
                                            }
                                    })
                                    .unwrap_or_else(|| panic!("{at}: no wall on the edge"));
                                assert!(wall.water && wall.rise == 0, "{at}: {wall:?}");
                                assert_eq!(Some(wall.top), wa, "{at}: {wall:?}");
                            }
                        }
                    }
                }
            }
            println!(
                "level {level}: {pairs} edges, {wet} quad pairs with water, {sheets} of one sheet"
            );
            assert_eq!(pairs, 12);
            assert!(wet > 0, "level {level}: no edge crosses the water");
            if level == FINEST_LEVEL {
                assert!(sheets > 0, "no water crosses an edge");
            }
        }
    }

    /// **Water a quad stands clear of changes nothing** (issue #342's cost:
    /// nothing where there is no water): generated hills meshed with a
    /// water top under every one of their top blocks have the faces they
    /// have with no water at all, face for face, and none of them is
    /// water's. The faces themselves are pinned as they were by the tests
    /// of the ground (`block_tests`), which ask the mesher with every quad
    /// dry.
    #[test]
    fn water_under_every_top_changes_nothing() {
        let gen = WorldGen::new(SEED);
        let patch = generate(&gen, PatchKey::containing(FINEST_LEVEL + 1, -848, 4832));
        let dry = mesh(patch.key, &patch.tops, &grid(|_, _| DRY), &patch.ground);
        // The lowest top block of the patch and the ring round it is at
        // `lowest - 1`: water up to there is over no quad.
        let lowest = *patch.tops.iter().min().expect("a patch has tops");
        let under = mesh(
            patch.key,
            &patch.tops,
            &grid(|_, _| lowest - 1),
            &patch.ground,
        );
        assert_eq!(under, dry);
        assert!(dry.iter().all(|f| !f.water));
        // Up to the top face of the patch's own lowest quad, that quad is
        // water.
        const N: i32 = PATCH_QUADS as i32;
        let own = (0..N * N)
            .map(|k| patch.top(k % N, k / N))
            .min()
            .expect("a patch has quads");
        let over = mesh(patch.key, &patch.tops, &grid(|_, _| own), &patch.ground);
        assert!(over.iter().any(|f| f.water));
    }
}

/// **The join** (issue #342 decision 3, on the CPU): where the voxels end,
/// the far terrain draws water where they do.
#[cfg(test)]
mod join_tests {
    use super::*;
    use crate::worldgen::{OreSet, TerrainBlocks};
    use cubara_voxel::{BlockId, Chunk};

    /// Along a side of the voxels' box that crosses the largest lake near
    /// the origin, column by column for 1,000 columns: **the voxels'
    /// coarsest level has water at the top of the column exactly where the
    /// far terrain's selected patch draws water over it** -- the level-3
    /// node as it is generated and drawn, against the face of the far
    /// patch the game's own selection puts there -- but for one far quad of
    /// shoreline: where the two differ, the voxels' own shore is within a
    /// quad's width along the side.
    ///
    /// The far terrain is coarser than the voxels there (quads of 16 or 32
    /// against cells of 8), and both decide by the mean of their columns'
    /// tops against the highest water among them, so their shores differ by
    /// part of a quad and by no more.
    #[test]
    fn the_far_water_meets_the_voxels_water_along_the_join() {
        let gen = WorldGen::new(0x005E_ED00_00C0_FFEE);
        // The side of the voxels' box that crosses a coast, found by rule
        // (`worldgen::places::coast_line`).
        let (side, z0) = crate::worldgen::places::coast_line(&gen, 1000);
        the_far_water_meets_the_voxels_water(&gen, side, z0);
    }

    /// **The same join at a lake** (#353): the side of the voxels' box runs along the
    /// shore of the largest lake of map level 0 near the origin, on the game's land
    /// with the lakes on, 500 columns each side of where it crosses the shore. The far
    /// terrain draws a lake's water as it draws the sea's: the same assertions.
    #[test]
    fn the_far_water_meets_the_voxels_water_along_the_join_at_a_lake() {
        use crate::worldgen::map::cache::RegionKey;
        let seed = 1000u64;
        let gen = WorldGen::with_maps(
            seed ^ crate::worldgen::CONTINENT_SEED_MIX,
            crate::worldgen::map::maps::Maps::with_lakes(seed),
        );
        let mut lakes = Vec::new();
        for rz in -1..=1 {
            for rx in -1..=1 {
                for l in gen.maps().made(RegionKey::new(0, rx, rz)).lakes.iter() {
                    if l.level == 0 && !l.dry {
                        lakes.push(*l);
                    }
                }
            }
        }
        lakes.sort_by(|a, b| b.r.total_cmp(&a.r));
        let l = lakes[0];
        // A side through the lake, on a line of the box's snap (the multiples of
        // 2,048: the box's low side moves with the eye by whole nodes), the one deepest
        // inside the lake; walk along it from the lake's middle row to the shore.
        let side = (-3..=3)
            .map(|k| ((l.x as i32).div_euclid(2048) + k) * 2048)
            .min_by(|&a, &b| {
                l.sdf(f64::from(a), l.z)
                    .total_cmp(&l.sdf(f64::from(b), l.z))
            })
            .unwrap();
        assert!(
            l.sdf(f64::from(side), l.z) < -200.0,
            "a side inside the lake"
        );
        let mut z = l.z as i32;
        while l.sdf(f64::from(side), f64::from(z)) < 0.0 {
            z += 8;
        }
        the_far_water_meets_the_voxels_water(&gen, side, z - 500);
    }

    fn the_far_water_meets_the_voxels_water(gen: &WorldGen, side: i32, z0: i32) {
        let blocks = TerrainBlocks {
            oak: None,
            ores: OreSet::EMPTY,
            grass: BlockId(1),
            soil: BlockId(2),
            stone: BlockId(3),
            rock: TerrainBlocks::plain_rock(BlockId(3)),
            ore: TerrainBlocks::plain_rock(BlockId(3)),
            loose: TerrainBlocks::no_loose(BlockId(3)),
            plant: cubara_voxel::BlockId::AIR,
            other_plants: [cubara_voxel::BlockId::AIR; 5],
            torches: TerrainBlocks::NO_TORCHES,
            water: BlockId(u16::MAX),
            moving_water: TerrainBlocks::STILL_WATER,
        };
        // The box is 63 chunks to the low side of the eye's chunk
        // (`node::covered_box_3d` of the game's schedule), so the eye stands
        // there; its height is above the ground, or the sea, under it.
        let ez = z0 + 500;
        let hole_for = |ex: i32| {
            let eye = [
                ex as f64 + 0.5,
                (gen.surface_height(ex, ez).max(crate::worldgen::SEA_LEVEL) + 8) as f64,
                ez as f64 + 0.5,
            ];
            let (min, max) = crate::node::covered_box_3d(
                cubara_voxel::ChunkCoord::from_world_pos(eye.map(|v| v as f32)),
                crate::node::DEFAULT_RING_SCHEDULE,
            );
            (
                eye,
                Hole {
                    min: min.map(|c| (c * 16) as f64),
                    max: max.map(|c| (c * 16) as f64),
                },
            )
        };
        // The box reaches some chunks to the low side of the eye's: found
        // from where it stands, the eye moved till the side is on the line.
        let mut ex = side + 1000;
        for _ in 0..4 {
            let (_, h) = hole_for(ex);
            ex += side - h.min[0] as i32;
        }
        let (eye, hole) = hole_for(ex);
        assert_eq!(hole.min[0], side as f64);
        let view = FarView {
            hole: Some(hole),
            ..tests::game_view(eye, 16_384.0)
        };
        // The far terrain's side of the line: the column just outside.
        let x = hole.min[0] as i64 - 1;
        let (z0, columns) = (z0 as i64, 1000i64);
        let beside = |key: PatchKey| {
            let ([ox, oz], size) = (key.origin(), key.size());
            ox <= x && x < ox + size && oz < z0 + columns && z0 < oz + size
        };
        let mut have = std::collections::HashMap::new();
        let keys = build_where(gen, &view, None, &mut have, beside);
        assert!(!keys.is_empty());

        // The voxels' coarsest level: cells of 8, rows of 4, nodes of 128.
        let (step, v) = (8i32, 4i32);
        let size = Chunk::SIZE as i32 * step;
        let mut nodes = std::collections::HashMap::new();
        let mut voxel_wet = |x: i64, z: i64| {
            let (ox, oz) = (
                (x as i32).div_euclid(size) * size,
                (z as i32).div_euclid(size) * size,
            );
            let (lx, lz) = (
                ((x as i32 - ox) / step) as usize,
                ((z as i32 - oz) / step) as usize,
            );
            let top = gen.cell_top(ox + lx as i32 * step, oz + lz as i32 * step, step);
            let oy = (top + 1).div_euclid(size) * size;
            let node = nodes
                .entry((ox, oy, oz))
                .or_insert_with(|| gen.generate_aniso([ox, oy, oz], step, v, blocks));
            assert_eq!(node.mesh_scale()[1], 1, "drawn on block rows");
            // The block over the cell's top block: water, or air.
            node.drawn(lx, (top + 1 - oy) as usize, lz) == blocks.water
        };

        let (mut voxel, mut far, mut quad) = (Vec::new(), Vec::new(), Vec::new());
        for z in z0..z0 + columns {
            let key = *keys
                .iter()
                .find(|k| {
                    let ([ox, oz], size) = (k.origin(), k.size());
                    ox <= x && x < ox + size && oz <= z && z < oz + size
                })
                .unwrap_or_else(|| panic!("no far patch over ({x}, {z})"));
            let patch = &have[&key];
            let [ox, oz] = key.origin();
            let (i, j) = ((x - ox) / key.quad(), (z - oz) / key.quad());
            // What is drawn over the column: the one top over its quad.
            let over: Vec<_> = patch
                .faces
                .iter()
                .filter(|f| {
                    f.dir == FaceDir::Top
                        && (f.i0 as i64..f.i1 as i64).contains(&i)
                        && (f.j0 as i64..f.j1 as i64).contains(&j)
                })
                .collect();
            assert_eq!(over.len(), 1, "({x}, {z}): {over:?}");
            if over[0].water {
                let record = gen.column(x as i32, z as i32).water_top;
                // A far quad of water over a dry column is shore. Over a wet
                // one it stands at the highest water among its columns
                // (decision 4), which at a river's mouth is a block over the
                // sea beside it: never under this column's own, and always the
                // level of a column of its own.
                if let Some(own) = record {
                    let (top, q) = (over[0].top, key.quad());
                    let [x0, z0] = [ox + i * q, oz + j * q];
                    let held = (0..q * q).any(|k| {
                        let column = gen.column((x0 + k % q) as i32, (z0 + k / q) as i32);
                        column.water_top == Some(top)
                    });
                    assert!(own <= top && held, "({x}, {z}) under {own}: {:?}", over[0]);
                }
            }
            far.push(over[0].water);
            voxel.push(voxel_wet(x, z));
            quad.push(key.quad());
        }
        let (mut both, mut neither, mut shore) = (0, 0, 0);
        for k in 0..columns as usize {
            match (voxel[k], far[k]) {
                (true, true) => both += 1,
                (false, false) => neither += 1,
                (_, far_wet) => {
                    shore += 1;
                    // One quad of shoreline: within a quad's width of the
                    // column, either way along either axis, the voxels are
                    // what the far terrain draws here -- their own shore
                    // runs through the quad or the one beside it.
                    let (reach, z) = (quad[k], z0 + k as i64);
                    let near = (-reach..=reach)
                        .step_by(4)
                        .flat_map(|dz| (-reach..=reach).step_by(4).map(move |dx| (dx, dz)))
                        .any(|(dx, dz)| voxel_wet(x + dx, z + dz) == far_wet);
                    assert!(
                        near,
                        "column ({x}, {z}): the far terrain draws {}, the voxels {} for a quad \
                         ({reach} blocks) round it",
                        if far_wet { "water" } else { "ground" },
                        if far_wet { "ground" } else { "water" },
                    );
                }
            }
        }
        println!(
            "the join at x = {x}, {columns} columns: water on both sides at {both}, ground on \
             both at {neither}, shore (within a quad) at {shore}; far quads of {:?}",
            quad.iter().collect::<std::collections::BTreeSet<_>>()
        );
        assert!(
            both >= 30,
            "the side crosses {both} columns of water: too few to tell"
        );
        assert!(neither >= 300);
    }
}
