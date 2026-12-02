//! **One view of the world: its size in pixels and its field of view** --
//! what every screen-dependent decision is derived from (issue #394, "no
//! resolution is special").
//!
//! The owner's requirement (2026-11-10): the engine works the same on any
//! screen, from 360p to a 4K super-ultrawide, with nothing tuned to one
//! resolution. So nothing that depends on the screen -- how far the voxel
//! rings reach, how finely the far terrain is drawn, what a test's pixel
//! bound means -- is a constant written for one screen: each is worked out
//! from the [`Viewport`] it is drawn for, at runtime, and handed in (Rule 2).
//!
//! **Hor+** (the issue's decision 2): the vertical field of view is fixed
//! ([`FOV_Y`]) and the horizontal one follows the aspect ratio, so a wider
//! screen sees more to the sides and a squarer one less. Nothing is cropped
//! or stretched. A field-of-view setting later changes [`Viewport::fov_y`]
//! and nothing else.
//!
//! Two angles of a pixel are used, each where its question is:
//!
//! - [`Viewport::rad_per_px_y`], the vertical field of view over the rows:
//!   the angle a row covers on average. The unit the ring radii, T1 and the
//!   transition studies measure in -- a terrain step, seen from the side,
//!   is a height, and the rows are what show it.
//! - [`Viewport::rad_per_px_anywhere`]: the angle below which a feature is
//!   at most one pixel **anywhere in the view**, its corners included,
//!   where the perspective stretches what it shows the most. The unit the
//!   far terrain's bounds hold in (issue #394: its split ratio and error
//!   bound "hold across the whole visible angle"), because a 32:9 screen
//!   shows the far terrain 64 degrees off the view axis, where a 16:9 one
//!   shows none of it.

/// The renderer's vertical field of view, radians: 60 degrees. The one
/// place it is written; the projection ([`Viewport::projection`]) and
/// every screen-space decision read it from a [`Viewport`].
pub const FOV_Y: f64 = std::f64::consts::FRAC_PI_3;

/// One view: its width and height in pixels and its vertical field of view.
/// A frame drawn on several monitors is several of these (decision 2a);
/// everything the views share (the level of detail, streaming, meshing) is
/// worked out once for the set of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width_px: u32,
    pub height_px: u32,
    /// Radians.
    pub fov_y: f64,
}

impl Viewport {
    /// A `width_px` x `height_px` view at the renderer's [`FOV_Y`]. A size of
    /// zero (a minimised window) counts as one pixel, so every angle below
    /// stays finite.
    pub fn new(width_px: u32, height_px: u32) -> Self {
        Self {
            width_px: width_px.max(1),
            height_px: height_px.max(1),
            fov_y: FOV_Y,
        }
    }

    /// The same size with another vertical field of view, radians.
    pub fn with_fov_y(self, fov_y: f64) -> Self {
        Self { fov_y, ..self }
    }

    /// Width over height.
    pub fn aspect(self) -> f64 {
        self.width_px as f64 / self.height_px as f64
    }

    /// `(width, height)` in pixels.
    pub fn size(self) -> (u32, u32) {
        (self.width_px, self.height_px)
    }

    /// The horizontal field of view, radians: Hor+, so the image plane is as
    /// much wider than it is tall as the screen is.
    pub fn fov_x(self) -> f64 {
        2.0 * ((self.fov_y * 0.5).tan() * self.aspect()).atan()
    }

    /// The vertical field of view over the rows: the angle a row of pixels
    /// covers on average. See the module doc for where this is the unit.
    pub fn rad_per_px_y(self) -> f64 {
        self.fov_y / self.height_px as f64
    }

    /// The horizontal field of view over the columns: the angle a column
    /// covers on average. Smaller than [`rad_per_px_y`](Self::rad_per_px_y)
    /// on any screen wider than it is tall: the perspective packs the
    /// columns' angles tighter towards the sides.
    pub fn rad_per_px_x(self) -> f64 {
        self.fov_x() / self.width_px as f64
    }

    /// How many pixels one unit of the image plane at distance one spans:
    /// the focal length, in pixels. A feature parallel to the image plane,
    /// `s` blocks across at depth `z` along the view axis, is
    /// `s * focal_px / z` pixels wide wherever it is on screen.
    pub fn focal_px(self) -> f64 {
        self.height_px as f64 * 0.5 / (self.fov_y * 0.5).tan()
    }

