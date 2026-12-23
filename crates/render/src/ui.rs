//! **The HUD's sizes on any screen** (issue #394 decision 5: the HUD fits
//! and stays legible from 320 x 180 up; the handover design study
//! `design-ui-scale.md` §1, its units). GPU-free, like `panel.rs`, so what
//! the HUD looks like on a screen is a pure function a test can sweep.
//!
//! **Design pixels**: every HUD size below is written as it was drawn before
//! this module, in physical pixels at the **reference scale** of two
//! physical pixels per font pixel ([`REFERENCE`]). A [`UiScale`] of `s`
//! draws a design pixel as `s / 2` physical ones, the font at `s` pixels per
//! font pixel.
//!
//! **What decides the scale here: only that the HUD fits.** At the
//! reference scale it is today's HUD, on every screen it fits on (the
//! goldens' 960 x 540 among them, pixel for pixel); on a screen too small
//! for it -- the hotbar alone is 470 pixels wide -- it is drawn at the
//! largest scale that fits, down to one pixel per font pixel, the font's
//! own size and the legibility floor. Growing the HUD on large or dense
//! screens is the design study's other half (by rows and by the system's
//! scale factor), and how large the UI is, is the owner's call (its §6):
//! not decided here.

/// Physical pixels per font pixel at which every HUD size is written.
pub const REFERENCE: u32 = 2;

/// The HUD's sizes in design pixels: what `scene.rs` drew with before issue
/// #394, in one place, so the hotbar and the hearts cannot drift apart
/// (they did: the hearts kept their own copy of the hotbar's width).
pub mod design {
    /// A hotbar slot's side, the gap between slots, the frame round each
    /// and the margin under the hotbar.
    pub const SLOT: f32 = 48.0;
    pub const GAP: f32 = 4.0;
    pub const BORDER: f32 = 3.0;
    pub const MARGIN: f32 = 16.0;
    /// How far an item's swatch sits inside its slot.
    pub const ITEM_PAD: f32 = 8.0;
    /// A heart's side, the gap between hearts, and how far the row of them
    /// stands above the hotbar.
    pub const HEART: f32 = 18.0;
    pub const HEART_GAP: f32 = 3.0;
    pub const HEART_LIFT: f32 = 10.0;
    /// The crosshair's arm and line.
    pub const ARM: f32 = 9.0;
    pub const THICK: f32 = 2.0;
    /// The overlay's text: where it starts, how far its shadow falls, and
    /// its scale (font pixels to physical pixels at the reference).
    pub const OVERLAY_AT: f32 = 8.0;
    pub const SHADOW: f32 = 2.0;
    pub const OVERLAY_TEXT: f32 = 2.0;
    /// A stack count's text scale, and how far it sits in from the slot's
    /// corner.
    pub const COUNT_TEXT: f32 = 1.5;
    pub const COUNT_INSET: f32 = 2.0;
}

/// The hotbar's slots: what the hearts line up with whatever the hotbar
/// shows (the game's has nine).
pub const HOTBAR_SLOTS: usize = 9;

/// The hearts in a full row, the most the game shows: ten.
pub const HEARTS: usize = 10;

/// The bubbles a full breath shows (issue #343): ten, as there are hearts.
/// A bubble is a heart's size and a heart's gap from the next.
pub const BUBBLES: usize = 10;

/// Physical pixels per font pixel: at least one -- below that a font pixel
/// is not drawn whole, and eight-pixel glyphs (the font's own size) are the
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

    /// A text scale written at the reference (`at_reference` physical
    /// pixels per font pixel there), at this scale -- never below one.
    pub fn text(self, at_reference: f32) -> f32 {
        (at_reference * self.0 as f32 / REFERENCE as f32).max(1.0)
    }
}

/// The HUD laid out on one screen: the hotbar's slots, the hearts' row and
/// the crosshair, at one [`UiScale`]. What `SceneRenderer`'s HUD draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudLayout {
    pub scale: UiScale,
    /// The screen, in physical pixels.
    pub width: f32,
    pub height: f32,
    /// The hotbar: how many slots, each `slot` square with `gap` between and
    /// a frame of `border` round each, its first slot's top-left corner.
    pub slots: usize,
    pub slot: f32,
    pub gap: f32,
    pub border: f32,
    pub item_pad: f32,
    pub hotbar_x: f32,
    pub hotbar_y: f32,
    /// The hearts: each `heart` square, `heart_gap` apart, the first's
    /// top-left corner -- lined up with a hotbar of [`HOTBAR_SLOTS`].
    pub heart: f32,
    pub heart_gap: f32,
    pub hearts_x: f32,
    pub hearts_y: f32,
    /// The breath's bubbles (issue #343): the row's **right** edge, lined up
    /// with the right edge of a hotbar of [`HOTBAR_SLOTS`] as the hearts are
    /// with its left, and its top, which is the hearts'. Each bubble is a
    /// `heart` square, `heart_gap` from the next, counted leftward.
    pub bubbles_right: f32,
    pub bubbles_y: f32,
    /// The crosshair: its centre, arm and line, on whole pixels.
    pub centre: (f32, f32),
    pub arm: f32,
    pub thick: f32,
}

