//! The rocks of the world (`docs/ROCK_LAYERS.md` §4.1): **stone in other
//! colours**, the same as stone in everything else (what it drops, how hard it is,
//! the tool it needs), each with the one ore whose clusters lie in it.
//!
//! **One table**, [`ROCKS`]. The world reads which block a bed is and which ore it
//! holds; the textures read what each rock looks like ([`Rock::srgb`]:
//! `texture_art` draws `assets/textures/rock_N.png` in it, a calm grain whose mean
//! is that colour). Changing a colour here and running the generator again changes
//! the look and no block id.
//!
//! **The first eight are the colours a giant canyon's rock wears**
//! (`docs/PHASE3_ARCHITECTURE.md` §12.21.9), the bright palette the owner chose
//! from pictures: one after the other from the bottom up in bands of [`BANDS`],
//! [`PERIOD`] blocks for all eight. Each layer of the rock is filled with whole
//! bands, so the edge of a cliff or a bench is always the edge of a band.

/// How thick the band of each of the canyons' colours is, blocks, before the bands
/// of a layer are stretched or squeezed together to fill it. Colour `k` is rock `k`
/// of [`ROCKS`].
pub const BANDS: [i64; 8] = [14, 34, 16, 22, 12, 28, 14, 20];

/// How many colours a canyon's rock has: the first of [`ROCKS`].
pub const COLOURS: usize = BANDS.len();

/// How thick the canyons' bands are together, blocks.
pub const PERIOD: i64 = 160;

const _: () = {
    let (mut sum, mut k) = (0, 0);
    while k < COLOURS {
        sum += BANDS[k];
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

/// The rocks. The name of the power ore is provisional.
pub const ROCKS: [Rock; 11] = [
    Rock {
        block: "cubara:rock_1",
        texture: "rock_1",
        srgb: [153, 158, 133],
        ore: Some("cubara:emerald_ore"),
        size: GEM,
        cards: 1,
    },
    Rock {
        block: "cubara:rock_2",
        texture: "rock_2",
        srgb: [199, 107, 77],
        ore: Some("cubara:iron_ore"),
        size: FULL,
        cards: 4,
    },
    Rock {
        block: "cubara:rock_3",
        texture: "rock_3",
        srgb: [158, 58, 50],
        ore: Some("cubara:power_ore"),
        size: SMALLER,
        cards: 2,
    },
    Rock {
        block: "cubara:rock_4",
        texture: "rock_4",
        srgb: [224, 145, 92],
        ore: Some("cubara:copper_ore"),
        size: FULL,
        cards: 3,
    },
    Rock {
        block: "cubara:rock_5",
        texture: "rock_5",
        srgb: [140, 92, 77],
        ore: None,
        size: 0,
        cards: 2,
    },
    Rock {
        block: "cubara:rock_6",
        texture: "rock_6",
        srgb: [237, 209, 163],
        ore: None,
        size: 0,
        cards: 2,
    },
    Rock {
        block: "cubara:rock_7",
        texture: "rock_7",
        srgb: [194, 153, 110],
        ore: None,
        size: 0,
        cards: 2,
    },
    Rock {
        block: "cubara:rock_8",
        texture: "rock_8",
        srgb: [219, 201, 173],
        ore: None,
        size: 0,
        cards: 2,
    },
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

/// The ground on the floor of a giant canyon (`docs/PHASE3_ARCHITECTURE.md`
/// §12.21.13): sand and gravel are those of `docs/BIOMES.md` §7.4.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loose {
    /// The block it is.
    pub block: &'static str,
    /// Its texture, `assets/textures/<texture>.png`.
    pub texture: &'static str,
    /// What the texture averages to, sRGB: what the far terrain draws it with.
    pub srgb: [u8; 3],
}

/// What lies loose on a canyon's floor: sand, gravel, red sand, the rock that fell from
/// the walls, and the mud of a pool that dried up. The colours are PROVISIONAL.
pub const LOOSE: [Loose; 5] = [
    Loose {
        block: "cubara:sand",
        texture: "sand",
        srgb: [219, 202, 148],
    },
    Loose {
        block: "cubara:gravel",
        texture: "gravel",
        srgb: [134, 126, 116],
    },
    Loose {
        block: "cubara:red_sand",
        texture: "red_sand",
        srgb: [205, 133, 84],
    },
    Loose {
        block: "cubara:rubble",
        texture: "rubble",
        srgb: [166, 112, 86],
    },
    Loose {
        block: "cubara:cracked_mud",
        texture: "cracked_mud",
        srgb: [150, 98, 72],
    },
];

/// How many beds one shuffled deck of the rocks fills.
pub const DECK: usize = 26;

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
}
