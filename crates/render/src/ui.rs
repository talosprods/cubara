//! **The UI's scale** (issue #394: the inventory and furnace screens fit any
//! screen). GPU-free, like `panel.rs`, so what a screen looks like at a size
//! is a pure function a test can sweep.
//!
//! **Design pixels**: every size in `panel.rs` is written as it was drawn
//! before this module, in physical pixels at the **reference scale** of two
//! physical pixels per font pixel ([`REFERENCE`]). A [`UiScale`] of `s` draws
//! a design pixel as `s / 2` physical ones, the font at `s` pixels per font
//! pixel.
//!
//! **What decides the scale: only that the screen fits.** At the reference
//! scale it is today's, pixel for pixel, on every screen it fits on (the
//! goldens' 960 x 540 among them); on a smaller one it is drawn at the
//! largest scale that fits, down to one pixel per font pixel, the font's own
//! size and the legibility floor. How large the UI is on a big screen is the
//! owner's call and not decided here.

/// Physical pixels per font pixel at which every size is written.
pub const REFERENCE: u32 = 2;

/// Physical pixels per font pixel: at least one -- below that a font pixel is
/// not drawn whole, and eight-pixel glyphs (the font's own size) are the
/// legibility floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiScale(u32);

impl UiScale {
    /// Today's look.
    pub const REFERENCE: Self = Self(REFERENCE);

    /// `s` physical pixels per font pixel, at least one.
    pub fn new(s: u32) -> Self {
        Self(s.max(1))
    }

    /// Physical pixels per font pixel.
    pub fn get(self) -> u32 {
        self.0
    }

    /// `d` design pixels in physical pixels, whole: `d` itself at the
    /// reference scale, half of it (rounded down) at one.
    pub fn px(self, d: f32) -> f32 {
        (d * self.0 as f32 / REFERENCE as f32).floor()
    }

    /// A text scale written at the reference (`at_reference` physical pixels
    /// per font pixel there), at this scale -- never below one.
    pub fn text(self, at_reference: f32) -> f32 {
        (at_reference * self.0 as f32 / REFERENCE as f32).max(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At the reference scale every design size is itself, to the pixel
    /// (nothing moves where the screen fits); at one it halves, rounded
    /// down, and text never goes below one.
    #[test]
    fn design_pixels_are_themselves_at_the_reference() {
        for d in [1.0, 2.0, 5.0, 6.0, 14.0, 40.0, 1.5] {
            assert_eq!(UiScale::REFERENCE.px(d), d.floor());
        }
        assert_eq!(UiScale::REFERENCE.text(1.5), 1.5);
        assert_eq!(UiScale::REFERENCE.text(2.0), 2.0);
        assert_eq!(UiScale::new(1).px(40.0), 20.0);
        assert_eq!(UiScale::new(1).px(5.0), 2.0);
        assert_eq!(UiScale::new(1).text(1.5), 1.0);
        assert_eq!(UiScale::new(0).get(), 1);
    }
}
