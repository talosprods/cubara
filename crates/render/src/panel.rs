//! The inventory screen's geometry.
//!
//! **One layout, two consumers.** [`InventoryPanel::layout`] is a pure function
//! that both the drawing code and [`hit`](InventoryPanel::hit) read. If those
//! two each computed their own rectangles they would drift, and the symptom —
//! clicking one slot and affecting another — is miserable to diagnose and
//! trivially avoided. It also makes hit-testing a pure function a unit test can
//! check with no GPU: *a click at these pixels is that slot*.
//!
//! Nothing here knows what an item or an inventory is. [`PanelSlotKind`] is
//! render-local; `cubara-render` cannot depend on `cubara-sim` (Rule 3,
//! dependencies point one way) and has no business knowing what a `SlotRef` is.
//! The app maps one to the other.

/// Which group a slot belongs to. Deliberately not `cubara_sim::SlotRef` — see
/// the module docs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanelSlotKind {
    Inventory,
    Grid,
    Result,
    /// A furnace's fuel slot. Distinct from [`Grid`](Self::Grid) because a
    /// furnace's two inputs are not interchangeable -- putting a log where the
    /// ore goes should not smelt it.
    Fuel,
    /// One of a chest's 27 places, three rows of nine above the bag.
    Chest,
}

/// One slot's place on screen, in pixels from the top-left.
#[derive(Clone, Copy, Debug)]
pub struct PanelSlot {
    pub kind: PanelSlotKind,
    pub index: usize,
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

impl PanelSlot {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.size && y < self.y + self.size
    }
}

/// Slot edge length, in design pixels (`crate::ui`: physical pixels at the
/// reference scale). Fixed rather than a fraction of the viewport, like the
/// hotbar (#145): the same size on every screen it fits on; on a screen too
/// small for the panel it is drawn at the largest scale that fits (issue
/// #394, [`InventoryPanel::layout`]).
pub const SLOT: f32 = 40.0;
/// Gap between slots. A real gap, not a border: a click landing in it hits
/// nothing, which is better than silently rounding to the nearest slot.
pub const GAP: f32 = 4.0;
/// Inventory columns. The hotbar is the *last* row of the same 36 slots.
pub const COLS: usize = 9;
/// How many of the 36 are the hotbar row.
pub const HOTBAR: usize = 9;
/// Total inventory slots the panel shows.
pub const SLOTS: usize = 36;
/// The places of a chest (`cubara_world::CHEST_PLACES`; this crate does not
/// depend on the world, and a test in the app holds the two together).
pub const CHEST_PLACES: usize = 27;

/// The panel's margin round its contents, in design pixels.
const PAD: f32 = 16.0;

/// The furnace gauges' bar width, and their gaps to the fuel slot and to the
/// input column and the output, in design pixels: today's look at the
/// reference scale (issue #394: at the panel's own scale, so they stay on
/// it).
const GAUGE_BAR: f32 = 6.0;
const FLAME_GAP: f32 = 4.0;
const ARROW_GAP: f32 = 6.0;

/// The tooltip's text scale, its padding, and how far it sits right of and
/// above the cursor, in design pixels: today's look at the reference scale.
const TOOLTIP_TEXT: f32 = 2.0;
const TOOLTIP_PAD: f32 = 5.0;
const TOOLTIP_RIGHT: f32 = 14.0;
const TOOLTIP_ABOVE: f32 = 6.0;

/// A rectangle in physical pixels: `x`, `y`, width, height.
pub type Rect = [f32; 4];

/// **A furnace's two gauges** (the flame meter and the smelting arrow), in
/// physical pixels at the panel's scale ([`InventoryPanel::furnace_gauges`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FurnaceGaugeRects {
    /// The flame meter's track, left of the fuel slot; it drains downward.
    pub flame: Rect,
    /// The arrow's track, from the input column to the output slot; it
    /// fills to the right.
    pub arrow: Rect,
}

/// **An item's name beside the cursor**, in physical pixels: its box and its
/// text's place and scale ([`InventoryPanel::tooltip`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TooltipBox {
    pub rect: Rect,
    /// Where the text starts, and its scale (physical pixels per font
    /// pixel).
    pub text_at: (f32, f32),
    pub text_scale: f32,
}

