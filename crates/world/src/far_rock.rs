//! The rock a patch of the far terrain shows: which of the coloured rocks lies at
//! each height under each of its quads (`docs/ROCK_LAYERS.md` §3;
//! `docs/PHASE3_ARCHITECTURE.md` §12.21.9).
//!
//! A quad is a column here, the one at its middle, and the stone that a top or a
//! wall of the patch shows is that column's.

use crate::far::{shows_stone, standing, PatchKey, QuadGround, PATCH_QUADS, TOPS_SIDE};
use crate::worldgen::canyon::calm::{Calms, Wind, WHOLE};
use crate::worldgen::layers::Band;
use crate::worldgen::map::maps::reads_walls;
use crate::worldgen::map::rock::Stack;
use crate::worldgen::{rock_height, WorldGen};
use crate::SEA_LEVEL;

/// How much a face's rock winds, where it winds in full ([`Face::winds`]).
///
/// [`Face::winds`]: crate::far::Face::winds
pub const WINDS_WHOLE: u8 = 31;

/// Blocks of height that one bed of winding rock is read for, at least: the lattice
/// the winding is worked out on.
const STEP: i32 = 8;

/// From this width on, in blocks, a quad's winding rock is one bed whatever its walls'
/// height: quads this wide are drawn where that rock has gone over into its mean
/// (`cubara_render::far::ROCK_FADE`), and one face shows that as well as twenty.
/// PROVISIONAL.
const ONE_BED: i32 = 256;

/// The rock of the patch that is meshed ([`mesh_rock`](crate::far::mesh_rock)).
#[derive(Clone, Copy, Debug)]
pub enum Rock<'a> {
    /// The giant canyons', and plain stone everywhere else: the stack whose layers
    /// colour it, and the tilt under every quad and the ring round them
    /// ([`PatchHeights::tilts`](crate::far::PatchHeights::tilts)).
    Canyons {
        stack: &'a Stack,
        tilts: &'a [Option<i32>],
    },
    /// Of a world whose rock lies in layers.
    Layers(&'a Beds),
}

impl Rock<'_> {
    /// Whether anything is known of the rock under the quad `at`, by its place in
    /// [`PatchHeights::tops`](crate::far::PatchHeights::tops).
    pub(crate) fn is_known(&self, at: usize) -> bool {
        match self {
            Self::Canyons { tilts, .. } => tilts[at].is_some(),
            Self::Layers(beds) => !beds.of_quad(at).is_empty(),
        }
    }

    /// The colour ([`Face::rock`](crate::far::Face::rock)) of the block at `y` under
    /// the quad `at`, and the lowest block of its band, never above `y`.
    ///
    /// # Panics
    ///
    /// If the quad's rock [is not known](Self::is_known).
    pub(crate) fn band(&self, at: usize, y: i32) -> (u8, i32) {
        match self {
            Self::Canyons { stack, tilts } => {
                rock_band(stack, tilts[at].expect("a tilted quad"), y)
            }
            Self::Layers(beds) => beds.band(at, y),
        }
    }

    /// How much the rock under the quad `at` winds, of [`WINDS_WHOLE`].
    pub(crate) fn winds(&self, at: usize) -> u8 {
        match self {
            Self::Canyons { .. } => 0,
            Self::Layers(beds) => beds.quads[at].winds,
        }
    }

    /// Whether the blocks `lo` to `hi`, both included, are banded alike under two
    /// quads: one wall can stand on both.
    pub(crate) fn is_alike(&self, a: usize, b: usize, blocks: [i32; 2]) -> bool {
        match self {
            Self::Canyons { tilts, .. } => tilts[a] == tilts[b],
            Self::Layers(beds) => beds.is_alike(a, b, blocks),
        }
    }
}

/// The colour code ([`Face::rock`](crate::far::Face::rock)) of the block at `y` in
/// rock of tilt `tilt`, and the lowest block of its layer (never above `y`): one band
/// of a wall, from its top block down.
pub(crate) fn rock_band(stack: &Stack, tilt: i32, y: i32) -> (u8, i32) {
    let tilt = i64::from(tilt);
    let (from, _, colour) = stack.band_at(rock_height(y) - tilt);
    // The lowest block whose middle is in the layer: its `rock_height` is at
    // least `from + tilt`.
    let lowest = i64::from(SEA_LEVEL) + (from + tilt - 128 + 255).div_euclid(256);
    (colour as u8 + 1, lowest.min(i64::from(y)) as i32)
}

/// **The beds under the quads of a patch** and the ring round them, in a world whose
/// rock lies in layers.
#[derive(Clone, Debug, PartialEq)]
pub struct Beds {
    /// Laid out as [`PatchHeights::tops`](crate::far::PatchHeights::tops); empty where
    /// no quad shows its rock, as in most of the world: a patch keeps this as long as it
    /// is drawn.
    quads: Vec<Quad>,
    bands: Vec<Band>,
}

/// What is known of one quad's rock.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Quad {
    /// Its bands, the highest first: from which of [`Beds::bands`] on, and how many.
    /// None where no face shows the quad's rock.
    first: u32,
    bands: u16,
    /// How much it winds, of [`WINDS_WHOLE`].
    winds: u8,
}

impl Beds {
    /// Of a patch that shows no rock.
    pub(crate) fn none() -> Self {
        Self {
            quads: Vec::new(),
            bands: Vec::new(),
        }
    }