impl HudLayout {
    /// The HUD of a hotbar of `slots` on a `width` x `height` screen at
    /// `scale`.
    pub fn at(width: u32, height: u32, slots: usize, scale: UiScale) -> Self {
        use design::*;
        let (w, h) = (width as f32, height as f32);
        let row = |n: usize, side: f32, gap: f32| n as f32 * side + (n as f32 - 1.0).max(0.0) * gap;
        let (slot, gap) = (scale.px(SLOT), scale.px(GAP));
        let margin = scale.px(MARGIN);
        let heart = scale.px(HEART);
        Self {
            scale,
            width: w,
            height: h,
            slots,
            slot,
            gap,
            border: scale.px(BORDER),
            item_pad: scale.px(ITEM_PAD),
            hotbar_x: (w - row(slots, slot, gap)) * 0.5,
            hotbar_y: h - slot - margin,
            heart,
            heart_gap: scale.px(HEART_GAP),
            hearts_x: (w - row(HOTBAR_SLOTS, slot, gap)) * 0.5,
            hearts_y: h - slot - margin - heart - scale.px(HEART_LIFT),
            bubbles_right: (w + row(HOTBAR_SLOTS, slot, gap)) * 0.5,
            bubbles_y: h - slot - margin - heart - scale.px(HEART_LIFT),
            centre: ((w * 0.5).floor(), (h * 0.5).floor()),
            arm: scale.px(ARM),
            thick: scale.px(THICK).max(1.0),
        }
    }

    /// **The HUD on this screen**: at the reference scale where it fits,
    /// else at the largest scale that does, else at one.
    pub fn of(width: u32, height: u32, slots: usize) -> Self {
        (1..=REFERENCE)
            .rev()
            .map(|s| Self::at(width, height, slots, UiScale::new(s)))
            .find(Self::fits)
            .unwrap_or_else(|| Self::at(width, height, slots, UiScale::new(1)))
    }

    /// The left edge of slot `i`.
    pub fn slot_x(&self, i: usize) -> f32 {
        self.hotbar_x + i as f32 * (self.slot + self.gap)
    }