/// Every slot's rectangle, for one window size and grid width.
#[derive(Clone, Debug)]
pub struct InventoryPanel {
    slots: Vec<PanelSlot>,
    /// The panel's own background rectangle.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// The scale it is laid out at: the reference wherever it fits.
    pub scale: crate::ui::UiScale,
}

impl InventoryPanel {
    /// Lay the panel out centred in a `width` x `height` window.
    ///
    /// `grid_width` is 2 for the inventory's own grid and 3 at a bench; the
    /// panel grows to fit it rather than the grid being squeezed into a fixed
    /// box, so a bench looks like a bigger version of the same screen.
    ///
    /// At the reference scale -- today's sizes -- wherever the panel fits;
    /// on a screen too small for it, at the largest scale that does, down to
    /// half (issue #394: the menus fit and stay legible on any screen). The
    /// one layout both the drawing and [`hit`](Self::hit) read, so a click
    /// lands on the slot drawn at any scale.
    pub fn layout(width: u32, height: u32, grid_width: usize) -> Self {
        (1..=crate::ui::REFERENCE)
            .rev()
            .map(|s| Self::layout_at(width, height, grid_width, crate::ui::UiScale::new(s)))
            .find(|p| p.fits(width, height))
            .unwrap_or_else(|| {
                Self::layout_at(width, height, grid_width, crate::ui::UiScale::new(1))
            })
    }

    /// Whether the panel lies on a `width` x `height` screen.
    pub fn fits(&self, width: u32, height: u32) -> bool {
        self.x >= 0.0
            && self.y >= 0.0
            && self.x + self.width <= width as f32
            && self.y + self.height <= height as f32
    }

    /// A slot's edge, in physical pixels at this panel's scale.
    pub fn slot_size(&self) -> f32 {
        self.scale.px(SLOT)
    }

    /// [`layout`](Self::layout) at `scale`.
    fn layout_at(width: u32, height: u32, grid_width: usize, scale: crate::ui::UiScale) -> Self {
        let grid_width = grid_width.clamp(1, 3);
        let (slot, gap, pad) = (scale.px(SLOT), scale.px(GAP), scale.px(PAD));
        let step = slot + gap;

        // Rows: the crafting area on top, then 3 rows of main inventory, then a
        // gap, then the hotbar row.
        let inv_rows = (SLOTS - HOTBAR) / COLS;
        let craft_h = grid_width as f32 * step - gap;
        let inv_h = inv_rows as f32 * step - gap;
        let content_w = COLS as f32 * step - gap;
        let content_h = craft_h + pad + inv_h + pad + slot;

        let px = (width as f32 - content_w - pad * 2.0) * 0.5;
        let py = (height as f32 - content_h - pad * 2.0) * 0.5;
        let ox = px + pad;
        let oy = py + pad;

        let mut slots = Vec::with_capacity(SLOTS + grid_width * grid_width + 1);

        // Crafting grid, top-left of the panel.
        for row in 0..grid_width {
            for col in 0..grid_width {
                slots.push(PanelSlot {
                    kind: PanelSlotKind::Grid,
                    // Indexed against the sim's fixed 3x3 storage, not against
                    // `grid_width` -- so cell (1,1) is index 4 whether or not a
                    // bench is open, and the app never has to re-map.
                    index: row * 3 + col,
                    x: ox + col as f32 * step,
                    y: oy + row as f32 * step,
                    size: slot,
                });
            }
        }

        // Result, to the right of the grid and vertically centred against it.
        slots.push(PanelSlot {
            kind: PanelSlotKind::Result,
            index: 0,
            x: ox + (grid_width as f32 + 0.5) * step,
            y: oy + (craft_h - slot) * 0.5,
            size: slot,
        });

        // Main inventory, then the hotbar row below a deliberate gap: the gap is
        // what tells the player those nine are the ones the number keys reach.
        let inv_y = oy + craft_h + pad;
        for i in 0..SLOTS - HOTBAR {
            let (row, col) = (i / COLS, i % COLS);
            slots.push(PanelSlot {
                kind: PanelSlotKind::Inventory,
                // Slots 0..9 are the hotbar in the sim, so the main inventory
                // starts at 9 -- the screen shows them in the opposite order to
                // their indices, which is exactly why this mapping lives here
                // and not at the call site.
                index: i + HOTBAR,
                x: ox + col as f32 * step,
                y: inv_y + row as f32 * step,
                size: slot,
            });
        }
        let hotbar_y = inv_y + inv_h + pad;
        for i in 0..HOTBAR {
            slots.push(PanelSlot {
                kind: PanelSlotKind::Inventory,
                index: i,
                x: ox + i as f32 * step,
                y: hotbar_y,
                size: slot,
            });
        }

        Self {
            slots,
            x: px,
            y: py,
            width: content_w + pad * 2.0,
            height: content_h + pad * 2.0,
            scale,
        }
    }

