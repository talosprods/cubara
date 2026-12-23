//! The colours a giant canyon's rock wears (`docs/PHASE3_ARCHITECTURE.md`
//! §12.21.9): **stone in other colours**, the same as stone in everything
//! else (what it drops, how hard it is, the tool it needs).
//!
//! **One table.** The world reads which colour a layer of rock wears
//! ([`colour_at`]) and which block that is ([`RockColour::block`]); the
//! textures read what each colour looks like ([`RockColour::srgb`]:
//! `texture_art` draws `assets/textures/rock_N.png` in it, a calm grain whose
//! mean is that colour). Changing a colour here and running the
//! generator again changes the look and no block id.
//!
//! **The palette is the owner's choice of 2026-12-22**: the bright one of the
//! first trial pictures, in clean bands. Eight colours, repeating every
//! [`PERIOD`] blocks of height; a layer of the rock wears the colour at its
//! middle height, whole, so a colour band is a cliff or a slope of the wall
//! and never cuts through one.

/// One colour of the rock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RockColour {
    /// The block that wears it: saves keep blocks by name.
    pub block: &'static str,
    /// Its texture, `assets/textures/<texture>.png`.
    pub texture: &'static str,
    /// What the texture averages to, sRGB.
    pub srgb: [u8; 3],
    /// How many blocks of every [`PERIOD`] of height wear it.
    pub thick: i64,
}

/// The palette, from the bottom of a period up. Chosen by the owner from
/// pictures (2026-12-22), not derived.
pub const PALETTE: [RockColour; 8] = [
    RockColour {
        block: "cubara:rock_1",
        texture: "rock_1",
        srgb: [153, 158, 133],
        thick: 14,
    },
    RockColour {
        block: "cubara:rock_2",
        texture: "rock_2",
        srgb: [199, 107, 77],
        thick: 34,
    },
    RockColour {
        block: "cubara:rock_3",
        texture: "rock_3",
        srgb: [148, 77, 61],
        thick: 16,
    },
    RockColour {
        block: "cubara:rock_4",
        texture: "rock_4",
        srgb: [224, 145, 92],
        thick: 22,
    },
    RockColour {
        block: "cubara:rock_5",
        texture: "rock_5",
        srgb: [140, 92, 77],
        thick: 12,
    },
    RockColour {
        block: "cubara:rock_6",
        texture: "rock_6",
        srgb: [237, 209, 163],
        thick: 28,
    },
    RockColour {
        block: "cubara:rock_7",
        texture: "rock_7",
        srgb: [194, 153, 110],
        thick: 14,
    },
    RockColour {
        block: "cubara:rock_8",
        texture: "rock_8",
        srgb: [219, 201, 173],
        thick: 20,
    },
];

/// How many colours the rock has.
pub const COLOURS: usize = PALETTE.len();

/// The height the palette repeats over, blocks.
pub const PERIOD: i64 = 160;

const _: () = {
    let (mut sum, mut k) = (0, 0);
    while k < COLOURS {
        sum += PALETTE[k].thick;
        k += 1;
    }
    assert!(sum == PERIOD);
};

/// Which colour of [`PALETTE`] the rock wears at `height` blocks above the
/// sea (any height, below the sea too): the palette's band there.
pub fn colour_at(height: i64) -> usize {
    let mut at = height.rem_euclid(PERIOD);
    for (k, c) in PALETTE.iter().enumerate() {
        if at < c.thick {
            return k;
        }
        at -= c.thick;
    }
    unreachable!("the bands fill the period")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every colour has its share of a period, in the palette's order, and the
    /// period repeats above it and below the sea.
    #[test]
    fn a_height_wears_its_band() {
        let mut from = 0;
        for (k, c) in PALETTE.iter().enumerate() {
            for h in from..from + c.thick {
                for turn in [-3, -1, 0, 1, 40] {
                    assert_eq!(colour_at(h + turn * PERIOD), k, "{h} in turn {turn}");
                }
            }
            from += c.thick;
        }
        assert_eq!(from, PERIOD);
    }

    /// No two colours share a block, a texture or a look.
    #[test]
    fn every_colour_is_its_own() {
        for (i, a) in PALETTE.iter().enumerate() {
            assert_eq!(a.block, format!("cubara:rock_{}", i + 1));
            assert_eq!(a.texture, format!("rock_{}", i + 1));
            for b in &PALETTE[..i] {
                assert_ne!(a.srgb, b.srgb);
            }
        }
    }
}
