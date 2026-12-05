//! **A detail swap dissolves** (issue #492, the A/B against the morph and
//! the slide): the old and the new level are both drawn for [`DITHER_FADE`]
//! and every pixel shows one of them, picked by an ordered-dither mask.
//! Nothing moves and nothing jumps; the change dissolves.
//!
//! **The mask.** A node has a cover `[shown, hidden]`, both 0 to 1, and a
//! pixel has a threshold ([`threshold`]: an 8 x 8 Bayer matrix, 64 levels,
//! on the framebuffer's pixels). The node is *picked* at the pixels with
//! `hidden <= threshold < shown` ([`picked`]): everywhere at [`FULL`]. A
//! node coming in raises `shown` from 0 to 1; a node going out raises
//! `hidden` from 0 to 1. One threshold, two comparisons: where the incoming
//! node's `shown` is the outgoing node's `hidden` -- they began on one
//! frame -- every pixel picks exactly one of the two.
//!
//! **Land over a hole** (the owner's rule of 2026-11-29, no see-through
//! pixel at any loading speed, and his preference of 2026-12-05: "beter ...
//! dat er een soort detaillaag over blokken voor komt, dan dat er blokken
//! verdwijnen"). A dissolving node is drawn twice: where it is picked, at
//! its own depth (`dissolve.wgsl`); and whole, [`PUSH_BACK`] times as deep
//! (**the backstop**: `mesh.wgsl` itself through a viewport whose depth
//! range is that narrow) -- behind everything the frame draws at its own
//! depth, in front of the sky only. So:
//!
//! - where both levels have land, the pixel shows the picked one: the
//!   dissolve;
//! - where only one has, and other land lies behind it, the pixel dissolves
//!   between that level and the land behind;
//! - where only one has, and nothing lies behind it, the pixel shows that
//!   level for as long as its node is drawn. **No pixel shows the sky where
//!   either level has land**, whatever the two covers are -- so nothing
//!   here depends on the two fades being in step, on a mesh landing in
//!   time, or on a node being wanted back half-way. What that costs: a
//!   skyline that differs between the levels changes on one frame (the new
//!   one's higher parts on the first frame, the old one's on the last),
//!   where everything in front of land dissolves.
//!
//! **One node's dissolve is a pure function of the steps it was handed**
//! ([`Dissolve::step`]): no clock is read here (`Renderer::advance_fades`).
//!
//! **Overlaps resolve without a jump**: `shown` only rises; `hidden` rises
//! while the node is leaving and falls back while it is not, at the same
//! rate. A node asked to leave while it comes in does both; one wanted back
//! while it goes out comes back from where it is.

use std::time::Duration;

/// How a detail swap is shown (issue #492's A/B).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transition {
    /// The distance morph and the slide (issues #436, #438, #380): the
    /// game's.
    #[default]
    Morph,
    /// The dithered cross-fade of this module; every level at its own
    /// heights.
    Dither,
}

/// How long a detail swap dissolves (issue #492: "about 400 ms").
pub const DITHER_FADE: Duration = Duration::from_millis(400);

/// A node drawn everywhere: not dissolving.
pub const FULL: [f32; 2] = [1.0, 0.0];

/// How many times as deep the backstop draws a dissolving node: the far
/// end of its viewport's depth range, whose near end is 0. Depth is
/// reversed (`render::reverse_z`): about `NEAR_PLANE / distance`, 0 at the
/// far plane. Land 100 km off is at 1e-6; a fragment pushed back from the
/// near plane itself is at 2^-20, under that. A power of two, so the order
/// of the pushed fragments among themselves is kept exactly.
pub const PUSH_BACK: f32 = 1.0 / 1_048_576.0;