    /// A furnace screen: input above fuel on the left, output on the right,
    /// with the same inventory and hotbar below.
    ///
    /// Built from [`layout`](Self::layout)'s 1-wide form rather than as a
    /// second layout routine, so the inventory half -- which is most of the
    /// panel, and all of the fiddly index mapping -- has exactly one
    /// implementation (Rule 5). Only the three furnace slots are positioned
    /// here; `Grid(0)` is reused as the input slot, since a furnace input *is*
    /// a one-cell grid as far as the click router is concerned.
    pub fn layout_furnace(width: u32, height: u32) -> Self {
        // Built on the **2-wide** form, not the 1-wide one: the furnace stacks
        // input above fuel, so it needs two rows of vertical space in the
        // crafting area. A 1-wide base reserves one, and the fuel slot would
        // then overlap the first row of the inventory below it.
        let mut panel = Self::layout(width, height, 2);
        let scale = panel.scale;
        let step = scale.px(SLOT) + scale.px(GAP);
        let ox = panel.x + scale.px(PAD);
        let oy = panel.y + scale.px(PAD);

        // Keep only grid cell 0 as the input; the other three cells of the 2x2
        // base have no meaning here.
        panel
            .slots
            .retain(|s| s.kind != PanelSlotKind::Grid || s.index == 0);

        // Output to the right, vertically centred against the input/fuel pair.
        for slot in &mut panel.slots {
            if slot.kind == PanelSlotKind::Result {
                slot.x = ox + 2.0 * step;
                slot.y = oy + step * 0.5;
            }
        }

        // Fuel directly below the input -- the arrangement the genre uses, and
        // so the one a player will guess at. Its bottom edge lands exactly on
        // the base layout's crafting-area height, so nothing below moves.
        panel.slots.push(PanelSlot {
            kind: PanelSlotKind::Fuel,
            index: 0,
            x: ox,
            y: oy + step,
            size: scale.px(SLOT),
        });
        panel
    }

    /// A chest screen: its 27 places in three rows of nine, row by row from
    /// the top left, with the same inventory and hotbar below.
    ///
    /// Built from the 3-wide crafting layout, whose area is already three rows
    /// high and (as the bag below it) nine columns wide, so the bag keeps its
    /// one implementation (Rule 5) and only the upper part is re-labelled: the
    /// grid and result slots go, 27 [`PanelSlotKind::Chest`] slots take their
    /// place, indexed as the places of the chest are.
    pub fn layout_chest(width: u32, height: u32) -> Self {
        let mut panel = Self::layout(width, height, 3);
        let scale = panel.scale;
        let (slot, step) = (scale.px(SLOT), scale.px(SLOT) + scale.px(GAP));
        let ox = panel.x + scale.px(PAD);
        let oy = panel.y + scale.px(PAD);
        panel
            .slots
            .retain(|s| !matches!(s.kind, PanelSlotKind::Grid | PanelSlotKind::Result));
        for i in 0..CHEST_PLACES {
            panel.slots.push(PanelSlot {
                kind: PanelSlotKind::Chest,
                index: i,
                x: ox + (i % COLS) as f32 * step,
                y: oy + (i / COLS) as f32 * step,
                size: slot,
            });
        }
        panel
    }

    pub fn slots(&self) -> &[PanelSlot] {
        &self.slots
    }