    /// The beds under the patch `key` that its faces show, standing on `tops` and in
    /// `water` or on its envelope; `None` in a world without layers. `gen` is the
    /// patch's own.
    pub(crate) fn of(
        gen: &WorldGen,
        key: PatchKey,
        tops: &[i32],
        water: &[i32],
        ground: &[QuadGround],
    ) -> Option<Self> {
        let layers = gen.maps().rock_layers()?;
        let mut beds = Self::none();
        let shown = shown(tops, water, ground);
        if shown.iter().all(Option::is_none) {
            return Some(beds);
        }
        beds.quads.resize(shown.len(), Quad::default());
        let q = key.quad() as i32;
        // The column at the middle of quad `k - 1`: the ring begins one quad out.
        let middle = |o: i64, k: usize| (o + k as i64 * i64::from(q)) as i32 - q + q / 2;
        let [ox, oz] = key.origin();
        let ends = |o: i64| [middle(o, 0), middle(o, TOPS_SIDE - 1)];
        let ([x0, x1], [z0, z1]) = (ends(ox), ends(oz));
        // A quad too wide to read a canyon's walls asks the canyon alone.
        let near = reads_walls(q);
        let calms = if near {
            gen.maps().calms([x0, z0], [x1, z1])
        } else {
            Calms::default()
        };
        for (at, shown) in shown.into_iter().enumerate() {
            let Some([lo, hi]) = shown else { continue };
            let column = [middle(ox, at % TOPS_SIDE), middle(oz, at / TOPS_SIDE)];
            // A quad that stands in stands higher: by half its width where the land
            // climbs a block a block.
            let shown = [lo, hi + q / 2];
            let first = beds.bands.len() as u32;
            let still = if near {
                None
            } else {
                gen.rock_tilt(column[0], column[1])
            };
            let wind = match still {
                Some(tilt) => {
                    layers.still_bands(tilt, shown, &mut beds.bands);
                    None
                }
                None => {
                    let step = (q < ONE_BED).then_some((q / 4).max(STEP));
                    Some(layers.bands(&calms, column, shown, step, &mut beds.bands))
                }
            };
            beds.quads[at] = Quad {
                first,
                bands: (beds.bands.len() - first as usize) as u16,
                winds: wind.map_or(0, winds),
            };
        }
        Some(beds)
    }

    fn of_quad(&self, at: usize) -> &[Band] {
        let Some(quad) = self.quads.get(at) else {
            return &[];
        };
        let first = quad.first as usize;
        &self.bands[first..first + quad.bands as usize]
    }

    /// See [`Rock::band`]. The highest band goes on up, and the lowest down.
    fn band(&self, at: usize, y: i32) -> (u8, i32) {
        let (last, above) = self.of_quad(at).split_last().expect("a quad's rock");
        match above.iter().find(|band| band.lowest <= y) {
            Some(band) => (band.rock + 1, band.lowest),
            None => (last.rock + 1, i32::MIN),
        }
    }

    /// See [`Rock::is_alike`].
    fn is_alike(&self, a: usize, b: usize, [lo, hi]: [i32; 2]) -> bool {
        if self.quads[a].winds != self.quads[b].winds {
            return false;
        }
        let mut y = hi;
        loop {
            let [one, other] = [a, b].map(|at| {
                let (rock, lowest) = self.band(at, y);
                (rock, lowest.max(lo))
            });
            if one != other {
                return false;
            }
            if one.1 == lo {
                return true;
            }
            y = one.1 - 1;
        }
    }
}

/// The share of the winding that is there, of [`WINDS_WHOLE`].
fn winds(wind: Wind) -> u8 {
    let whole = i32::from(WINDS_WHOLE);
    ((wind.folds * whole + WHOLE / 2) / WHOLE) as u8
}

/// The lowest and the highest block that a face of the patch can show of the rock
/// under each quad, laid out as `tops`; `None` where no face shows any.
///
/// A quad's own top shows its top block, and a wall the blocks from its foot up, on
/// the quad below it. Which of two quads is the lower can turn when one stands in, so
/// a quad beside one with rock in its side has its top block known too.
fn shown(tops: &[i32], water: &[i32], ground: &[QuadGround]) -> Vec<Option<[i32; 2]>> {
    let mut shown: Vec<Option<[i32; 2]>> = vec![None; TOPS_SIDE * TOPS_SIDE];
    let mut show = |at: usize, up_to: i32| {
        let lo = standing(tops[at], water[at]).0 - 1;
        let hi = shown[at].map_or(lo, |[_, hi]| hi).max(up_to);
        shown[at] = Some([lo, hi]);
    };
    for j in 0..PATCH_QUADS {
        for i in 0..PATCH_QUADS {
            let at = (j + 1) * TOPS_SIDE + i + 1;
            let ground = &ground[j * PATCH_QUADS + i];
            let top = standing(tops[at], water[at]).0 - 1;
            // In the order of `FaceDir`: along x, against it, along z, against it.
            let beside = [at + 1, at - 1, at + TOPS_SIDE, at - TOPS_SIDE];
            let mut own = shows_stone(ground.top);
            for (beside, side) in beside.into_iter().zip(ground.sides) {
                if shows_stone(side) {
                    show(beside, top);
                    own = true;
                }
            }
            if own {
                show(at, top);
            }
        }
    }
    shown
}
