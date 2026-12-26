//! The pictures of the trees (`docs/BIOMES.md` §7.5): of each kind its bark, its cut face,
//! its leaves, its planks and its sapling. Every kind is known by its bark alone: white
//! with dashes, brown scales, grey with furrows, moss, deep red grooves.

use super::{hash, Rgba, Sprite, N, WOOD_DARK, WOOD_LIGHT};

type Colour = [f64; 3];

fn unit(seed: u32, x: usize, y: usize) -> f64 {
    f64::from(hash(seed, x as u32, y as u32) & 0xFFFF) / 65536.0
}

/// One in `n` of the places, or fewer: whether this one is not among them.
fn often(seed: u32, x: usize, y: usize, n: u32) -> bool {
    !hash(seed, x as u32, y as u32).is_multiple_of(n)
}

fn tone(base: Colour, by: f64) -> Rgba {
    let [r, g, b] = base.map(|c| (c * by + 0.5).floor().clamp(0.0, 255.0) as u8);
    [r, g, b, 255]
}

fn mix(a: Colour, b: Colour, t: f64) -> Colour {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

fn tile(of: impl Fn(usize, usize) -> Rgba) -> Vec<Rgba> {
    (0..N * N).map(|i| of(i % N, i / N)).collect()
}

/// A leaf's texels and how light each is.
type Leaf = &'static [(usize, usize, f64)];

/// The leaves of a tree, over each other on the dark of its crown.
pub struct Foliage {
    pub seed: u32,
    pub leaves: u32,
    /// How many of them are spread evenly over the tile before the next ones cover them.
    pub layer: u32,
    /// The mean colour, in linear light.
    pub green: Colour,
    pub shapes: &'static [Leaf],
    /// How light it is between the leaves, and how much lighter the topmost leaves are
    /// than the first.
    pub dark: f64,
    pub span: f64,
    /// How far single leaves go to the warm side and the cool one.
    pub hue: f64,
    /// How many of the topmost leaves catch the sun.
    pub spark: f64,
}

/// Each next leaf is lighter and lit from the upper left. The tile wraps, and every layer
/// of leaves is spread evenly over it, so that a crown as wide as the view shows no
/// pattern.
pub fn foliage(f: &Foliage) -> Vec<Rgba> {
    let drawn = |x: u32, y: u32| unit(f.seed, x as usize, y as usize);
    // Per texel how light it is, and how far to the warm side or the cool one.
    let mut texels: Vec<(f64, f64)> = (0..N * N)
        .map(|i| (f.dark + 0.1 * drawn((i % N) as u32, (i / N) as u32), 0.0))
        .collect();
    let mut placed: Vec<[usize; 2]> = Vec::new();
    for k in 0..f.leaves {
        // Of seven places the first that is furthest from the leaves of its own layer.
        let of_the_layer = &placed[(k / f.layer * f.layer) as usize..];
        let apart = |a: usize, b: usize| a.abs_diff(b).min(N - a.abs_diff(b)).pow(2);
        let room = |p: [usize; 2]| {
            let to = |q: &[usize; 2]| apart(p[0], q[0]) + apart(p[1], q[1]);
            of_the_layer.iter().map(to).min().unwrap_or(99)
        };
        let place = |t: u32| [100, 300].map(|of| hash(f.seed, of + k, t) as usize % N);
        let further = |best, next| if room(next) > room(best) { next } else { best };
        let [x, y] = (1..7).map(place).fold(place(0), further);
        placed.push([x, y]);
        let over = f64::from(k) / f64::from(f.leaves - 1);
        let mut tone = 0.62 + f.span * over + 0.14 * (drawn(500, k) - 0.5);
        if drawn(1100, k) < f.spark * over {
            tone *= 1.22;
        }
        let warm = (f64::from(k) * 0.618034 + drawn(700, k / f.layer)).fract() - 0.5;
        for &(dx, dy, light) in f.shapes[hash(f.seed, 900, k) as usize % f.shapes.len()] {
            texels[(y + dy) % N * N + (x + dx) % N] = (tone * light, warm);
        }
    }
    // In linear light, the mean of each channel the green's.
    let srgb = |v: f64| (255.0 * (1.055 * v.powf(1.0 / 2.4) - 0.055)).round() as u8;
    let mut out = vec![[0, 0, 0, 255]; N * N];
    for (c, warmth) in [0.5, 0.0, -0.5].into_iter().enumerate() {
        let of = |&(light, warm): &(f64, f64)| light * light * (1.0 + warmth * f.hue * warm);
        let mean = texels.iter().map(of).sum::<f64>() / texels.len() as f64;
        for (texel, own) in out.iter_mut().zip(&texels) {
            texel[c] = srgb(f.green[c] * of(own) / mean);
        }
    }
    out
}

/// A colour of the screen in linear light.
fn linear(c: [u8; 3]) -> Colour {
    c.map(|c| ((f64::from(c) / 255.0 + 0.055) / 1.055).powf(2.4))
}

/// Small round leaves; needles; feathers; broad leaves; sprays.
const SMALL: &[Leaf] = &[
    &[(0, 0, 1.2), (1, 0, 0.96), (0, 1, 0.86)],
    &[(0, 0, 1.18), (1, 1, 0.9)],
    &[(1, 0, 1.2), (0, 1, 0.96), (1, 1, 0.84)],
    &[(0, 0, 1.16), (0, 1, 0.88)],
    &[(0, 0, 1.18), (1, 0, 0.92)],
];
#[rustfmt::skip]
const NEEDLE: &[Leaf] = &[
    &[(0, 0, 1.22), (0, 1, 1.02), (0, 2, 0.84)],
    &[(1, 0, 1.2), (0, 1, 1.0), (0, 2, 0.82)],
    &[(0, 0, 1.2), (1, 1, 1.0), (1, 2, 0.82)],
    &[(0, 0, 1.18), (0, 1, 1.04), (1, 2, 0.9), (1, 3, 0.76)],
    &[(1, 0, 1.18), (1, 1, 1.04), (0, 2, 0.9), (0, 3, 0.76)],
];
#[rustfmt::skip]
const FEATHER: &[Leaf] = &[
    &[(0, 0, 1.14), (1, 0, 1.04), (2, 0, 0.92)],
    &[(0, 0, 1.12), (1, 0, 1.0), (2, 1, 0.9), (3, 1, 0.8)],
    &[(0, 1, 1.1), (1, 0, 1.06), (2, 0, 0.94)],
    &[(0, 0, 1.16), (1, 0, 1.0)],
    &[(0, 0, 1.12), (1, 1, 0.94), (2, 1, 0.84)],
];
#[rustfmt::skip]
const BROAD: &[Leaf] = &[
    &[(1, 0, 1.2), (2, 0, 1.02), (0, 1, 1.12), (1, 1, 1.24), (2, 1, 0.96), (3, 1, 0.84), (0, 2, 0.98), (1, 2, 0.94), (2, 2, 0.8)],
    &[(0, 0, 1.12), (1, 0, 1.2), (0, 1, 1.02), (1, 1, 1.16), (2, 1, 0.92), (1, 2, 0.98), (2, 2, 0.82), (2, 3, 0.72)],
    &[(2, 0, 1.1), (1, 1, 1.2), (2, 1, 1.0), (3, 1, 0.86), (0, 2, 1.06), (1, 2, 0.94), (2, 2, 0.8)],
    &[(0, 0, 1.16), (1, 0, 1.06), (2, 0, 0.9), (0, 1, 1.04), (1, 1, 1.14), (2, 1, 0.96), (3, 2, 0.8), (1, 2, 0.86), (2, 2, 0.9)],
];
#[rustfmt::skip]
const SPRAY: &[Leaf] = &[
    &[(0, 0, 1.2), (1, 1, 1.06), (2, 2, 0.88), (1, 0, 0.96), (2, 1, 0.86)],
    &[(2, 0, 1.18), (1, 1, 1.06), (0, 2, 0.88), (1, 0, 0.98), (0, 1, 0.9)],
    &[(0, 0, 1.16), (0, 1, 1.04), (1, 1, 0.98), (1, 2, 0.84)],
    &[(1, 0, 1.16), (1, 1, 1.04), (0, 1, 0.96), (0, 2, 0.84)],
];

/// The cut face: whole rings with their corners off, in a rim of bark.
fn rings(seed: u32, wood: Colour, ring: Colour, bark: Colour) -> Vec<Rgba> {
    tile(|x, y| {
        let [ax, ay] = [x, y].map(|v| (2 * v).abs_diff(15));
        let r = (ax.max(ay) - 1) / 2;
        let by = 0.96 + 0.08 * unit(seed, r, 0) + 0.05 * unit(seed + 1, x, y);
        let c = match r {
            7 => bark,
            6 => mix(wood, ring, 0.35),
            0 => ring,
            2 | 4 if ax != ay => ring,
            _ => wood,
        };
        tone(c, by)
    })
}

/// Four boards as the oak's, each with a joint; `grain` is how much of it shows.
fn planks(seed: u32, wood: Colour, line: Colour, grain: f64) -> Vec<Rgba> {
    tile(|x, y| {
        let board = y / 4;
        let own = 0.95 + 0.09 * unit(seed + 1, board, 0);
        let by = (0.96 + 0.08 * unit(seed, x, y)) * own;
        let c = if y % 4 == 3 {
            line
        } else if x == (3 + 7 * board) % N {
            mix(wood, line, 0.55)
        } else if unit(seed + 2, x / 4, y) < grain {
            mix(wood, line, 0.22)
        } else {
            wood
        };
        tone(c, by)
    })
}

/// White bark with short dark dashes, each next to lighter ones.
fn birch_bark() -> Vec<Rgba> {
    const SEED: u32 = 0x81C4;
    const DARK: Colour = [56.0, 50.0, 46.0];
    const GREY: Colour = [150.0, 142.0, 132.0];
    #[rustfmt::skip]
    const DASHES: [(usize, usize, usize, bool); 11] = [
        (2, 1, 4, true), (11, 2, 2, false), (9, 4, 5, true), (3, 6, 2, false),
        (0, 8, 3, true), (7, 9, 2, false), (11, 10, 4, true), (4, 12, 5, true),
        (13, 13, 2, false), (10, 15, 3, true), (1, 15, 2, false),
    ];
    let mut out = tile(|x, y| {
        let by = 0.955 + 0.045 * unit(SEED, x, y / 2) + 0.03 * unit(SEED + 1, x, y);
        tone([224.0, 220.0, 210.0], by)
    });
    for (x, y, long, dark) in DASHES {
        for k in 0..long {
            let end = long > 3 && (k == 0 || k == long - 1);
            let c = match (dark, end) {
                (true, true) => mix(DARK, GREY, 0.6),
                (true, false) => DARK,
                (false, _) => GREY,
            };
            out[y * N + (x + k) % N] = tone(c, 0.95 + 0.1 * unit(SEED + 2, x + k, y));
        }
    }
    out
}

/// Long scales, each column of them at its own height, lit on their upper left.
fn spruce_bark() -> Vec<Rgba> {
    const SEED: u32 = 0x5F12;
    const LIGHT: Colour = [150.0, 117.0, 88.0];
    const MID: Colour = [126.0, 97.0, 73.0];
    const DARK: Colour = [88.0, 66.0, 50.0];
    /// Of each column of scales: where it begins, how long its scales are, and from where.
    const COLUMNS: [(usize, usize, usize); 5] =
        [(0, 8, 3), (3, 16, 9), (6, 8, 6), (10, 16, 13), (13, 8, 1)];
    tile(|x, y| {
        let k = COLUMNS.iter().rposition(|c| c.0 <= x).unwrap_or(0);
        let (left, long, from) = COLUMNS[k];
        let right = COLUMNS.get(k + 1).map_or(N, |c| c.0);
        let row = (y + from) % N;
        let (scale, at) = (row / long, row % long);
        let c = if x == right - 1 {
            match often(SEED + 1, k, y / 2, 6) {
                true => DARK,
                false => mix(DARK, MID, 0.6),
            }
        } else if at == long - 1 {
            mix(DARK, MID, 0.25)
        } else if at == 0 || x == left && often(SEED + 2, k, y / 3, 3) {
            LIGHT
        } else {
            mix(MID, LIGHT, 0.5 * unit(SEED + 4, k, scale))
        };
        tone(c, 0.94 + 0.12 * unit(SEED, x, y))
    })
}

/// Grey bark with three furrows that wander, lit on their right.
fn acacia_bark() -> Vec<Rgba> {
    const SEED: u32 = 0xACA1;
    const LIGHT: Colour = [168.0, 153.0, 135.0];
    const MID: Colour = [142.0, 128.0, 112.0];
    const DARK: Colour = [98.0, 80.0, 66.0];
    /// How far a furrow is to the right of its leftmost, row by row.
    const WANDER: [usize; N] = [1, 1, 1, 2, 2, 2, 2, 2, 1, 1, 1, 0, 0, 0, 0, 1];
    let mut out = tile(|x, y| {
        let by = 0.94 + 0.08 * unit(SEED + 1, x, y / 5) + 0.06 * unit(SEED, x, y);
        tone(MID, by)
    });
    for y in 0..N {
        for (k, leftmost) in [1, 6, 12].into_iter().enumerate() {
            let x = (leftmost + WANDER[(y + 6 * k) % N]) % N;
            out[y * N + x] = tone(DARK, 0.95 + 0.1 * unit(SEED, x, y));
            out[y * N + (x + 1) % N] = tone(LIGHT, 0.96 + 0.08 * unit(SEED + 3, x, y));
            if !often(SEED + 2, k, y / 3, 3) {
                out[y * N + (x + N - 1) % N] = tone(mix(DARK, MID, 0.5), 1.0);
            }
        }
    }
    // Short cracks that run out of a furrow and end.
    for (x, y, long) in [(4, 3, 2), (10, 9, 2), (0, 13, 2), (5, 11, 1)] {
        for k in 0..long {
            out[(y + k) % N * N + (x + k) % N] = tone(mix(DARK, MID, 0.35), 1.0);
        }
    }
    out
}

/// Green brown bark with long folds, and moss that hangs down it in streaks.
fn jungle_bark() -> Vec<Rgba> {
    const SEED: u32 = 0x7A61;
    const BASE: Colour = [156.0, 140.0, 110.0];
    const DARK: Colour = [116.0, 102.0, 79.0];
    const LIGHT: Colour = [176.0, 161.0, 130.0];
    const MOSS: Colour = [118.0, 140.0, 80.0];
    /// Per column where its moss begins, and how far it hangs.
    #[rustfmt::skip]
    const STREAKS: [(usize, usize); N] = [
        (1, 5), (0, 7), (15, 4), (0, 0), (9, 4), (8, 7), (8, 6), (10, 3),
        (0, 0), (0, 0), (4, 3), (3, 6), (3, 5), (5, 3), (0, 0), (2, 3),
    ];
    tile(|x, y| {
        let mut by = 0.93 + 0.10 * unit(SEED + 1, x, y / 6) + 0.06 * unit(SEED, x, y);
        let mut c = match x {
            3 | 8 | 14 if often(SEED + 2, x, y / 4, 4) => mix(BASE, DARK, 0.8),
            4 | 9 | 15 if often(SEED + 2, x - 1, y / 4, 4) => mix(BASE, LIGHT, 0.8),
            _ => BASE,
        };
        let (from, long) = STREAKS[x];
        let down = (y + N - from) % N;
        if down < long && hash(SEED + 3, x as u32, y as u32) as usize % 8 >= down {
            c = mix(BASE, MOSS, if down > 0 { 0.95 } else { 0.6 });
            by = 0.9 + 0.2 * unit(SEED + 5, x, y / 2);
        }
        tone(c, by)
    })
}

/// Red bark in upright ridges, with deep grooves between them.
fn giant_bark() -> Vec<Rgba> {
    const SEED: u32 = 0x61A7;
    const RIDGE: Colour = [200.0, 138.0, 102.0];
    const MID: Colour = [178.0, 116.0, 84.0];
    const DARK: Colour = [142.0, 88.0, 64.0];
    const DEEP: Colour = [100.0, 62.0, 47.0];
    /// From groove to groove: deep, dark, mid, ridge.
    const ACROSS: &[u8; N] = b"DmrrmdDmrmdDmrrm";
    tile(|x, y| {
        let c = match ACROSS[x] {
            b'D' if often(SEED + 2, x, y / 3, 4) => DEEP,
            b'D' | b'd' => DARK,
            b'r' if often(SEED + 3, x, (y + 3 * x) % N / 5, 4) => RIDGE,
            _ => MID,
        };
        let fibre = unit(SEED, x, (y + 5 * x) % N / 4);
        tone(c, 0.93 + 0.10 * fibre + 0.05 * unit(SEED + 1, x, y))
    })
}

/// A sapling: a thin trunk under a small crown of its tree's shape, on a clear tile.
pub struct Young {
    /// Light and dark.
    pub trunk: [[u8; 3]; 2],
    /// A leaf in the light, one of the crown, one in its shade.
    pub leaf: [[u8; 3]; 3],
    /// The crown's first row, and from there half of its width row by row.
    pub from: i32,
    pub half: &'static [i32],
}

pub fn sapling(young: &Young) -> Vec<Rgba> {
    let mut s = Sprite::new();
    let [light, leaf, dark] = young.leaf;
    let below = young.from + young.half.len() as i32;
    for y in below - 1..16 {
        s.set(7, y, young.trunk[0]);
        s.set(8, y, young.trunk[1]);
    }
    for (y, &half) in (young.from..).zip(young.half) {
        for x in (8 - half)..(8 + half) {
            let c = if y <= young.from + 2 && (x + y) % 3 != 0 {
                light
            } else if y >= below - 3 && (x + y) % 2 == 0 {
                dark
            } else {
                leaf
            };
            s.set(x, y, c);
        }
    }
    s.0.to_vec()
}

/// The oak's.
pub const OAK: Young = Young {
    trunk: [WOOD_LIGHT, WOOD_DARK],
    leaf: [[112, 176, 72], [76, 140, 52], [48, 98, 40]],
    from: 2,
    half: &[2, 4, 5, 5, 5, 5, 4, 2],
};

/// Every picture of the five trees, by its name.
pub fn pictures() -> Vec<(String, Vec<Rgba>)> {
    let of = |seed, green, shapes, leaves, layer, [dark, span, hue, spark]: [f64; 4]| Foliage {
        seed,
        leaves,
        layer,
        green: linear(green),
        shapes,
        dark,
        span,
        hue,
        spark,
    };
    let young = |trunk, leaf, from, half| Young {
        trunk,
        leaf,
        from,
        half,
    };
    #[rustfmt::skip]
    let kinds = [
        ("birch", birch_bark(),
            rings(0x81C5, [224.0, 203.0, 156.0], [194.0, 168.0, 120.0], [208.0, 203.0, 192.0]),
            of(41, [112, 164, 80], SMALL, 110, 22, [0.64, 0.34, 0.8, 0.10]),
            planks(0x81C6, [222.0, 201.0, 154.0], [176.0, 152.0, 106.0], 0.18),
            young([[226, 222, 212], [150, 142, 132]], [[182, 212, 108], [136, 172, 76], [92, 126, 52]], 1, &[1, 2, 3, 3, 3, 4, 4, 3, 3][..])),
        ("spruce", spruce_bark(),
            rings(0x5F13, [152.0, 114.0, 72.0], [114.0, 82.0, 50.0], [66.0, 48.0, 36.0]),
            of(77, [40, 80, 66], NEEDLE, 96, 16, [0.48, 0.52, 0.6, 0.25]),
            planks(0x5F14, [128.0, 92.0, 57.0], [82.0, 56.0, 34.0], 0.25),
            young([[98, 73, 54], [50, 36, 28]], [[74, 128, 104], [46, 92, 76], [28, 60, 50]], 0, &[1, 1, 2, 1, 2, 3, 2, 3, 4, 3, 5, 6][..])),
        ("acacia", acacia_bark(),
            rings(0xACA2, [192.0, 108.0, 58.0], [150.0, 79.0, 42.0], [106.0, 93.0, 80.0]),
            of(19, [108, 134, 54], FEATHER, 100, 20, [0.60, 0.38, 0.8, 0.18]),
            planks(0xACA3, [188.0, 103.0, 56.0], [134.0, 68.0, 37.0], 0.22),
            young([[146, 130, 111], [76, 58, 46]], [[150, 176, 84], [112, 138, 58], [78, 98, 42]], 3, &[4, 7, 6, 3][..])),
        ("jungle", jungle_bark(),
            rings(0x7A62, [178.0, 130.0, 94.0], [138.0, 95.0, 66.0], [94.0, 81.0, 54.0]),
            of(7, [44, 114, 42], BROAD, 44, 11, [0.55, 0.46, 0.7, 0.25]),
            planks(0x7A63, [174.0, 126.0, 91.0], [122.0, 83.0, 58.0], 0.2),
            young([[132, 118, 82], [76, 65, 44]], [[76, 188, 70], [42, 136, 46], [24, 88, 32]], 2, &[3, 5, 6, 7, 6, 4][..])),
        ("giant", giant_bark(),
            rings(0x61A8, [160.0, 82.0, 57.0], [116.0, 53.0, 38.0], [106.0, 58.0, 42.0]),
            of(23, [66, 100, 44], SPRAY, 84, 14, [0.50, 0.50, 0.9, 0.2]),
            planks(0x61A9, [150.0, 71.0, 50.0], [100.0, 43.0, 32.0], 0.24),
            young([[150, 88, 60], [84, 44, 32]], [[104, 148, 70], [70, 108, 48], [44, 74, 34]], 0, &[2, 3, 4, 3, 5, 6, 5, 4, 5, 3][..])),
    ];
    kinds
        .into_iter()
        .flat_map(|(kind, bark, cut, leaves, planks, young)| {
            [
                (format!("{kind}_log_side"), bark),
                (format!("{kind}_log_top"), cut),
                (format!("{kind}_leaves"), foliage(&leaves)),
                (format!("{kind}_plank"), planks),
                (format!("{kind}_sapling"), sapling(&young)),
            ]
        })
        .collect()
}