    /// The angle between the view axis and the view's corners, radians: the
    /// most any visible point lies off the axis.
    pub fn widest_angle(self) -> f64 {
        let ty = (self.fov_y * 0.5).tan();
        (ty * self.aspect()).hypot(ty).atan()
    }

    /// **The angle below which a feature parallel to the image plane is at
    /// most a pixel anywhere in the view**: such a feature `s` blocks across
    /// that the eye sees from `d` blocks away (so it subtends about `s / d`)
    /// is at most `(s / d) / rad_per_px_anywhere()` pixels on screen,
    /// wherever in the frame it lands. Its depth along the view axis is at
    /// least `d * cos(widest_angle)`, and at depth `z` it is
    /// `s * focal_px / z` pixels: so this is `cos(widest_angle) / focal_px`.
    ///
    /// Distance and depth agree only on the view axis; towards the corners
    /// the perspective stretches what it shows, the more the wider the view
    /// -- `1 / cos 49.7` at 16:9 and 60 degrees, `1 / cos 64.9` at 32:9. A
    /// bound that is to hold everywhere in the view, and is decided by
    /// distance alone (the far terrain's selection is the same in every
    /// direction, decision 2a), holds in this unit.
    ///
    /// **Exact for heights, not for widths along the ground** (the review
    /// of #468): a vertical feature is parallel to the image plane of a
    /// camera that looks level -- the far terrain's errors, a tree's height
    /// -- so this bounds it. A ground quad at the frame's sides also spreads
    /// across the screen through its depth: a square one, `s` on a side,
    /// is up to `1 + tan` of its angle off the axis times as wide as its
    /// edge parallel to the image plane -- 2.03 at the sides of a 16:9
    /// frame at 60 degrees, 3.05 at 32:9's
    /// (`pixels_anywhere_bound_heights_not_a_ground_quads_width`) -- and
    /// this unit does not bound that.
    pub fn rad_per_px_anywhere(self) -> f64 {
        self.widest_angle().cos() / self.focal_px()
    }

    /// The projection for this view: right-handed, reversed-Z
    /// ([`crate::render::reverse_z`]), with the renderer's near and far
    /// planes, at this view's own field of view. What every camera of the
    /// renderer is drawn through (`CameraUniform::look_view_proj`,
    /// `CameraPose::view_proj`): the field of view the fog, the rings and
    /// the far terrain are worked out at is the one the frame is drawn at.
    /// Its aspect is the `f32` quotient of the sizes, as the renderer's
    /// own always was, so the gate's frame is drawn bit for bit as before.
    pub fn projection(self) -> glam::Mat4 {
        crate::render::projection(
            self.fov_y as f32,
            self.width_px as f32 / self.height_px as f32,
        )
    }
}

/// The range of screens every property of issue #394 holds over (decision
/// 3): widths in pixels.
pub const SWEEP_WIDTH: std::ops::RangeInclusive<u32> = 320..=7680;
/// ...heights in pixels...
pub const SWEEP_HEIGHT: std::ops::RangeInclusive<u32> = 180..=2160;
/// ...and aspect ratios, from square to 32:9.
pub const SWEEP_ASPECT: (f64, f64) = (1.0, 32.0 / 9.0);