    /// **The furnace's gauges, placed from its slots at the panel's scale**
    /// (issue #394; the review of #468): today's sizes at the reference
    /// scale, and on a screen that takes the panel smaller, as much
    /// smaller -- in fixed pixels the flame meter stood 2 px left of a
    /// panel at scale 1, off a screen it exactly fits. `None` without a
    /// fuel and an output slot (not a furnace).
    pub fn furnace_gauges(&self) -> Option<FurnaceGaugeRects> {
        let find = |kind| self.slots.iter().find(|s| s.kind == kind).copied();
        let (fuel, output) = (find(PanelSlotKind::Fuel)?, find(PanelSlotKind::Result)?);
        let (bar, flame_gap, arrow_gap) = (
            self.scale.px(GAUGE_BAR),
            self.scale.px(FLAME_GAP),
            self.scale.px(ARROW_GAP),
        );
        let (x0, x1) = (fuel.x + fuel.size + arrow_gap, output.x - arrow_gap);
        Some(FurnaceGaugeRects {
            flame: [fuel.x - bar - flame_gap, fuel.y, bar, fuel.size],
            arrow: [x0, output.y + output.size * 0.5 - bar * 0.5, x1 - x0, bar],
        })
    }

    /// **`label`'s tooltip at the cursor `(cx, cy)` on a screen `width`
    /// wide**, at the panel's scale (issue #394; the review of #468): a box
    /// just above and right of the cursor, kept on screen at its edges as
    /// far as it fits; today's look at the reference scale, as much smaller
    /// as the panel on a smaller screen. `glyph` is the font's glyph size in
    /// font pixels.
    pub fn tooltip(&self, label: &str, (cx, cy): (f32, f32), width: u32, glyph: f32) -> TooltipBox {
        let text_scale = self.scale.text(TOOLTIP_TEXT);
        let pad = self.scale.px(TOOLTIP_PAD);
        let glyph = glyph * text_scale;
        let w = label.chars().count() as f32 * glyph + pad * 2.0;
        let h = glyph + pad * 2.0;
        let x = (cx + self.scale.px(TOOLTIP_RIGHT))
            .min(width as f32 - w)
            .max(0.0);
        let y = (cy - h - self.scale.px(TOOLTIP_ABOVE)).max(0.0);
        TooltipBox {
            rect: [x, y, w, h],
            text_at: (x + pad, y + pad),
            text_scale,
        }
    }

