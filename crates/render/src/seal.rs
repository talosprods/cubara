//! **The crack seal, on screen** (issues #394 and #469): the CPU's form of
//! `face.wgsl`'s seal -- a corner of a greedy mesh's face moves out along the
//! face's two in-plane axes by `CRACK_SEAL` of its distance (an angle), and
//! by at least [`SEAL_FLOOR_PX`] pixels as drawn along each, however end-on
//! the axis is seen -- held to the shader line for line
//! (`the_shader_seals_as_this_module_does`).
//!
//! **Why a floor in pixels.** A T-junction's corner lands a rounding error
//! off the long edge beside it, and the seal pushes it across. An angle is
//! the same push across the line of sight at every distance, but along an
//! axis seen nearly end-on it is foreshortened: at #469's "down" eye a
//! riser's vertical axis, 10.7 degrees off the line of sight 420 blocks
//! away, moved 0.012 px on screen, and single pixels of sky showed through
//! at 11 of the sweep's 700 eyes -- at none with the floor (one build, the
//! floor switched off and on). The floor is in pixels of the viewport drawn,
//! so it holds on any screen (#394), and it only decides where the angle has
//! shrunk below it. That it closed those eyes is measured, not a bound.
//!
//! **What it does not close.** A face seen edge-on whose axes are not
//! end-on: #469's two "high" eyes, risers 0.35 and 0.65 degrees from
//! edge-on with their axes 28 to 62 degrees off the line of sight, where the
//! angle already moves each axis 0.03-0.05 px and the floor does nothing
//! (their sweeps read 4 of 150 and 2 of 525 eyes, with it and without). The
//! crack there opens across the face's sliver, and on a plane that close to
//! edge-on the two axes run about one degree apart on screen: a push along
//! one crosses the other's edges by 1.5-2.2% of itself, 0.0004-0.0011 px for
//! this seal. To be sure of crossing a whole 1/256-px step it would take
//! 0.18-0.26 px along the axes -- a floor that size moves every corner on the
//! screen -- and the push needed grows without bound as the plane turns
//! edge-on. No seal of a bounded size closes that by construction; a mesh
//! without T-junctions there does (#469's other option).

use glam::{Mat4, Vec2, Vec3, Vec4, Vec4Swizzles};

/// `face.wgsl`'s `CRACK_SEAL`: how far a corner moves out of its face per
/// block of distance from the eye.
pub const CRACK_SEAL: f32 = 0.00006;

/// `face.wgsl`'s `SEAL_FLOOR_PX`: the least a corner moves out along each
/// in-plane axis as drawn, in pixels. **Chosen, not derived**: four times
/// the rasterizer's 1/256-px subpixel grid, and under what `CRACK_SEAL`
/// pushes across the line of sight down to about 300 rows -- so it decides
/// only where the angle has shrunk.
pub const SEAL_FLOOR_PX: f32 = 0.015625;

/// The rasterizer's subpixel grid, in pixels: what a push under it can be
/// rounded away by (Direct3D's and Vulkan's eight bits of subpixel
/// precision; Metal's at least as fine).
pub const SUBPIXEL_PX: f32 = 1.0 / 256.0;

/// The clip position of a face's corner at `at` after its seal: out along
/// the in-plane axes `u` and `v` (unit, signed outward) by `CRACK_SEAL` of
/// its distance from `eye` times each axis's `share` (1, or a latent
/// riser's morph), and further on screen where that shows less than
/// [`SEAL_FLOOR_PX`] times the share. `half_px` is the viewport's half size
/// in pixels; zero turns the floor off. `face.wgsl`'s `seal_floor` with the
/// world seal `mesh.wgsl` applies before it.
#[allow(clippy::too_many_arguments)]
pub fn sealed_clip(
    view_proj: Mat4,
    at: Vec3,
    u: Vec3,
    v: Vec3,
    (share_u, share_v): (f32, f32),
    eye: Vec3,
    half_px: Vec2,
) -> Vec4 {
    let push = CRACK_SEAL * at.distance(eye);
    let sealed = at + (u * share_u + v * share_v) * push;
    let clip = view_proj * sealed.extend(1.0);
    clip + axis_floor(clip, view_proj * u.extend(0.0), share_u, push, half_px)
        + axis_floor(clip, view_proj * v.extend(0.0), share_v, push, half_px)
}