/// **`count` seeded screens across the sweep** (decision 3): a height in
/// [`SWEEP_HEIGHT`] and an aspect in [`SWEEP_ASPECT`], each uniform, the
/// width following -- held inside [`SWEEP_WIDTH`] -- and the first two the
/// sweep's corners (its smallest and its widest tallest screen), so every
/// run has them. The same `seed` gives the same screens; a test prints the
/// seed and the screen it failed on. One generator for every sweep, so the
/// properties hold over one range.
pub fn sweep(count: usize, seed: u64) -> Vec<Viewport> {
    let mut s = seed | 1;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f64 / (1u64 << 53) as f64
    };
    let corners = [
        Viewport::new(*SWEEP_WIDTH.start(), *SWEEP_HEIGHT.start()),
        Viewport::new(*SWEEP_WIDTH.end(), *SWEEP_HEIGHT.end()),
    ];
    let random = std::iter::repeat_with(move || {
        let (h0, h1) = (*SWEEP_HEIGHT.start() as f64, *SWEEP_HEIGHT.end() as f64);
        let height = (h0 + next() * (h1 - h0)).round() as u32;
        let aspect = SWEEP_ASPECT.0 + next() * (SWEEP_ASPECT.1 - SWEEP_ASPECT.0);
        let width = (height as f64 * aspect).round() as u32;
        Viewport::new(
            width.clamp(*SWEEP_WIDTH.start(), *SWEEP_WIDTH.end()),
            height,
        )
    });
    corners.into_iter().chain(random).take(count).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-12;

    /// The sweep stays inside its range, has its corners, and is the same
    /// for the same seed.
    #[test]
    fn the_sweep_covers_its_range_and_repeats() {
        let a = sweep(200, 7);
        assert_eq!(a, sweep(200, 7));
        assert_ne!(a, sweep(200, 8));
        assert_eq!(a[0].size(), (320, 180));
        assert_eq!(a[1].size(), (7680, 2160));
        for v in &a {
            assert!(SWEEP_WIDTH.contains(&v.width_px), "{v:?}");
            assert!(SWEEP_HEIGHT.contains(&v.height_px), "{v:?}");
            assert_eq!(v.fov_y, FOV_Y);
        }
        let wide = a.iter().filter(|v| v.aspect() > 3.0).count();
        let square = a.iter().filter(|v| v.aspect() < 1.3).count();
        assert!(wide > 10 && square > 10, "{wide} wide, {square} square");
    }

    /// The renderer's 60 degrees, written as it was before this type: the
    /// projection must not move by a bit (every golden is drawn through it).
    #[test]
    fn the_field_of_view_is_the_renderers_sixty_degrees_to_the_bit() {
        assert_eq!((FOV_Y as f32).to_bits(), 60f32.to_radians().to_bits());
    }

    /// Hor+: the vertical field of view stays, the horizontal one follows
    /// the aspect -- 60 degrees on a square screen, about 91.5 at 16:9 and
    /// 128 at 32:9 -- and both are what the projection draws.
    #[test]
    fn the_horizontal_field_of_view_follows_the_aspect() {
        let square = Viewport::new(1000, 1000);
        assert!((square.fov_x() - FOV_Y).abs() < EPS);
        let wide = Viewport::new(1600, 900);
        assert!((wide.fov_x().to_degrees() - 91.4928).abs() < 1e-3);
        let ultra = Viewport::new(3200, 900);
        assert!((ultra.fov_x().to_degrees() - 128.0549).abs() < 1e-3);
        // The projection's own edges: a point at half the horizontal field
        // of view off the axis lands on the frame's right edge.
        for v in [square, wide, ultra, Viewport::new(320, 180)] {
            let half = v.fov_x() * 0.5;
            let p =
                v.projection() * glam::Vec4::new(half.sin() as f32, 0.0, -half.cos() as f32, 1.0);
            assert!((p.x / p.w - 1.0).abs() < 1e-5, "{v:?}: x {}", p.x / p.w);
            let up = v.fov_y * 0.5;
            let q = v.projection() * glam::Vec4::new(0.0, up.sin() as f32, -up.cos() as f32, 1.0);
            assert!((q.y / q.w - 1.0).abs() < 1e-5, "{v:?}: y {}", q.y / q.w);
        }
    }

    /// The angles of a pixel: rows and columns on average, and the one that
    /// holds everywhere -- never more than either average, and never more
    /// than a pixel at the centre (`1 / focal_px`).
    #[test]
    fn a_pixel_anywhere_is_no_wider_than_a_pixel_on_average_or_at_the_centre() {
        let mut s = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        for _ in 0..256 {
            let v = Viewport::new(320 + (next() % 7361) as u32, 180 + (next() % 1981) as u32);
            let anywhere = v.rad_per_px_anywhere();
            assert!(anywhere > 0.0 && anywhere.is_finite(), "{v:?}");
            assert!(anywhere <= v.rad_per_px_y() + EPS, "{v:?}");
            assert!(anywhere <= v.rad_per_px_x() + EPS, "{v:?}");
            assert!(anywhere <= 1.0 / v.focal_px() + EPS, "{v:?}");
            // The rows at the centre are the widest: the perspective packs
            // the rows' angles tighter towards the top and the bottom.
            assert!(1.0 / v.focal_px() >= v.rad_per_px_y() - EPS, "{v:?}");
        }
    }

    /// The pixel anywhere, against the projection itself: a feature of the
    /// angle [`Viewport::rad_per_px_anywhere`] at the frame's corner -- the
    /// worst place -- spans one pixel there, and at the centre less.
    #[test]
    fn a_feature_of_the_angle_spans_one_pixel_at_the_corner() {
        for v in [
            Viewport::new(1920, 1080),
            Viewport::new(3840, 1080),
            Viewport::new(1000, 1000),
            Viewport::new(640, 360),
        ] {
            let d = 1000.0f64;
            let a = v.rad_per_px_anywhere();
            // Ten pixels' worth across, centred on the corner's direction,
            // parallel to the image plane: its two ends' columns.
            let corner = v.widest_angle();
            let (tx, ty) = ((v.fov_y * 0.5).tan() * v.aspect(), (v.fov_y * 0.5).tan());
            let dir = glam::DVec3::new(tx, ty, -1.0).normalize();
            assert!((dir.angle_between(glam::DVec3::NEG_Z) - corner).abs() < 1e-9);
            let centre = dir * d;
            let half = 5.0 * a * d;
            let to_px = |p: glam::DVec3| p.x / -p.z * v.focal_px();
            let span =
                to_px(centre + glam::DVec3::X * half) - to_px(centre - glam::DVec3::X * half);
            assert!((span - 10.0).abs() < 1e-3, "{v:?}: {span} px at the corner");
            let on_axis = (half * 2.0) / d * v.focal_px();
            assert!(on_axis < 10.0, "{v:?}: {on_axis} px at the centre");
        }
    }

    /// **What pixels anywhere bound, and what not** (the review of #468):
    /// at the side of the frame, level with the eye, a height there -- a
    /// vertical feature, parallel to a level camera's image plane -- is
    /// within the bound; a square ground quad there is `1 + tan` of the
    /// side's angle times as wide as its edge parallel to the image plane:
    /// 2.03 on 16:9, 3.05 on 32:9, over the bound -- 1.88 and 2.96 times it,
    /// so 32:9's sides 1.57 times 16:9's. Measured through the projection.
    /// And the screens' pixels against the gate's, as the far terrain and
    /// its trees restate them (`docs/PHASE3_ARCHITECTURE.md` §11): a square
    /// screen's 1.197 times as coarse, a 32:9 one's 1.52 times as fine.
    #[test]
    fn pixels_anywhere_bound_heights_not_a_ground_quads_width() {
        let mut over = Vec::new();
        for (v, stretch) in [
            (Viewport::new(1920, 1080), 2.03),
            (Viewport::new(3840, 1080), 3.05),
        ] {
            let (d, s) = (1000.0f64, 0.01f64);
            let side = v.fov_x() * 0.5;
            let (x0, z0) = (d * side.sin(), d * side.cos());
            let to_px = |x: f64, z: f64| x / z * v.focal_px();
            let bound = s / d / v.rad_per_px_anywhere();
            // A height of `s` there: rows `s * focal / z0`.
            let height = s * v.focal_px() / z0;
            assert!(
                height <= bound,
                "{v:?}: a height of {height} px over {bound}"
            );
            // The square quad from there, `s` along x and `s` deeper.
            let edge = to_px(x0 + s, z0) - to_px(x0, z0);
            let quad = to_px(x0 + s, z0) - to_px(x0, z0 + s);
            let ratio = quad / edge;
            assert!((ratio - (1.0 + side.tan())).abs() < 1e-3, "{v:?}: {ratio}");
            assert!((ratio - stretch).abs() < 5e-3, "{v:?}: {ratio:.4}");
            assert!(quad > bound, "{v:?}: the quad's width is within the bound");
            over.push(quad / bound);
        }
        assert!((over[0] - 1.88).abs() < 5e-3, "16:9: {:.4}", over[0]);
        assert!((over[1] - 2.96).abs() < 5e-3, "32:9: {:.4}", over[1]);
        assert!((over[1] / over[0] - 1.575).abs() < 1e-3);
        let gate = Viewport::new(1920, 1080).rad_per_px_anywhere();
        let square = Viewport::new(1080, 1080).rad_per_px_anywhere() / gate;
        let wide = gate / Viewport::new(3840, 1080).rad_per_px_anywhere();
        assert!(
            (square - 1.197).abs() < 5e-4,
            "a square screen: {square:.4}"
        );
        assert!((wide - 1.525).abs() < 1e-3, "a 32:9 screen: {wide:.4}");
    }

    /// A minimised window is one pixel, not a division by zero.
    #[test]
    fn a_window_of_no_size_is_a_pixel() {
        let v = Viewport::new(0, 0);
        assert_eq!(v.size(), (1, 1));
        assert!(v.rad_per_px_y().is_finite() && v.rad_per_px_anywhere().is_finite());
    }
}
