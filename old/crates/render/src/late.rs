//! **A node drawn late stands on its envelope** (issue #423;
//! `docs/PHASE3_ARCHITECTURE.md` §9.25).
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
//!
//! **Whatever the transition.** Where the frame draws no morph
//! (`--transition dither`, `--no-morph`) every level stands at its own
//! heights at every distance, so a late split there is the wholly-late case
//! from the first block: the rise is read off the ring schedule's bands
//! ([`LateBands::schedule`]), 1 inside the finer band's end and 0 beyond.

use glam::Vec3;

use crate::render::MorphParams;

/// **What a node's lateness is measured by** (issue #423, the review of
/// 2026-12-09): the bands the frame *draws* its morph with, and the bands of
/// the ring schedule the nodes are *selected* by. They are the same numbers
/// when the game morphs; under `--transition dither` and `--no-morph` the
/// frame draws none, and a node is late all the same -- the selection still
/// splits it where the schedule's band ends. Read off the drawn bands alone,
/// as this was first written, no node ever stood late there, and the
/// slow machine's flicker came back in full with no test going red.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LateBands {
    /// The morph the frame draws ([`crate::Renderer::set_morph`]): how a
    /// finer level's vertices stand, between their own height and their
    /// parent's. [`MorphParams::OFF`] where every level stands at its own.
    pub drawn: MorphParams,
    /// The ring schedule's bands ([`crate::Renderer::set_late_bands`]):
    /// where a level's band ends is where the selection splits the next
    /// coarser node, whatever the frame draws. [`MorphParams::OFF`] until
    /// the caller hands them in, and then only the drawn morph counts.
    pub schedule: MorphParams,
}

impl LateBands {
    /// Nothing drawn morphed and no schedule: no node ever stands late.
    pub const OFF: Self = Self {
        drawn: MorphParams::OFF,
        schedule: MorphParams::OFF,
    };

    /// The frame morphs by `drawn` and no schedule was handed in: lateness
    /// by the drawn bands alone (a test's, or a harness's own bands).
    pub const fn drawn(drawn: MorphParams) -> Self {
        Self {
            drawn,
            schedule: MorphParams::OFF,
        }
    }

    /// The `(start, end)` of the band a level-`level` node's lateness is
    /// read from, with the squash and shift its metric is taken by, and
    /// whether the frame draws the finer level morphed over it -- or `None`
    /// where nothing finer replaces the node (level 0) or the finer level
    /// has a band neither drawn nor scheduled. The drawn band first: it is
    /// where the finer vertices really stand.
    fn band(&self, level: u32) -> Option<((f32, f32), &MorphParams, bool)> {
        let finer = level.checked_sub(1)? as usize;
        let of = |p: &MorphParams| p.bands.get(finer).copied().flatten();
        match (of(&self.drawn), of(&self.schedule)) {
            (Some(band), _) => Some((band, &self.drawn, true)),
            (None, Some(band)) => Some((band, &self.schedule, false)),
            (None, None) => None,
        }
    }

    /// **Where the finest level's daylight turns into what the level above
    /// shows** (`docs/LIGHT.md` §6.2): the `(start, end)` of level 0's band,
    /// with the params its metric is taken by. The band that is drawn, or
    /// where none is the schedule's: a swap that dissolves (issue #492) moves
    /// no height, and the shade under a wood, which level 1 does not have,
    /// has to be gone by then all the same.
    pub fn light(&self) -> Option<((f32, f32), &MorphParams)> {
        self.band(1).map(|(band, by, _)| (band, by))
    }

    /// The largest morph metric at which a level-`level` node can stand
    /// late: its finer level's band's end, or `None` where it never does.
    /// The metric is never under the horizontal distance to the node, so a
    /// node at least this far off horizontally is at rest
    /// (`ChunkArena::prepare`'s scan passes it by on that alone).
    pub fn reach(&self, level: u32) -> Option<f32> {
        self.band(level).map(|((_, end), _, _)| end)
    }
}

/// How much wider than a band's end, squared, [`past_reach`] asks a node to
/// be before it passes it by: the rounding of two products and a sum in
/// `f32` is under a millionth, so a node passed by is past the end in exact
/// arithmetic too, and [`late_rise`] is 0 there. Chosen, not derived.
const REACH_SLACK: f32 = 1.000_001;