/// `face.wgsl`'s `seal_axis_floor`: the clip-space nudge that brings one
/// axis's push on screen up to the floor times its share, along the axis's
/// own direction on screen -- or nothing. What shows already is the world
/// seal along the axis, `share * push` blocks: without the share, a partly
/// open latent riser's axis fell short of its floor by
/// `(1 - share) * per_block * push` (the review of #468).
fn axis_floor(c: Vec4, d: Vec4, share: f32, push: f32, half_px: Vec2) -> Vec4 {
    let px = (d.xy() * c.w - c.xy() * d.w) / (c.w * c.w) * half_px;
    let per_block = px.length();
    let want = SEAL_FLOOR_PX * share;
    let short = want - per_block * push * share;
    let usable = c.w > 0.0 && per_block > 0.0 && short > 0.0 && half_px.x > 0.0;
    let more = if usable {
        px / per_block.max(1e-30) * short
    } else {
        Vec2::ZERO
    };
    let ndc = more / half_px.max(Vec2::splat(1e-30)) * c.w;
    Vec4::new(ndc.x, ndc.y, 0.0, 0.0)
}

/// Where a clip position lands on screen, in pixels from the frame's middle
/// (y up): what a push is measured in.
pub fn to_px(clip: Vec4, half_px: Vec2) -> Vec2 {
    clip.xy() / clip.w * half_px
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Viewport;

    /// A camera at `eye` looking along `dir`, on `view`: its view-projection
    /// (the renderer's projection) and its half size in pixels.
    fn camera(view: Viewport, eye: Vec3, dir: Vec3) -> (Mat4, Vec2) {
        let vp = view.projection() * Mat4::look_at_rh(eye, eye + dir, Vec3::Y);
        (
            vp,
            Vec2::new(view.width_px as f32, view.height_px as f32) * 0.5,
        )
    }

    /// How far, in pixels, a corner's seal moves it along axis `u`'s own
    /// direction on screen: the sealed position (with only `u` sealed)
    /// against the unsealed one, measured along the axis's screen direction.
    fn push_along(vp: Mat4, half_px: Vec2, at: Vec3, u: Vec3, eye: Vec3, floor: bool) -> f32 {
        push_along_shared(vp, half_px, at, (u, 1.0), eye, floor)
    }

    /// [`push_along`] for an axis that gets `share` of the seal.
    fn push_along_shared(
        vp: Mat4,
        half_px: Vec2,
        at: Vec3,
        (u, share): (Vec3, f32),
        eye: Vec3,
        floor: bool,
    ) -> f32 {
        let h = if floor { half_px } else { Vec2::ZERO };
        let sealed = sealed_clip(vp, at, u, Vec3::ZERO, (share, 0.0), eye, h);
        let from = to_px(vp * at.extend(1.0), half_px);
        let to = to_px(sealed, half_px);
        // The axis on screen: where a step along it goes.
        let step = 0.05 * at.distance(eye);
        let dir = (to_px(vp * (at + u * step).extend(1.0), half_px) - from).normalize_or_zero();
        (to - from).dot(dir)
    }

    /// **The floor holds however end-on an axis is seen** (issue #469): on
    /// several screens, for corners anywhere in the frame and axes seen from
    /// every angle -- half of them grazing, from 0.05 to 10 degrees off the
    /// line of sight -- every axis's push on screen is at least the floor.
    /// **And today's seal does not** (the positive control, in the test):
    /// without the floor, the grazing axes move under the subpixel grid.
    #[test]
    fn the_floor_holds_however_end_on_the_axis_is_seen() {
        let mut s = 0x469_5EA1u64;
        let mut next = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f32 / (1u64 << 53) as f32
        };
        let (mut checked, mut under_grid_without) = (0, 0);
        for view in [
            Viewport::new(1920, 1080),
            Viewport::new(3840, 1080),
            Viewport::new(320, 180),
            Viewport::new(3840, 2160),
        ] {
            for i in 0..400 {
                let axis = match (next() * 3.0) as u32 {
                    0 => Vec3::X,
                    1 => Vec3::Y,
                    _ => Vec3::Z,
                };
                let u = if next() < 0.5 { axis } else { -axis };
                // The line of sight to the corner: grazing the axis, or any.
                let random = Vec3::new(next() - 0.5, next() - 0.5, next() - 0.5).normalize();
                let sight = if i % 2 == 0 {
                    let perp = u.cross(random).normalize();
                    let off = (0.05 + next() * 9.95f32).to_radians();
                    (u * off.cos() * if next() < 0.5 { 1.0 } else { -1.0 } + perp * off.sin())
                        .normalize()
                } else {
                    random
                };
                let eye = Vec3::new(next() * 40.0 - 20.0, next() * 400.0, next() * 40.0 - 20.0);
                let at = eye + sight * (20.0 + next() * 1980.0);
                // Looking near it, so it lands anywhere in the frame.
                let look =
                    (sight + Vec3::new(next() - 0.5, next() - 0.5, next() - 0.5) * 0.5).normalize();
                let (vp, half_px) = camera(view, eye, look);
                let c = vp * at.extend(1.0);
                let on_screen = c.w > 0.0 && (c.x / c.w).abs() < 1.0 && (c.y / c.w).abs() < 1.0;
                if !on_screen {
                    continue;
                }
                let along = push_along(vp, half_px, at, u, eye, true);
                assert!(
                    along >= SEAL_FLOOR_PX - 1e-3,
                    "{view:?}, eye {eye}, corner {at}, axis {u}: pushed {along} px"
                );
                checked += 1;
                if push_along(vp, half_px, at, u, eye, false) < SUBPIXEL_PX {
                    under_grid_without += 1;
                }
            }
        }
        assert!(checked > 800, "{checked} axes checked");
        assert!(
            under_grid_without > 50,
            "{under_grid_without} grazing: the sweep cannot tell"
        );
        // An axis 0.37 degrees off the line of sight, 600 blocks away.
        let view = Viewport::new(1920, 1080);
        let eye = Vec3::new(0.0, 100.0, 0.0);
        let dir = Vec3::new(1.0, -0.2, 0.0).normalize();
        let at = eye + dir * 600.0;
        let (vp, half_px) = camera(view, eye, dir);
        let off = 0.37f32.to_radians();
        let side = dir.cross(Vec3::Y).normalize();
        let u = (dir * off.cos() + side * off.sin()).normalize();
        let without = push_along(vp, half_px, at, u, eye, false);
        let with = push_along(vp, half_px, at, u, eye, true);
        println!(
            "0.37 degrees from end-on, 600 blocks: {without:.4} px without the floor, {with:.4} with; \
             {under_grid_without} of {checked} axes under the grid without it"
        );
        assert!(without < SUBPIXEL_PX, "today's seal moves it {without} px");
        assert!(with >= SEAL_FLOOR_PX - 1e-3, "{with}");
    }

    /// **Where the angle already seals, the floor changes nothing**: a face
    /// seen across the line of sight gets exactly today's world seal, so the
    /// frames of every golden, drawn mostly so, move only where an axis is
    /// seen nearly end-on.
    #[test]
    fn where_the_angle_already_seals_the_floor_changes_nothing() {
        let view = Viewport::new(960, 540);
        let eye = Vec3::new(0.0, 50.0, 0.0);
        let dir = Vec3::new(1.0, -0.3, 0.2).normalize();
        let (vp, half_px) = camera(view, eye, dir);
        let at = eye + dir * 150.0;
        // Across the line of sight: up and sideways.
        for u in [Vec3::Y, dir.cross(Vec3::Y).normalize()] {
            let floored = sealed_clip(vp, at, u, Vec3::ZERO, (1.0, 0.0), eye, half_px);
            let plain = sealed_clip(vp, at, u, Vec3::ZERO, (1.0, 0.0), eye, Vec2::ZERO);
            assert_eq!(floored, plain, "{u}");
            // And today's push there is over the floor already.
            assert!(push_along(vp, half_px, at, u, eye, false) > SEAL_FLOOR_PX);
        }
    }

    /// **A partly open latent riser's axis gets its share of the floor**
    /// (the review of #468): on screen, the world seal shows `share` of the
    /// push, and the floor brings it up to `SEAL_FLOOR_PX * share` exactly --
    /// at shares between 0 and 1, on axes seen from 0.37 to 8 degrees off the
    /// line of sight, where the angle alone shows less.
    #[test]
    fn a_partly_open_riser_gets_its_share_of_the_floor() {
        let view = Viewport::new(1920, 1080);
        let eye = Vec3::new(0.0, 100.0, 0.0);
        let dir = Vec3::new(1.0, -0.2, 0.0).normalize();
        let at = eye + dir * 600.0;
        let (vp, half_px) = camera(view, eye, dir);
        let side = dir.cross(Vec3::Y).normalize();
        for degrees in [0.37f32, 2.0, 8.0] {
            let off = degrees.to_radians();
            let u = (dir * off.cos() + side * off.sin()).normalize();
            for share in [0.25f32, 0.5, 0.75] {
                let without = push_along_shared(vp, half_px, at, (u, share), eye, false);
                let with = push_along_shared(vp, half_px, at, (u, share), eye, true);
                assert!(
                    without < SEAL_FLOOR_PX * share,
                    "{degrees} degrees, share {share}: the angle alone shows {without} px"
                );
                assert!(
                    (with - SEAL_FLOOR_PX * share).abs() < 2e-4,
                    "{degrees} degrees, share {share}: {with} px, the floor is {}",
                    SEAL_FLOOR_PX * share
                );
            }
        }
    }

    /// A share of zero -- a latent riser before the morph opens it -- gets
    /// no floor either: it stays flat.
    #[test]
    fn an_axis_with_no_share_gets_no_floor() {
        let view = Viewport::new(1920, 1080);
        let eye = Vec3::new(0.0, 100.0, 0.0);
        let dir = Vec3::new(1.0, -0.2, 0.0).normalize();
        let (vp, half_px) = camera(view, eye, dir);
        let at = eye + dir * 600.0;
        let flat = sealed_clip(vp, at, Vec3::X, Vec3::Y, (1.0, 0.0), eye, half_px);
        let only_x = sealed_clip(vp, at, Vec3::X, Vec3::ZERO, (1.0, 0.0), eye, half_px);
        assert_eq!(flat, only_x);
    }

    /// **The shader seals as this module does**: `face.wgsl`'s floor is
    /// these lines, both pipelines call it, and the constants are this
    /// module's.
    #[test]
    fn the_shader_seals_as_this_module_does() {
        let face = include_str!("shaders/face.wgsl");
        for line in [
            "const CRACK_SEAL: f32 = 0.00006;",
            "const SEAL_FLOOR_PX: f32 = 0.015625;",
            "let px = (d.xy * c.w - c.xy * d.w) / (c.w * c.w) * half_px;",
            "let want = SEAL_FLOOR_PX * share;",
            "let short = want - per_block * push * share;",
            "let usable = c.w > 0.0 && per_block > 0.0 && short > 0.0 && half_px.x > 0.0;",
            "return vec4<f32>(more / max(half_px, vec2<f32>(1e-30)) * c.w, 0.0, 0.0);",
        ] {
            assert!(face.contains(line), "face.wgsl lacks `{line}`");
        }
        assert_eq!(CRACK_SEAL, 0.00006);
        assert_eq!(SEAL_FLOOR_PX, 0.015625);
        // The frame carries the viewport on every frame the scene draws.
        assert!(
            include_str!("scene.rs")
                .contains(".with_viewport(crate::Viewport::new(self.width, self.height));"),
            "the scene's frame uniform carries no viewport: the floor is off"
        );
        for (name, wgsl) in [
            ("mesh.wgsl", include_str!("shaders/mesh.wgsl")),
            ("far.wgsl", include_str!("shaders/far.wgsl")),
        ] {
            assert!(
                wgsl.contains("out.clip_pos = seal_floor("),
                "{name} draws no floor"
            );
            assert!(
                wgsl.contains("let half_px = vec2<f32>(frame.eye.w, frame.anchor.w);"),
                "{name} reads no viewport"
            );
        }
    }
}