    /// Which slot a point lands in, if any.
    ///
    /// Returns `None` for a click in a gap or outside the panel. Deliberately
    /// not "the nearest slot": a click that lands between two slots did not
    /// mean either of them, and guessing would move items the player did not
    /// ask to move.
    pub fn hit(&self, x: f32, y: f32) -> Option<(PanelSlotKind, usize)> {
        self.slots
            .iter()
            .find(|s| s.contains(x, y))
            .map(|s| (s.kind, s.index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::sweep;

    #[test]
    fn the_furnace_panel_has_three_slots_that_do_not_overlap_the_inventory() {
        let p = InventoryPanel::layout_furnace(1920, 1080);
        let furnace: Vec<&PanelSlot> = p
            .slots()
            .iter()
            .filter(|s| {
                matches!(
                    s.kind,
                    PanelSlotKind::Grid | PanelSlotKind::Fuel | PanelSlotKind::Result
                )
            })
            .collect();
        assert_eq!(furnace.len(), 3, "input, fuel, output -- and nothing else");

        // The bug this pins: a 1-wide base reserves one row of crafting height,
        // so the fuel slot underneath the input would sit on top of the first
        // inventory row.
        let inv_top = p
            .slots()
            .iter()
            .filter(|s| s.kind == PanelSlotKind::Inventory)
            .map(|s| s.y)
            .fold(f32::INFINITY, f32::min);
        for s in &furnace {
            assert!(
                s.y + s.size <= inv_top + 0.001,
                "{:?} at y={} overlaps the inventory at y={inv_top}",
                s.kind,
                s.y
            );
        }
    }

    #[test]
    fn the_chest_panel_is_three_rows_of_nine_above_the_bag() {
        let p = InventoryPanel::layout_chest(1920, 1080);
        let chest: Vec<&PanelSlot> = p
            .slots()
            .iter()
            .filter(|s| s.kind == PanelSlotKind::Chest)
            .collect();
        assert_eq!(chest.len(), CHEST_PLACES);
        assert!(
            !p.slots()
                .iter()
                .any(|s| matches!(s.kind, PanelSlotKind::Grid | PanelSlotKind::Result)),
            "a chest has no crafting grid"
        );
        for (i, s) in chest.iter().enumerate() {
            assert_eq!(s.index, i, "places run row by row");
            assert_eq!(p.hit(s.x + 1.0, s.y + 1.0), Some((PanelSlotKind::Chest, i)));
        }
        // Three rows of nine, and the bag below does not overlap them.
        let rows: std::collections::BTreeSet<i32> = chest.iter().map(|s| s.y as i32).collect();
        assert_eq!(rows.len(), 3);
        let inv_top = p
            .slots()
            .iter()
            .filter(|s| s.kind == PanelSlotKind::Inventory)
            .map(|s| s.y)
            .fold(f32::INFINITY, f32::min);
        assert!(chest.iter().all(|s| s.y + s.size <= inv_top + 0.001));
        // The bag is the bag's: 36 slots, as in the plain layout.
        let bag = p
            .slots()
            .iter()
            .filter(|s| s.kind == PanelSlotKind::Inventory)
            .count();
        assert_eq!(bag, SLOTS);
    }

    #[test]
    fn a_click_finds_the_furnace_fuel_slot() {
        let p = InventoryPanel::layout_furnace(1920, 1080);
        let fuel = p
            .slots()
            .iter()
            .find(|s| s.kind == PanelSlotKind::Fuel)
            .copied()
            .expect("a fuel slot");
        assert_eq!(
            p.hit(fuel.x + 1.0, fuel.y + 1.0),
            Some((PanelSlotKind::Fuel, 0))
        );
    }

    fn panel() -> InventoryPanel {
        InventoryPanel::layout(1280, 720, 2)
    }

    /// The centre of a slot, which is where a test should click.
    fn centre(s: &PanelSlot) -> (f32, f32) {
        (s.x + s.size * 0.5, s.y + s.size * 0.5)
    }

    #[test]
    fn a_click_in_a_slot_hits_that_slot() {
        // Every slot, not a sample: an off-by-one in one row would otherwise
        // pass a spot check.
        let p = panel();
        for s in p.slots() {
            let (x, y) = centre(s);
            assert_eq!(
                p.hit(x, y),
                Some((s.kind, s.index)),
                "the centre of {:?} {} did not hit itself",
                s.kind,
                s.index
            );
        }
    }

    #[test]
    fn every_kind_of_slot_is_reachable() {
        // Guards against a layout that quietly stops emitting one group -- the
        // result slot is the easy one to lose, and the screen would still look
        // fine.
        let p = panel();
        for kind in [
            PanelSlotKind::Inventory,
            PanelSlotKind::Grid,
            PanelSlotKind::Result,
        ] {
            let s = p
                .slots()
                .iter()
                .find(|s| s.kind == kind)
                .unwrap_or_else(|| panic!("no {kind:?} slot in the layout"));
            let (x, y) = centre(s);
            assert_eq!(p.hit(x, y).map(|(k, _)| k), Some(kind));
        }
    }

    #[test]
    fn slots_never_overlap() {
        // The property that makes "I clicked one slot and it moved another"
        // impossible by construction, rather than by careful arithmetic.
        let p = panel();
        let s = p.slots();
        for (i, a) in s.iter().enumerate() {
            for b in &s[i + 1..] {
                let disjoint = a.x + a.size <= b.x
                    || b.x + b.size <= a.x
                    || a.y + a.size <= b.y
                    || b.y + b.size <= a.y;
                assert!(
                    disjoint,
                    "{:?} {} overlaps {:?} {}",
                    a.kind, a.index, b.kind, b.index
                );
            }
        }
    }

    #[test]
    fn a_click_in_the_gap_hits_nothing() {
        // Not "the nearest slot": a click between two slots did not mean either
        // of them, and guessing would move items the player did not ask to move.
        let p = panel();
        let first = p.slots()[0];
        let in_gap = (first.x + first.size + GAP * 0.5, first.y + first.size * 0.5);
        assert_eq!(p.hit(in_gap.0, in_gap.1), None);
    }

    #[test]
    fn a_click_outside_the_panel_hits_nothing() {
        let p = panel();
        assert_eq!(p.hit(-10.0, -10.0), None);
        assert_eq!(p.hit(5000.0, 5000.0), None);
    }

    #[test]
    fn the_layout_moves_with_the_window_but_keeps_its_slots() {
        // Resizing must re-centre the panel, not change what is in it. A layout
        // that dropped or added slots on resize would make the screen's contents
        // depend on the window, which nothing downstream expects.
        let small = InventoryPanel::layout(1280, 720, 2);
        let large = InventoryPanel::layout(2560, 1440, 2);
        assert_eq!(small.slots().len(), large.slots().len());
        assert!(
            large.x > small.x,
            "a wider window centres the panel further right"
        );

        for (a, b) in small.slots().iter().zip(large.slots()) {
            assert_eq!((a.kind, a.index), (b.kind, b.index), "slot order changed");
            assert_eq!(a.size, b.size, "slots must not scale with the window");
        }
    }

    #[test]
    fn a_bench_adds_cells_without_renumbering_the_others() {
        // Grid indices address the sim's fixed 3x3 storage, so cell (1,1) is 4
        // whether or not a bench is open. If they were numbered against
        // `grid_width`, opening a bench would silently re-point every click.
        let inv = InventoryPanel::layout(1280, 720, 2);
        let bench = InventoryPanel::layout(1280, 720, 3);

        let grid_indices = |p: &InventoryPanel| -> Vec<usize> {
            p.slots()
                .iter()
                .filter(|s| s.kind == PanelSlotKind::Grid)
                .map(|s| s.index)
                .collect()
        };
        assert_eq!(grid_indices(&inv), vec![0, 1, 3, 4]);
        assert_eq!(grid_indices(&bench), vec![0, 1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn the_hotbar_row_is_the_first_nine_slots() {
        // The screen draws the hotbar last, at the bottom, but those are slots
        // 0..9 in the sim -- the same nine the number keys select. Getting this
        // backwards would make the number keys appear to control the wrong row.
        let p = panel();
        let inventory: Vec<&PanelSlot> = p
            .slots()
            .iter()
            .filter(|s| s.kind == PanelSlotKind::Inventory)
            .collect();
        let bottom_row_y = inventory.iter().map(|s| s.y).fold(f32::MIN, f32::max);
        let bottom: Vec<usize> = inventory
            .iter()
            .filter(|s| s.y == bottom_row_y)
            .map(|s| s.index)
            .collect();
        assert_eq!(bottom, (0..HOTBAR).collect::<Vec<_>>());
    }

    /// **The furnace's gauges and the tooltip are the layout's, at its
    /// scale** (issue #394; the review of #468): over the seeded sweep both
    /// gauges lie on the furnace panel, and an item's name at the panel's
    /// corners lies on the screen, no taller than a slot of the panel --
    /// and at the reference scale they are today's sizes, to the pixel (bar
    /// 6, gaps 4 and 6; text at 2, padding 5, 14 right of and 6 above the
    /// cursor). In fixed pixels the flame meter stood 2 px left of a panel
    /// at scale 1, and the tooltip was a slot and a third tall there.
    #[test]
    fn the_furnace_gauges_and_the_tooltip_follow_the_panels_scale() {
        let glyph = crate::text::font::GLYPH as f32;
        let label = "Cobblestone Slab";
        let mut smallest = crate::ui::REFERENCE;
        for (i, v) in sweep(256, 0x3946).into_iter().enumerate() {
            let (w, h) = v;
            let p = InventoryPanel::layout_furnace(w, h);
            smallest = smallest.min(p.scale.get());
            let g = p.furnace_gauges().expect("a furnace has gauges");
            // The bar is today's 6 at the reference scale and the scale's
            // share of it below (3 at one), on both gauges.
            let bar = p.scale.px(6.0);
            assert_eq!(
                (g.flame[2], g.arrow[3]),
                (bar, bar),
                "screen {i} {v:?}: the gauges' bar is not the panel's scale"
            );
            for [x, y, rw, rh] in [g.flame, g.arrow] {
                assert!(
                    rw > 0.0
                        && rh > 0.0
                        && x >= p.x
                        && y >= p.y
                        && x + rw <= p.x + p.width
                        && y + rh <= p.y + p.height,
                    "screen {i} {v:?}: a gauge at {:?} off {p:?}",
                    [x, y, rw, rh]
                );
            }
            for cursor in [
                (p.x, p.y),
                (p.x + p.width, p.y),
                (p.x, p.y + p.height),
                (p.x + p.width, p.y + p.height),
            ] {
                let [x, y, tw, th] = p.tooltip(label, cursor, w, glyph).rect;
                assert!(
                    x >= 0.0 && y >= 0.0 && x + tw <= w as f32 && y + th <= h as f32,
                    "screen {i} {v:?}: the tooltip at {cursor:?} is off it: {:?}",
                    [x, y, tw, th]
                );
                assert!(th <= p.slot_size(), "screen {i} {v:?}: {th} px tall");
            }
        }
        assert_eq!(
            smallest, 1,
            "no screen took the panel smaller: the sweep cannot tell"
        );
        let p = InventoryPanel::layout_furnace(1920, 1080);
        assert_eq!(p.scale, crate::ui::UiScale::REFERENCE);
        let slot = |kind| *p.slots().iter().find(|s| s.kind == kind).unwrap();
        let (fuel, out) = (slot(PanelSlotKind::Fuel), slot(PanelSlotKind::Result));
        let g = p.furnace_gauges().unwrap();
        assert_eq!(g.flame, [fuel.x - 10.0, fuel.y, 6.0, fuel.size]);
        let x0 = fuel.x + fuel.size + 6.0;
        assert_eq!(
            g.arrow,
            [x0, out.y + out.size * 0.5 - 3.0, out.x - 6.0 - x0, 6.0]
        );
        let t = p.tooltip("Iron", (100.0, 100.0), 1920, glyph);
        let h = glyph * 2.0 + 10.0;
        assert_eq!(
            t.rect,
            [114.0, 100.0 - h - 6.0, 4.0 * glyph * 2.0 + 10.0, h]
        );
        assert_eq!((t.text_at, t.text_scale), ((119.0, 100.0 - h - 1.0), 2.0));
    }

    /// **The inventory and the furnace fit and stay legible on any screen**
    /// (issue #394 decision 3): over the seeded sweep, every panel lies on
    /// the screen with every slot inside it, at a scale of at least one --
    /// and at the reference scale, today's layout, wherever that fits.
    /// **And it fails at the one size** (the positive control): today's
    /// panel does not fit the sweep's smallest screen.
    #[test]
    fn the_inventory_fits_on_any_screen() {
        let seed = 0x3941A;
        for (i, v) in sweep(256, seed).into_iter().enumerate() {
            let (w, h) = v;
            for p in [
                InventoryPanel::layout(w, h, 2),
                InventoryPanel::layout(w, h, 3),
                InventoryPanel::layout_furnace(w, h),
            ] {
                assert!(p.fits(w, h), "seed {seed:#x}, screen {i} {v:?}: {p:?}");
                // Said again from the fields, not through `fits`: a `fits` that
                // forgot an edge would otherwise vouch for itself.
                assert!(
                    p.x >= 0.0
                        && p.y >= 0.0
                        && p.x + p.width <= w as f32
                        && p.y + p.height <= h as f32,
                    "seed {seed:#x}, screen {i} {v:?}: {p:?} is off the screen"
                );
                for slot in p.slots() {
                    assert!(
                        slot.x >= p.x
                            && slot.y >= p.y
                            && slot.x + slot.size <= p.x + p.width
                            && slot.y + slot.size <= p.y + p.height,
                        "screen {i} {v:?}: {slot:?} outside {p:?}"
                    );
                }
                assert!(p.scale.get() >= 1);
                let at_reference =
                    InventoryPanel::layout_at(w, h, 3, crate::ui::UiScale::REFERENCE);
                if at_reference.fits(w, h) {
                    assert_eq!(
                        InventoryPanel::layout(w, h, 3).scale,
                        crate::ui::UiScale::REFERENCE
                    );
                }
            }
        }
        let small = sweep(1, seed)[0];
        let fixed = InventoryPanel::layout_at(small.0, small.1, 3, crate::ui::UiScale::REFERENCE);
        assert!(
            !fixed.fits(small.0, small.1),
            "{fixed:?} fits: the sweep cannot tell"
        );
        // Smaller, and still the one layout the clicks read: the middle of
        // each slot hits that slot.
        let p = InventoryPanel::layout(small.0, small.1, 3);
        assert_eq!(p.scale, crate::ui::UiScale::new(1));
        for slot in p.slots() {
            let (x, y) = (slot.x + slot.size * 0.5, slot.y + slot.size * 0.5);
            assert_eq!(p.hit(x, y), Some((slot.kind, slot.index)));
        }
    }
}