/// `reach` ([`LateBands::reach`]) as [`past_reach`] takes it: squared, and
/// a hair wide ([`REACH_SLACK`]).
pub fn reach_squared(reach: f32) -> f32 {
    reach * reach * REACH_SLACK
}

/// **Whether a node is at rest by its horizontal distance alone**: its box
/// `[min, max)` at least its level's reach from `eye` on the ground plane
/// (`reach_squared`: [`reach_squared`] of [`LateBands::reach`]). The morph
/// metric is never under that distance, so [`late_rise`] is 0 there
/// whatever the node's rows -- and this is two products and a compare,
/// where the rise costs a square root. What the arena's scan asks first of
/// every coarse node, every frame; at rest nearly all of them are past it.
/// It only ever passes by a node `late_rise` gives 0
/// (`a_node_passed_by_on_its_distance_alone_is_at_rest`).
pub fn past_reach(min: Vec3, max: Vec3, eye: Vec3, reach_squared: f32) -> bool {
    let gap = (min - eye).max(eye - max).max(Vec3::ZERO);
    gap.x * gap.x + gap.z * gap.z >= reach_squared
}

/// How far, 0 to 1, a drawn level-`level` node whose box is `[min, max)`
/// (blocks, in the same space as `eye`) stands **late**: how far the finer
/// nodes that should have replaced it would stand away from its heights by
/// now. 0 for level 0, which nothing finer replaces; for a level whose
/// finer level has no band, drawn or scheduled; and wherever the node is
/// as far out as a node at rest ever is, since the finer band ends where
/// the selection splits a node (`cubara_world::morph::morph_bands`'
/// `outer_margin`). **The one implementation**: the arena picks the late
/// nodes with it and hands the cover pass their rise.
///
/// - **Where the frame draws the finer level morphed** (the game's default):
///   one minus the factor that band gives at the box's nearest point. The
///   finer vertices have moved that far from the node's heights toward
///   their own.
/// - **Where it does not** (`--transition dither`, `--no-morph`: every level
///   at its own heights at every distance) but the schedule has a band:
///   **1 inside the band's end, 0 from there out.** The finer nodes stand
///   wholly at their own tops the moment they are due, so a node that is
///   late at all is wholly late. A step, and it has to be: anything less
///   leaves the finer ground over the cover.
///
/// The metric is the morph metric of a vertex of the finer level
/// (`cubara_world::morph::morph_metric`), taken at the box's nearest point:
/// the horizontal distance to the box's footprint, or the squashed vertical
/// distance to its rows -- the rows that are a finer vertex's slab
/// (`cubara_world::morph::slab_gap`). The nearest point, not each vertex:
/// every finer vertex over the node has moved at least as far by then, so
/// one rise for the whole node is never short of any of them.
pub fn late_rise(min: Vec3, max: Vec3, level: u32, eye: Vec3, bands: &LateBands) -> f32 {
    let Some(((start, end), params, morphed)) = bands.band(level) else {
        return 0.0;
    };
    let gap = (min - eye).max(eye - max).max(Vec3::ZERO);
    let squash = params.squash.max(1.0);
    let vertical = gap.y.max(squash * (gap.y - params.shift));
    let metric = gap.x.hypot(gap.z).max(vertical);
    if !morphed {
        return if metric < end { 1.0 } else { 0.0 };
    }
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
            let r = late_rise(min, max, 1, eye, &LateBands::drawn(p));
            assert!((r - want).abs() < 1e-6, "level 1 at {x}: {r}, want {want}");
        }
        // Level 3 reads level 2's band.
        let (min, max) = node_at(3, 448.0);
        assert!((late_rise(min, max, 3, eye, &LateBands::drawn(p)) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn level_0_and_a_finer_level_with_no_band_never_rise() {
        let p = MorphParams {
            bands: [None, Some((288.0, 352.0)), None, None],
            ..params()
        };
        let eye = Vec3::ZERO;
        let (min, max) = node_at(0, 0.0);
        assert_eq!(late_rise(min, max, 0, eye, &LateBands::drawn(p)), 0.0);
        let (min, max) = node_at(1, 0.0);
        assert_eq!(
            late_rise(min, max, 1, eye, &LateBands::drawn(p)),
            0.0,
            "level 0 has no band"
        );
        let (min, max) = node_at(3, 0.0);
        assert_eq!(
            late_rise(min, max, 3, eye, &LateBands::drawn(p)),
            0.0,
            "level 2 has no band"
        );
        assert_eq!(late_rise(min, max, 3, eye, &LateBands::OFF), 0.0);
    }

    /// **A frame that draws no morph has late nodes all the same** (the
    /// review of 2026-12-09 on #484): under `--transition dither` and
    /// `--no-morph` the frame's bands are off, and the schedule's, handed in
    /// beside them, say where a node should have split. There a node is
    /// wholly late inside the finer band's end -- the finer level stands at
    /// its own heights at every distance -- and at rest from the end out,
    /// as far as a node the selection draws ever is. Goes red read off the
    /// drawn bands alone (every rise 0), and with the morph's ramp kept
    /// where nothing morphs (0.5 half-way).
    #[test]
    fn with_no_morph_drawn_a_node_inside_the_schedules_band_stands_wholly_late() {
        let bands = LateBands {
            drawn: MorphParams::OFF,
            schedule: params(),
        };
        let eye = Vec3::new(0.0, 10.0, 8.0);
        // Level 3 reads level 2's band, 416 to 480 blocks: wholly late
        // anywhere inside its end, half-way included; at rest from the end.
        for (x, want) in [
            (100.0, 1.0),
            (416.0, 1.0),
            (448.0, 1.0),
            (479.0, 1.0),
            (480.0, 0.0),
            (600.0, 0.0),
        ] {
            let (min, max) = node_at(3, x);
            let r = late_rise(min, max, 3, eye, &bands);
            assert_eq!(r, want, "level 3 at {x} with no morph drawn");
        }
        // Level 1 reads level 0's, 96 to 128.
        let (min, max) = node_at(1, 112.0);
        assert_eq!(late_rise(min, max, 1, eye, &bands), 1.0);
        let (min, max) = node_at(1, 128.0);
        assert_eq!(late_rise(min, max, 1, eye, &bands), 0.0);
        // Level 0 is replaced by nothing, whatever the bands.
        let (min, max) = node_at(0, 0.0);
        assert_eq!(late_rise(min, max, 0, eye, &bands), 0.0);
        // The vertical part by the schedule's squash and shift: 100 blocks
        // over a level-1 node's rows is 2 * (100 - 48) = 104, inside 128.
        let (min, max) = (Vec3::new(-16.0, 0.0, -16.0), Vec3::new(16.0, 32.0, 16.0));
        assert_eq!(
            late_rise(min, max, 1, Vec3::new(0.0, 132.0, 0.0), &bands),
            1.0
        );
        assert_eq!(
            late_rise(min, max, 1, Vec3::new(0.0, 150.0, 0.0), &bands),
            0.0
        );
    }

    /// **Where the frame does morph, the drawn band decides, the schedule
    /// beside it or not**: the game hands in both and they are the same
    /// numbers, so the default transition's rise is what it was before the
    /// schedule was handed in at all. Goes red if the schedule's step takes
    /// over a level the frame morphs.
    #[test]
    fn where_the_frame_morphs_the_drawn_band_decides() {
        let both = LateBands {
            drawn: params(),
            schedule: params(),
        };
        let eye = Vec3::new(0.0, 10.0, 8.0);
        for x in [40.0, 96.0, 104.0, 112.0, 127.0, 128.0, 200.0] {
            let (min, max) = node_at(1, x);
            assert_eq!(
                late_rise(min, max, 1, eye, &both),
                late_rise(min, max, 1, eye, &LateBands::drawn(params())),
                "level 1 at {x}"
            );
        }
        let (min, max) = node_at(1, 112.0);
        assert!((late_rise(min, max, 1, eye, &both) - 0.5).abs() < 1e-6);
        // How far a node can stand late at all: its finer band's end.
        assert_eq!(both.reach(1), Some(128.0));
        assert_eq!(both.reach(3), Some(480.0));
        assert_eq!(both.reach(0), None);
        assert_eq!(LateBands::OFF.reach(2), None);
        assert_eq!(
            LateBands {
                drawn: MorphParams::OFF,
                schedule: params()
            }
            .reach(2),
            Some(256.0)
        );
    }

    /// **A node passed by on its distance alone is at rest**: over nodes of
    /// every coarse level, at every distance and height round the eye and
    /// right at each band's end, under the drawn morph and under the
    /// schedule's step, whatever [`past_reach`] passes by has a rise of 0
    /// -- and it does pass by the nodes past the band's end on the ground
    /// plane, which is what makes the scan cheap at rest. Goes red with the
    /// reach halved (late nodes passed by) and with the vertical gap counted
    /// in (a node under the eye passed by).
    #[test]
    fn a_node_passed_by_on_its_distance_alone_is_at_rest() {
        let both = LateBands {
            drawn: params(),
            schedule: params(),
        };
        let step = LateBands {
            drawn: MorphParams::OFF,
            schedule: params(),
        };
        let (mut passed, mut late_kept, mut asked) = (0, 0, 0);
        for bands in [both, step] {
            for level in 1..=3u32 {
                let end = bands.reach(level).expect("a coarse level has a finer band");
                let reach = reach_squared(end);
                let side = (16u32 << level) as f32;
                let mut distances: Vec<f32> = (0..80).map(|i| i as f32 * 9.7).collect();
                // Right at the end, a hair inside and a hair outside.
                distances.extend([end - 0.001, end, end + 0.001, end * 0.999_999_9]);
                for &d in &distances {
                    for (ux, uz) in [(1.0f32, 0.0f32), (0.6, 0.8), (-0.28, 0.96), (0.0, -1.0)] {
                        for eye_y in [-300.0f32, -200.0, 10.0, 70.0, 132.0, 900.0] {
                            // The box's nearest corner `d` blocks from the
                            // eye along (ux, uz).
                            let near = Vec3::new(ux * d, 0.0, uz * d);
                            let min = Vec3::new(
                                if ux >= 0.0 { near.x } else { near.x - side },
                                0.0,
                                if uz >= 0.0 { near.z } else { near.z - side },
                            );
                            let max = min + Vec3::splat(side);
                            let eye = Vec3::new(0.0, eye_y, 0.0);
                            let rise = late_rise(min, max, level, eye, &bands);
                            asked += 1;
                            if past_reach(min, max, eye, reach) {
                                passed += 1;
                                assert_eq!(
                                    rise, 0.0,
                                    "level {level}, {d} blocks off along ({ux}, {uz}), the eye at \
                                     {eye_y}: passed by, and it stands {rise} late"
                                );
                                assert!(d >= end * 0.999, "passed by {d} blocks off, inside {end}");
                            } else {
                                late_kept += (rise > 0.0) as u32;
                                // Not passed by: within a block of the end,
                                // or inside it.
                                assert!(
                                    d <= end + 1.0,
                                    "{d} blocks off, past {end}, not passed by"
                                );
                            }
                        }
                    }
                }
            }
        }
        assert!(
            passed * 4 > asked && late_kept * 10 > asked,
            "{passed} passed by and {late_kept} late of {asked}"
        );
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
        assert_eq!(
            late_rise(min, max, 1, eye, &LateBands::drawn(p)),
            1.0,
            "its near side is in"
        );
        // Straight over a node's rows, 38 blocks above them: counted once
        // (2 * (38 - 48) is less), inside level 0's band start.
        let (min, max) = (Vec3::new(-16.0, 0.0, -16.0), Vec3::new(16.0, 32.0, 16.0));
        assert_eq!(
            late_rise(min, max, 1, Vec3::new(0.0, 70.0, 0.0), &LateBands::drawn(p)),
            1.0
        );
        // 100 blocks over them: squashed to 2 * (100 - 48) = 104, a quarter
        // of the way into the band.
        let r = late_rise(
            min,
            max,
            1,
            Vec3::new(0.0, 132.0, 0.0),
            &LateBands::drawn(p),
        );
        assert!((r - 0.75).abs() < 1e-6, "{r}");
    }
}