    /// Whether everything lies on the screen: the hotbar with its frames,
    /// the hearts' row (ten, the most the game shows, with their one-pixel
    /// rim), the bubbles' row beside it and the crosshair -- the hearts and
    /// the bubbles above the hotbar's frames, and not on each other.
    pub fn fits(&self) -> bool {
        let inside_x = |lo: f32, hi: f32| lo >= 0.0 && hi <= self.width;
        let inside_y = |lo: f32, hi: f32| lo >= 0.0 && hi <= self.height;
        let hotbar_w =
            self.slots as f32 * self.slot + (self.slots as f32 - 1.0).max(0.0) * self.gap;
        let hotbar = self.slots == 0
            || (inside_x(
                self.hotbar_x - self.border,
                self.hotbar_x + hotbar_w + self.border,
            ) && inside_y(
                self.hotbar_y - self.border,
                self.hotbar_y + self.slot + self.border,
            ));
        let hearts_w = HEARTS as f32 * self.heart + (HEARTS as f32 - 1.0) * self.heart_gap;
        let hearts = inside_x(self.hearts_x - 1.0, self.hearts_x + hearts_w + 1.0)
            && inside_y(self.hearts_y - 1.0, self.hearts_y + self.heart + 1.0)
            && (self.slots == 0 || self.hearts_y + self.heart + 1.0 <= self.hotbar_y - self.border);
        let bubbles_w = BUBBLES as f32 * self.heart + (BUBBLES as f32 - 1.0) * self.heart_gap;
        let bubbles_x = self.bubbles_right - bubbles_w;
        let bubbles = inside_x(bubbles_x - 1.0, self.bubbles_right + 1.0)
            && inside_y(self.bubbles_y - 1.0, self.bubbles_y + self.heart + 1.0)
            && (self.slots == 0
                || self.bubbles_y + self.heart + 1.0 <= self.hotbar_y - self.border)
            // Clear of the hearts' rim, with their own.
            && bubbles_x - 1.0 >= self.hearts_x + hearts_w + 1.0;
        let (cx, cy) = self.centre;
        let crosshair = inside_x(cx - self.arm - 1.0, cx + self.arm + 1.0)
            && inside_y(cy - self.arm - 1.0, cy + self.arm + 1.0);
        hotbar && hearts && bubbles && crosshair
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// **`count` seeded screens, `(width, height)`**: a height in
    /// 180..=2160 and an aspect from square to 32:9, each uniform, the width
    /// clamped to 320..=7680 -- and the first two the corners (the smallest
    /// screen, the widest tallest one), so every run has them. The same
    /// `seed` gives the same screens; a failing test prints both. Ranges
    /// chosen, not derived (the issue's "from 360p to a 4K super-ultrawide",
    /// widened a notch each way).
    pub(crate) fn sweep(count: usize, seed: u64) -> Vec<(u32, u32)> {
        let mut s = seed | 1;
        let mut next = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        let random = std::iter::repeat_with(move || {
            let height = (180.0 + next() * (2160.0 - 180.0)).round() as u32;
            let aspect = 1.0 + next() * (32.0 / 9.0 - 1.0);
            let width = (height as f64 * aspect).round() as u32;
            (width.clamp(320, 7680), height)
        });
        [(320, 180), (7680, 2160)]
            .into_iter()
            .chain(random)
            .take(count)
            .collect()
    }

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

    /// **At the reference scale the layout is the HUD as it was drawn**,
    /// number for number -- the goldens' 960 x 540 among the screens it fits:
    /// nothing changes where the HUD fitted before.
    #[test]
    fn the_reference_layout_is_todays_hud() {
        for (w, h) in [(960, 540), (1920, 1080), (640, 360), (3840, 1080)] {
            let l = HudLayout::of(w, h, 9);
            assert_eq!(l.scale, UiScale::REFERENCE, "{w}x{h}");
            let (w, h) = (w as f32, h as f32);
            assert_eq!((l.slot, l.gap, l.border, l.item_pad), (48.0, 4.0, 3.0, 8.0));
            assert_eq!(l.hotbar_x, (w - (9.0 * 48.0 + 8.0 * 4.0)) * 0.5);
            assert_eq!(l.hotbar_y, h - 48.0 - 16.0);
            assert_eq!((l.heart, l.heart_gap), (18.0, 3.0));
            assert_eq!(l.hearts_x, (w - (9.0 * 48.0 + 8.0 * 4.0)) * 0.5);
            assert_eq!(l.hearts_y, h - 48.0 - 16.0 - 18.0 - 10.0);
            assert_eq!(l.bubbles_right, (w + (9.0 * 48.0 + 8.0 * 4.0)) * 0.5);
            assert_eq!(l.bubbles_y, l.hearts_y);
            assert_eq!(l.centre, ((w * 0.5).floor(), (h * 0.5).floor()));
            assert_eq!((l.arm, l.thick), (9.0, 2.0));
            assert_eq!(l.scale.text(design::OVERLAY_TEXT), 2.0);
            assert_eq!(l.scale.text(design::COUNT_TEXT), 1.5);
        }
    }

    /// **The HUD fits and stays legible on any screen** (issue #394
    /// decision 3, Done-when (c)): over the seeded sweep of screens, 320 x
    /// 180 to 7680 x 2160, the hotbar, the hearts and the crosshair lie on
    /// the screen, and no text is drawn under one physical pixel per font
    /// pixel.
    ///
    /// **And it fails with the sizes fixed** -- the positive control: today's
    /// HUD at its one size does not fit the sweep's smallest screen.
    #[test]
    fn the_hud_fits_and_stays_legible_on_any_screen() {
        let seed = 0x394D;
        for (i, v) in sweep(256, seed).into_iter().enumerate() {
            let l = HudLayout::of(v.0, v.1, HOTBAR_SLOTS);
            assert!(l.fits(), "seed {seed:#x}, screen {i} {v:?}: {l:?}");
            assert!(l.scale.get() >= 1);
            for text in [design::OVERLAY_TEXT, design::COUNT_TEXT] {
                assert!(l.scale.text(text) >= 1.0, "{v:?}");
            }
        }
        let small = sweep(1, seed)[0];
        let fixed = HudLayout::at(small.0, small.1, HOTBAR_SLOTS, UiScale::REFERENCE);
        assert!(
            !fixed.fits(),
            "today's fixed HUD fits {small:?}: the sweep cannot tell"
        );
        assert_eq!(HudLayout::of(small.0, small.1, 9).scale, UiScale::new(1));
    }

    /// The hearts line up with the hotbar's left edge at every scale.
    #[test]
    fn the_hearts_line_up_with_the_hotbar() {
        for s in 1..=REFERENCE {
            let l = HudLayout::at(800, 600, HOTBAR_SLOTS, UiScale::new(s));
            assert_eq!(l.hearts_x, l.hotbar_x, "scale {s}");
        }
    }

    /// The bubbles (issue #343) end at the hotbar's right edge at every
    /// scale, level with the hearts and clear of them: ten of each fit side
    /// by side over a hotbar of nine.
    #[test]
    fn the_bubbles_end_at_the_hotbars_right_edge_clear_of_the_hearts() {
        for s in 1..=REFERENCE {
            let l = HudLayout::at(800, 600, HOTBAR_SLOTS, UiScale::new(s));
            let hotbar_right = l.slot_x(HOTBAR_SLOTS - 1) + l.slot;
            assert_eq!(l.bubbles_right, hotbar_right, "scale {s}");
            assert_eq!(l.bubbles_y, l.hearts_y, "scale {s}");
            let row = |n: usize| n as f32 * l.heart + (n as f32 - 1.0) * l.heart_gap;
            assert!(
                l.bubbles_right - row(BUBBLES) - 1.0 >= l.hearts_x + row(HEARTS) + 1.0,
                "scale {s}: the bubbles reach into the hearts"
            );
            assert!(l.fits(), "scale {s}");
        }
    }
}
