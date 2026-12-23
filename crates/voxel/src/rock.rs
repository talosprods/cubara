//! The colours a giant canyon's rock wears (`docs/PHASE3_ARCHITECTURE.md`
//! §12.21.9): **stone in other colours**, the same as stone in everything
//! else (what it drops, how hard it is, the tool it needs).
//!
//! **One table.** The world reads which colours a layer of rock is cut into
//! (`cubara_world`'s `Stack::colour_at`) and which block each is
//! ([`RockColour::block`]); the textures read what each colour looks like
//! ([`RockColour::srgb`]: `texture_art` draws `assets/textures/rock_N.png` in
//! it, a calm grain whose mean is that colour). Changing a colour here and
//! running the generator again changes the look and no block id.
//!
//! **The palette is the owner's choice of 2026-12-22**: the bright one of the
//! first trial pictures, in clean bands. Eight colours, one after the other
//! from the bottom up, [`PERIOD`] blocks for all eight; each layer of the rock
//! is filled with whole bands of them, so the edge of a cliff or a bench is
//! always the edge of a band.

/// One colour of the rock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RockColour {
    /// The block that wears it: saves keep blocks by name.
    pub block: &'static str,
    /// Its texture, `assets/textures/<texture>.png`.
    pub texture: &'static str,
    /// What the texture averages to, sRGB.
    pub srgb: [u8; 3],
    /// How thick its band is, blocks, before the bands of a layer are stretched
    /// or squeezed together to fill it.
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

/// How thick the palette's bands are together, blocks.
pub const PERIOD: i64 = 160;

const _: () = {
    let (mut sum, mut k) = (0, 0);
    while k < COLOURS {
        sum += PALETTE[k].thick;
        k += 1;
    }
    assert!(sum == PERIOD);
};

/// One rock of the world's layers (`docs/ROCK_LAYERS.md` §4.1): the block a bed
/// is made of, and the ore whose clusters lie in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rock {
    /// The block it is.
    pub block: &'static str,
    /// Its texture, `assets/textures/<texture>.png`.
    pub texture: &'static str,
    /// What the texture averages to, sRGB.
    pub srgb: [u8; 3],
    /// The one ore found in it, if any.
    pub ore: Option<&'static str>,
    /// How large the clusters of its ore are, 1/256 of a full one's radius: gems
    /// lie in small ones, or one cluster in the deep would hold more of them than a
    /// player has a use for. Nothing where there is no ore.
    pub size: i64,
    /// How many of a deck of [`DECK`] beds are of this rock.
    pub cards: usize,
}

/// The radius of a cluster ([`Rock::size`]) of common ore, of gold and the power
/// ore, and of gems.
const FULL: i64 = 256;
const SMALLER: i64 = 192;
const GEM: i64 = 128;

/// The rocks. **The canyons' colours are eight of them**: a band of a canyon's
/// wall is a bed. The blocks of the last three, and the ores, are not in the
/// registry yet, and nothing in the game reads this table.
///
/// The name of the power ore is provisional.
pub const ROCKS: [Rock; 11] = [
    of_palette(0, Some("cubara:emerald_ore"), GEM, 1),
    of_palette(1, Some("cubara:iron_ore"), FULL, 4),
    of_palette(2, Some("cubara:power_ore"), SMALLER, 2),
    of_palette(3, Some("cubara:copper_ore"), FULL, 3),
    of_palette(4, None, 0, 2),
    of_palette(5, None, 0, 2),
    of_palette(6, None, 0, 2),
    of_palette(7, None, 0, 2),
    Rock {
        block: "cubara:rock_9",
        texture: "rock_9",
        srgb: [72, 70, 76],
        ore: Some("cubara:coal_ore"),
        size: FULL,
        cards: 4,
    },
    Rock {
        block: "cubara:rock_10",
        texture: "rock_10",
        srgb: [226, 178, 62],
        ore: Some("cubara:gold_ore"),
        size: SMALLER,
        cards: 2,
    },
    Rock {
        block: "cubara:rock_11",
        texture: "rock_11",
        srgb: [206, 222, 230],
        ore: Some("cubara:diamond_ore"),
        size: GEM,
        cards: 2,
    },
];

/// How many beds one shuffled deck of the rocks fills.
pub const DECK: usize = 26;

/// The rock that wears colour `k` of the [`PALETTE`].
const fn of_palette(k: usize, ore: Option<&'static str>, size: i64, cards: usize) -> Rock {
    let RockColour {
        block,
        texture,
        srgb,
        ..
    } = PALETTE[k];
    Rock {
        block,
        texture,
        srgb,
        ore,
        size,
        cards,
    }
}

const _: () = {
    let (mut sum, mut k) = (0, 0);
    while k < ROCKS.len() {
        sum += ROCKS[k].cards;
        k += 1;
    }
    assert!(sum == DECK);
};

#[cfg(test)]
mod tests {
    use super::*;

    /// No two rocks share a block, a texture, a look or an ore, and a block's
    /// name is its place in the table.
    #[test]
    fn every_rock_is_its_own() {
        for (i, a) in ROCKS.iter().enumerate() {
            assert_eq!(a.block, format!("cubara:rock_{}", i + 1));
            assert_eq!(a.texture, format!("rock_{}", i + 1));
            for b in &ROCKS[..i] {
                assert_ne!(a.srgb, b.srgb);
                assert!(a.ore.is_none() || a.ore != b.ore, "{:?}", a.ore);
            }
        }
        assert_eq!(ROCKS.iter().filter(|r| r.ore.is_some()).count(), 7);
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
