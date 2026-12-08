//! **A node drawn late stands on its envelope** (issue #423;
//! `docs/PHASE3_ARCHITECTURE.md` §9.23).
//!
//! The coarse levels' tops are the mean of the columns they cover (§9.3), so
//! a finer level stands above a coarser one over part of every slope. At
//! rest that never shows: the distance morph has a node's finer replacements
//! draw its own heights at the distance it splits, and move away from them
//! only nearer in (§9.6). But a split is *late* whenever the finer nodes are
//! not meshed yet -- a slow machine, a fast camera -- and the coarse node is
//! then drawn where the finished frame has finer ground standing above it:
//! sky where land should be (§9.14).
//!
//! The rule: a coarse node drawn nearer than the distance at which it should
//! already have split draws its top faces a second time, raised toward the
//! highest column under each (from its own copy of their corners, `cubara_voxel::LateCover`) and closed
//! by their side walls (the **cover pass**, `cover.wgsl`), by how far its
//! finer replacements would have moved away from its heights by now: one
//! minus the finer level's morph factor at the node's nearest point
//! ([`late_rise`]). Nothing finer stands above that, at any morph factor, so
//! a late split shows land where the finished frame has sky -- a pop -- and
//! never sky where it has land. At rest no node is drawn that near, so
//! nothing rises and nothing is drawn by this pass.

use glam::Vec3;

use crate::render::MorphParams;

/// How far, 0 to 1, a drawn level-`level` node whose box is `[min, max)`
/// (blocks, in the same space as `eye`) stands **late**: one minus the factor
/// the next finer level's morph band gives at the box's nearest point -- how
/// far the finer nodes that should have replaced it would have moved away
/// from its heights by now. 0 for level 0, which nothing finer replaces;
/// for a level whose finer level does not morph; and wherever the node is
/// as far out as a node at rest ever is, since the finer band ends where
/// the selection splits a node (`cubara_world::morph::morph_bands`'
/// `outer_margin`). **The one implementation**: the arena picks the late
/// nodes with it and hands the cover pass their rise.
///
/// The metric is the morph metric of a vertex of the finer level
/// (`cubara_world::morph::morph_metric`), taken at the box's nearest point:
/// the horizontal distance to the box's footprint, or the squashed vertical
/// distance to its rows -- the rows that are a finer vertex's slab
/// (`cubara_world::morph::slab_gap`). The nearest point, not each vertex:
/// every finer vertex over the node has moved at least as far by then, so
/// one rise for the whole node is never short of any of them.
pub fn late_rise(min: Vec3, max: Vec3, level: u32, eye: Vec3, params: &MorphParams) -> f32 {
    let Some((start, end)) = level
        .checked_sub(1)
        .and_then(|finer| params.bands.get(finer as usize).copied().flatten())
    else {
        return 0.0;
    };
    let gap = (min - eye).max(eye - max).max(Vec3::ZERO);
    let squash = params.squash.max(1.0);
    let vertical = gap.y.max(squash * (gap.y - params.shift));
    let metric = gap.x.hypot(gap.z).max(vertical);
    let factor = ((metric - start) / (end - start).max(f32::MIN_POSITIVE)).clamp(0.0, 1.0);
    1.0 - factor
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game's bands at the default schedule and squash, as
    /// `cubara-app`'s `morph_params` hands them over (levels 0 to 2 morph,
    /// level 3 meets the far terrain): each ends 32 blocks before its ring's
    /// edge at 160, 288 and 512 blocks.
    fn params() -> MorphParams {
        MorphParams {
            bands: [
                Some((96.0, 128.0)),
                Some((224.0, 256.0)),
                Some((416.0, 480.0)),
                None,
            ],
            squash: 2.0,
            shift: 48.0,
        }
    }

    fn node_at(level: u32, x: f32) -> (Vec3, Vec3) {
        let side = (16u32 << level) as f32;
        (Vec3::new(x, 0.0, 0.0), Vec3::new(x + side, side, side))
    }

    #[test]
    fn a_node_rises_as_its_finer_band_unmorphs_and_not_before() {
        let p = params();
        let eye = Vec3::new(0.0, 10.0, 8.0);
        // Level 1 reads level 0's band, 96 to 128 blocks.
        for (x, want) in [
            (200.0, 0.0),
            (128.0, 0.0),
            (112.0, 0.5),
            (96.0, 1.0),
            (40.0, 1.0),
        ] {
            let (min, max) = node_at(1, x);
            let r = late_rise(min, max, 1, eye, &p);
            assert!((r - want).abs() < 1e-6, "level 1 at {x}: {r}, want {want}");
        }
        // Level 3 reads level 2's band.
        let (min, max) = node_at(3, 448.0);
        assert!((late_rise(min, max, 3, eye, &p) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn level_0_and_a_finer_level_with_no_band_never_rise() {
        let p = MorphParams {
            bands: [None, Some((288.0, 352.0)), None, None],
            ..params()
        };
        let eye = Vec3::ZERO;
        let (min, max) = node_at(0, 0.0);
        assert_eq!(late_rise(min, max, 0, eye, &p), 0.0);
        let (min, max) = node_at(1, 0.0);
        assert_eq!(late_rise(min, max, 1, eye, &p), 0.0, "level 0 has no band");
        let (min, max) = node_at(3, 0.0);
        assert_eq!(late_rise(min, max, 3, eye, &p), 0.0, "level 2 has no band");
        assert_eq!(late_rise(min, max, 3, eye, &MorphParams::OFF), 0.0);
    }

    /// The nearest point decides, horizontally and vertically: a node whose
    /// far side is in the band but whose near side is past it stands
    /// wholly late; a node above or below the eye counts its rows' gap,
    /// squashed beyond the shift.
    #[test]
    fn the_nearest_point_and_the_squashed_rows_decide() {
        let p = params();
        let eye = Vec3::new(0.0, 0.0, 8.0);
        let (min, max) = node_at(1, 90.0);
        assert_eq!(late_rise(min, max, 1, eye, &p), 1.0, "its near side is in");
        // Straight over a node's rows, 38 blocks above them: counted once
        // (2 * (38 - 48) is less), inside level 0's band start.
        let (min, max) = (Vec3::new(-16.0, 0.0, -16.0), Vec3::new(16.0, 32.0, 16.0));
        assert_eq!(late_rise(min, max, 1, Vec3::new(0.0, 70.0, 0.0), &p), 1.0);
        // 100 blocks over them: squashed to 2 * (100 - 48) = 104, a quarter
        // of the way into the band.
        let r = late_rise(min, max, 1, Vec3::new(0.0, 132.0, 0.0), &p);
        assert!((r - 0.75).abs() < 1e-6, "{r}");
    }
}
