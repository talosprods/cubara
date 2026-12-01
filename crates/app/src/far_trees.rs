//! The trees on the far terrain between the world and the renderer (issue
//! #433 item 1): which patches carry their trees one by one, and the
//! renderer's form of them. `cubara_world::far_trees` places them and
//! `cubara_render::far_trees` draws them; this crate is the one that knows
//! both (`ARCHITECTURE.md` Rule 3).

use cubara_render::far_trees::{px_per_block, reach, Fade, FarTreePlacement};
use cubara_render::Viewport;
use cubara_world::far::{FarView, PatchHeights, PatchKey, WithTrees, FINEST_LEVEL};
use cubara_world::TerrainBlocks;

/// The renderer's form of a patch's trees: the same trees, field for field.
pub fn to_far_trees(p: &PatchHeights) -> Vec<FarTreePlacement> {
    p.trees
        .iter()
        .map(|t| FarTreePlacement {
            base: [t.x, t.base, t.z],
            height: t.height,
        })
        .collect()
}

/// The tallest tree the world grows, in blocks from its foot to the top of
/// its canopy -- the stand-in's height (`cubara_render::far_trees::StandIn::
/// tall`, from the same `tree_bounds`) -- or `None` without trees.
fn tallest(blocks: TerrainBlocks) -> Option<f32> {
    let oak = blocks.oak?;
    let (_, max) = cubara_voxel::tree_bounds(oak.height.1, oak.canopy_radius);
    Some(max[1] as f32 + 1.0)
}

/// **The coarsest patch level that can hold a tree drawn one by one**, for
/// `view` selected on `screen`: a patch is kept whole only while the eye is
/// at least `split_ratio` times its width away (`far::select`), and a tree
/// is drawn out to its [`reach`]; a level whose patches are never that near
/// draws none of its trees, and carries none.
///
/// The same for every screen, of any size and shape: the far terrain's
/// selection and the trees' fade both count pixels anywhere in the frame
/// (issue #394: `far_streaming::far_view_scaled`, `px_per_block`), so a
/// screen splits patches as much further out as it draws trees
/// (`the_tree_level_is_every_screens`). That is what lets the far terrain
/// keep a patch it made for one screen when the window takes another: a
/// level that carried no trees on one screen and must on the next would
/// show bare ground where the trees are.
pub fn tree_level(view: &FarView, screen: Viewport, tallest: f32) -> u32 {
    // A tree stands up to its height above its patch's box (which reaches
    // the terrain's highest top), and a little further is no harm.
    let reach = reach(tallest, px_per_block(screen), Fade::GAME) + 2.0 * tallest;
    let mut level = FINEST_LEVEL;
    while view.split_ratio * (PatchKey::new(level + 1, 0, 0).size() as f64) < reach as f64 {
        level += 1;
    }
    level
}