/// `mesh.wgsl`'s constants for the backstop: `constants` with the two that
/// turn a fragment's depth back into its distance (`depth_a`, `depth_b`:
/// `distance = a / (depth + b)`) scaled as the viewport scales the depth,
/// so the fog of a pushed-back fragment is the fog of where it really is.
pub(crate) fn backstop_constants<'a>(constants: &[(&'a str, f64)]) -> Vec<(&'a str, f64)> {
    constants
        .iter()
        .map(|&(name, value)| match name {
            "depth_a" | "depth_b" => (name, value * PUSH_BACK as f64),
            _ => (name, value),
        })
        .collect()
}

/// The 8 x 8 Bayer matrix at pixel `(x, y)`: 0 to 63, each once in every
/// 8 x 8 tile, and spread so that any run of them is as even over the tile
/// as 64 pixels can be. Bit-reversed interleaving of `x ^ y` and `y`;
/// `dissolve.wgsl`'s `bayer` is this line for line.
pub fn bayer(x: u32, y: u32) -> u32 {
    let q = x ^ y;
    ((q & 1) << 5)
        | ((y & 1) << 4)
        | ((q & 2) << 2)
        | ((y & 2) << 1)
        | ((q & 4) >> 1)
        | ((y & 4) >> 2)
}

/// The dither threshold of pixel `(x, y)`: strictly between 0 and 1, so a
/// cover of [`FULL`] picks every pixel and a `shown` of 0 none.
pub fn threshold(x: u32, y: u32) -> f32 {
    (bayer(x, y) as f32 + 0.5) / 64.0
}

/// Whether a node with `cover` is picked at a pixel with `threshold`.
pub fn picked(cover: [f32; 2], threshold: f32) -> bool {
    cover[1] <= threshold && threshold < cover[0]
}

/// One node's dissolve, in time: its cover is these over the fade, so a
/// fade is over after exactly the fade, however many steps it took.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dissolve {
    /// How long it has been coming in: the whole fade once it is in.
    pub shown: Duration,
    /// How far out it is: nothing while it stays, the whole fade once out.
    pub hidden: Duration,
    /// Its Remove is ready: `hidden` rises. Not leaving: it falls back.
    pub leaving: bool,
    /// Whether its trees are drawn: from the step it is all the way in
    /// until it leaves the arena. Its replacements were in no later than it
    /// is out, so the same oak is drawn by one of the two throughout.
    pub trees: bool,
}

impl Dissolve {
    /// A node that replaces drawn ones, on the frame it lands.
    pub const ARRIVING: Self = Self {
        shown: Duration::ZERO,
        hidden: Duration::ZERO,
        leaving: false,
        trees: false,
    };

    /// A node drawn everywhere, about to be asked to leave, of a dissolve
    /// that takes `fade`.
    pub fn standing(fade: Duration) -> Self {
        Self {
            shown: fade,
            hidden: Duration::ZERO,
            leaving: false,
            trees: true,
        }
    }

    /// Where it shows, of a dissolve that takes `fade`. A node not asked to
    /// leave is hidden nowhere whatever `fade` is -- zero too, which a fade
    /// set to nothing mid-swap makes it.
    pub fn cover(&self, fade: Duration) -> [f32; 2] {
        let along = |t: Duration| (t.as_secs_f64() / fade.as_secs_f64()) as f32;
        let shown = if self.shown >= fade {
            1.0
        } else {
            along(self.shown)
        };
        let hidden = if self.hidden.is_zero() {
            0.0
        } else if self.hidden >= fade {
            1.0
        } else {
            along(self.hidden)
        };
        [shown, hidden]
    }

    /// `step` on, of a dissolve that takes `fade`.
    pub fn step(&mut self, step: Duration, fade: Duration) {
        self.shown = (self.shown + step).min(fade);
        self.hidden = if self.leaving {
            (self.hidden + step).min(fade)
        } else {
            self.hidden.saturating_sub(step)
        };
    }

    /// All the way in.
    pub fn is_in(&self, fade: Duration) -> bool {
        self.shown >= fade
    }

    /// All the way out: it leaves the arena.
    pub fn is_out(&self, fade: Duration) -> bool {
        self.leaving && self.hidden >= fade
    }