/// What a far patch is generated with to draw `blocks`' trees for `view`,
/// selected on `screen` ([`tree_level`]); `None` for a world without trees.
pub fn with_trees(blocks: TerrainBlocks, view: &FarView, screen: Viewport) -> Option<WithTrees> {
    let tallest = tallest(blocks)?;
    Some(WithTrees {
        blocks,
        up_to_level: tree_level(view, screen, tallest),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::far_streaming::{far_view, FarQuality};

    fn blocks() -> TerrainBlocks {
        let registry = cubara_render::load_registry();
        TerrainBlocks::from_registry(&registry)
            .with_oak(&crate::game::load_structure_registry(), &registry)
    }

    /// At the game's quad scale the tallest tree is drawn out to about
    /// 2.2 km at 1080 rows, and patches of quads of 64 (level 6) are kept
    /// from about 1.5 km and of 128 from 3.1 km: level 6 carries trees, 7
    /// none. Low splits less, so a level more carries them there.
    #[test]
    fn the_tree_level_is_where_patches_come_within_reach() {
        let blocks = blocks();
        let gate = Viewport::new(1920, 1080);
        let view = |quality| far_view([0.0; 3], gate, None, quality).expect("drawn");
        let level = |quality| with_trees(blocks, &view(quality), gate).map(|t| t.up_to_level);
        assert_eq!(level(FarQuality::Medium), Some(6));
        assert_eq!(level(FarQuality::High), Some(6));
        assert_eq!(level(FarQuality::Low), Some(7));
        let bare = TerrainBlocks {
            oak: None,
            ..blocks
        };
        assert_eq!(with_trees(bare, &view(FarQuality::Medium), gate), None);
    }

    /// **The tree level is the same on every screen** ([`tree_level`]):
    /// over the seeded sweep of screens of issue #394 -- 180 to 2,160 rows,
    /// square to 32:9 -- at every quality, each screen's level is the gate
    /// screen's. Seen to fail with the fade in the middle of the frame's
    /// pixels (as #449 built it) against the far terrain's pixels anywhere:
    /// a 32:9 screen then splits its patches 1.52 times as far out as it
    /// draws trees, and its coarsest level with trees is one finer than the
    /// gate's (7,680 x 2,160 at Low: 6, against 7).
    #[test]
    fn the_tree_level_is_every_screens() {
        let blocks = blocks();
        let gate = Viewport::new(1920, 1080);
        let seed = 0x0394_7ee5;
        for quality in [FarQuality::Low, FarQuality::Medium, FarQuality::High] {
            let at = |screen: Viewport| {
                let view = far_view([0.0; 3], screen, None, quality).expect("drawn");
                with_trees(blocks, &view, screen).map(|t| t.up_to_level)
            };
            for screen in cubara_render::viewport::sweep(128, seed) {
                assert_eq!(
                    at(screen),
                    at(gate),
                    "seed {seed:#x}, {quality:?} on {screen:?}"
                );
            }
        }
    }

    /// **The far trees restate their pixels as the far terrain does**
    /// (issue #394, one restatement): both were chosen on a 16:9 screen
    /// and are held anywhere in the frame at that screen's corner stretch,
    /// the far terrain's sizes counted in rows
    /// (`far_streaming::ANYWHERE_PER_MEASURED_PX`) and the trees' at the
    /// middle of the frame (`far_trees::ANYWHERE_PER_FADE_PX`), whose pixel
    /// is `2 tan(fov / 2) / fov` of a row's. If either screen changed alone,
    /// the tree level would stop being every screen's.
    #[test]
    fn the_trees_restate_their_pixels_as_the_far_terrain_does() {
        use cubara_render::far_trees::ANYWHERE_PER_FADE_PX;
        use cubara_render::viewport::FOV_Y;
        let row_per_middle_px = 2.0 * (FOV_Y / 2.0).tan() / FOV_Y;
        let terrain = crate::far_streaming::ANYWHERE_PER_MEASURED_PX * row_per_middle_px;
        assert!(
            (ANYWHERE_PER_FADE_PX / terrain - 1.0).abs() < 1e-12,
            "the trees {ANYWHERE_PER_FADE_PX}, the far terrain {terrain}"
        );
    }

    /// **A far patch's trees are drawn while it is, and go with it**: the
    /// window's wiring (`FarStreaming::update` hands the renderer each
    /// patch's trees with the patch, `Renderer::far_remove` drops them with
    /// it). Streamed round the gate's hill eye until settled, the renderer
    /// holds exactly the trees of the patches it draws, and some; a new
    /// world holds none.
    #[test]
    fn a_patchs_trees_come_and_go_with_it() {
        use crate::far_streaming::{voxel_hole, FarStreaming, VoxelBox};
        let eye = [8.0, 300.0, 8.0];
        let camera = cubara_render::CameraPose {
            eye: glam::DVec3::from_array(eye.map(f64::from)),
            look_dir: glam::Vec3::new(1.0, -0.25, 0.0),
        };
        let Some((mut renderer, _assets)) = cubara_render::Renderer::offscreen(
            320,
            180,
            camera,
            cubara_render::ArenaCapacity::FLOOR,
        ) else {
            cubara_render::headless::skip_or_require_gpu("a_patchs_trees_come_and_go_with_it");
            return;
        };
        let seed = cubara_world::World::new().seed();
        let mut far = FarStreaming::new(
            seed,
            FarQuality::Medium,
            crate::threads::ThreadBudget::of_this_machine(),
        )
        .with_far_trees(blocks());
        let hole = voxel_hole(eye);
        // A slow runner generates the patches slowly; a few seconds here.
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(300) {
            far.update(&mut renderer, eye, VoxelBox::settled(hole));
            if far.settled() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(far.settled(), "the far terrain did not settle in 300 s");
        let held = renderer.far_trees_counts().1;
        assert_eq!(held, far.trees_of_drawn_patches());
        assert!(held > 10_000, "only {held} far trees held");
        far.reset(seed, &mut renderer);
        assert_eq!(
            renderer.far_trees_counts().1,
            0,
            "a new world kept the old one's trees"
        );
    }
}