    /// Drawn everywhere and staying: nothing left to do.
    pub fn settled(&self, fade: Duration) -> bool {
        !self.leaving && self.is_in(fade) && self.hidden.is_zero() && self.trees
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_nanos(16_666_667);

    /// Every pixel of a tile, as thresholds.
    fn tile() -> Vec<f32> {
        (0..8)
            .flat_map(|y| (0..8).map(move |x| threshold(x, y)))
            .collect()
    }

    #[test]
    fn the_matrix_holds_every_level_once_and_repeats_every_eight_pixels() {
        let mut seen = [0u32; 64];
        for y in 0..8 {
            for x in 0..8 {
                seen[bayer(x, y) as usize] += 1;
                assert_eq!(bayer(x + 8, y), bayer(x, y) & 63);
                assert_eq!(bayer(x, y + 8), bayer(x, y) & 63);
            }
        }
        assert_eq!(seen, [1; 64], "a level is missing or doubled");
        // Half-way, a checkerboard: the finest pattern there is.
        for y in 0..8 {
            for x in 0..8 {
                assert_eq!(picked([0.5, 0.0], threshold(x, y)), (x + y) % 2 == 0);
            }
        }
    }

    /// **The masks are complementary**: a node coming in and the node it
    /// replaces going out, begun on one frame, between them pick every
    /// pixel exactly once, at every fade value -- and the share of the
    /// incoming one is the fade value, to a level of the matrix.
    #[test]
    fn a_node_coming_in_and_the_one_going_out_pick_every_pixel_exactly_once() {
        for step in 0..=1000 {
            let f = step as f32 / 1000.0;
            let (incoming, outgoing) = ([f, 0.0], [1.0, f]);
            let mut new = 0;
            for t in tile() {
                let (a, b) = (picked(incoming, t), picked(outgoing, t));
                assert!(a != b, "fade {f}, threshold {t}: picked by {a} and {b}");
                new += usize::from(a);
            }
            assert!(
                (new as f32 / 64.0 - f).abs() <= 0.5 / 64.0 + 1e-6,
                "fade {f}: {new} of 64 pixels show the new level"
            );
        }
        assert!(tile().iter().all(|&t| picked(FULL, t)));
        assert!(tile().iter().all(|&t| !picked([0.0, 0.0], t)));
        assert!(tile().iter().all(|&t| !picked([1.0, 1.0], t)));
    }

    /// The fade is time: 400 ms of steps, whatever their length, and a node
    /// is in (or out) exactly then.
    #[test]
    fn a_dissolve_takes_the_fade_whatever_the_frames_are() {
        for frame_ms in [1u64, 7, 16, 40, 100, 400, 900] {
            let frame = Duration::from_millis(frame_ms);
            let fade = DITHER_FADE;
            let (mut coming, mut going) = (Dissolve::ARRIVING, Dissolve::standing(fade));
            going.leaving = true;
            assert_eq!((coming.cover(fade), going.cover(fade)), ([0.0, 0.0], FULL));
            let mut t = Duration::ZERO;
            while t + frame < fade {
                coming.step(frame, fade);
                going.step(frame, fade);
                t += frame;
                let along = t.as_secs_f32() / fade.as_secs_f32();
                assert!((coming.cover(fade)[0] - along).abs() < 1e-6);
                assert!((going.cover(fade)[1] - along).abs() < 1e-6);
                assert!(
                    !coming.is_in(fade) && !going.is_out(fade),
                    "{frame_ms} ms frames: done at {t:?}"
                );
            }
            coming.step(frame, fade);
            going.step(frame, fade);
            assert!(
                coming.is_in(fade) && going.is_out(fade),
                "{frame_ms} ms frames: not done at {:?}",
                t + frame
            );
            assert_eq!((coming.cover(fade), going.cover(fade)), (FULL, [1.0, 1.0]));
        }
    }

    /// A node wanted back half-way comes back from where it is, at the rate
    /// it went; one asked to leave while it comes in does both. Neither
    /// cover ever steps by more than the frame's share.
    #[test]
    fn an_overlap_never_jumps() {
        let share = FRAME.as_secs_f32() / DITHER_FADE.as_secs_f32();
        let mut d = Dissolve::ARRIVING;
        let mut before = d.cover(DITHER_FADE);
        for frame in 0..120 {
            // Leave at 5, wanted back at 15, leave again at 20.
            d.leaving = matches!(frame, 5..15 | 20..);
            d.step(FRAME, DITHER_FADE);
            let now = d.cover(DITHER_FADE);
            assert!(now[0] >= before[0], "shown fell");
            for i in 0..2 {
                assert!(
                    (now[i] - before[i]).abs() <= share + 1e-6,
                    "frame {frame}: cover {i} went from {} to {}",
                    before[i],
                    now[i]
                );
            }
            if frame == 14 {
                assert!(now[1] > 0.3, "it had not begun to go");
            }
            if frame == 19 {
                assert!(now[1] > 0.1 && now[1] < 0.3, "it did not come back");
            }
            before = now;
        }
        assert!(d.is_out(DITHER_FADE));
    }

    /// The pushed-back depth is behind land at any distance the frame draws
    /// and keeps the order of what it pushes.
    #[test]
    fn a_pushed_fragment_is_behind_all_land_and_in_front_of_the_sky() {
        // Reversed depth of a point `d` blocks off, for the renderer's
        // planes (0.1 and 1e7): near / d, less a hair.
        let depth = |d: f32| 0.1 / d - 1.0e-8;
        let nearest_pushed = depth(0.1) * PUSH_BACK;
        assert!(
            nearest_pushed < depth(100_000.0),
            "a pushed fragment hides land 100 km off"
        );
        let far_pushed = depth(2_000.0) * PUSH_BACK;
        assert!(far_pushed > 0.0, "a pushed fragment is behind the sky");
        assert!(depth(50.0) * PUSH_BACK > depth(51.0) * PUSH_BACK);
        // A power of two: the scaling is exact.
        assert_eq!(PUSH_BACK.to_bits() & 0x007f_ffff, 0);
    }

    /// `dissolve.wgsl` is this module's twin.
    #[test]
    fn the_shader_reads_the_same_matrix_cover_and_depth() {
        let wgsl = include_str!("shaders/dissolve.wgsl");
        for line in [
            "let q = x ^ y;",
            "return ((q & 1u) << 5u) | ((y & 1u) << 4u) | ((q & 2u) << 2u) | ((y & 2u) << 1u) | ((q & 4u) >> 1u) | ((y & 4u) >> 2u);",
            "let threshold = (f32(bayer(px.x & 7u, px.y & 7u)) + 0.5) / 64.0;",
            "let picked = in.cover.y <= threshold && threshold < in.cover.x;",
        ] {
            assert!(wgsl.contains(line), "dissolve.wgsl lost: {line}");
        }
    }

    /// The backstop's fog is the fog of where the fragment is: with its
    /// constants, the pushed-back depth gives the distance the real depth
    /// gives with the frame's -- and nothing else is changed.
    #[test]
    fn the_backstop_reads_a_pushed_depth_as_the_distance_it_was_pushed_from() {
        let constants = [("fog_end", 300.0), ("depth_a", 0.1), ("depth_b", 1.0e-8)];
        let pushed = backstop_constants(&constants);
        assert_eq!(pushed[0], ("fog_end", 300.0));
        let distance = |c: &[(&str, f64)], depth: f64| c[1].1 / (depth + c[2].1);
        for d in [0.5, 12.0, 160.0, 1024.0, 20_000.0] {
            let depth = 0.1 / d - 1.0e-8;
            let seen = distance(&pushed, depth * PUSH_BACK as f64);
            assert!((seen - d).abs() < d * 1e-9, "{d} blocks reads as {seen}");
            assert!((distance(&constants, depth) - d).abs() < d * 1e-9);
        }
    }
}
