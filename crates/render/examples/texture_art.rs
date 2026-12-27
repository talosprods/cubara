//! The generator for this project's own 16x16 textures.
//!
//! ```bash
//! cargo run -p cubara-render --example texture_art
//! ```
//!
//! Writes into `assets/textures/`. Every image is a pure function of fixed
//! seeds, so running it again reproduces the committed files byte for byte --
//! which is what makes them *ours*: drawn by this code, in this palette, not
//! traced or recoloured from any other game (REQUIREMENTS.md #6).
//!
//! Only textures added after the generator existed live here. The earlier ones
//! (stone, soil, grass, ...) were generated the same way in their own PRs and
//! are not regenerated, so nothing already in a golden image moves.

use std::path::Path;

#[path = "texture_art/trees.rs"]
mod trees;

const N: usize = 16;

type Rgba = [u8; 4];

/// A small, fixed integer hash: the only randomness any texture uses.
fn hash(seed: u32, x: u32, y: u32) -> u32 {
    let mut h = seed
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add(x.wrapping_mul(0x85EB_CA6B))
        .wrapping_add(y.wrapping_mul(0xC2B2_AE35));
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

/// `0.0..1.0` from [`hash`].
fn unit(seed: u32, x: u32, y: u32) -> f32 {
    (hash(seed, x, y) & 0xFFFF) as f32 / 65536.0
}

fn shade(base: [u8; 3], by: f32) -> Rgba {
    let c = |v: u8| (v as f32 * by).round().clamp(0.0, 255.0) as u8;
    [c(base[0]), c(base[1]), c(base[2]), 255]
}

fn save(dir: &Path, name: &str, pixels: &[Rgba]) {
    let mut img = image::RgbaImage::new(N as u32, N as u32);
    for (i, p) in pixels.iter().enumerate() {
        img.put_pixel((i % N) as u32, (i / N) as u32, image::Rgba(*p));
    }
    let path = dir.join(format!("{name}.png"));
    img.save(&path).expect("write texture");
    println!("wrote {}", path.display());
}

/// Rounded stones set in dark mortar. Tiles seamlessly: the stone centres wrap
/// around the edges, so a wall of it has no visible seams.
fn cobble() -> Vec<Rgba> {
    const SEED: u32 = 0x00C0_BB1E;
    const MORTAR: [u8; 3] = [78, 80, 88];
    const STONE: [u8; 3] = [132, 135, 143];
    // Hand-placed centres on the 16x16 tile, so the stones are a pleasing
    // size rather than whatever a random scatter lands on.
    const CENTRES: [(f32, f32); 8] = [
        (2.5, 2.5),
        (9.0, 1.5),
        (14.0, 5.5),
        (5.5, 7.5),
        (11.0, 9.5),
        (1.5, 12.5),
        (7.5, 13.5),
        (14.5, 14.0),
    ];
    let wrap = |d: f32| {
        let d = d.abs();
        d.min(N as f32 - d)
    };
    let mut out = Vec::with_capacity(N * N);
    for y in 0..N {
        for x in 0..N {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut dists: Vec<(f32, usize)> = CENTRES
                .iter()
                .enumerate()
                .map(|(i, &(cx, cy))| {
                    let (dx, dy) = (wrap(px - cx), wrap(py - cy));
                    ((dx * dx + dy * dy).sqrt(), i)
                })
                .collect();
            dists.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (near, cell) = dists[0];
            let edge = dists[1].0 - near;
            let grain = 0.92 + unit(SEED, x as u32, y as u32) * 0.16;
            let p = if edge < 1.1 {
                shade(MORTAR, grain)
            } else {
                // Each stone its own tone, lit a little from the top-left.
                let tone = 0.86 + unit(SEED ^ 0x5EED, cell as u32, 0) * 0.2;
                let (cx, cy) = CENTRES[cell];
                let lit = if (px - cx) + (py - cy) < -1.5 {
                    1.08
                } else {
                    1.0
                };
                let dark_rim = if edge < 1.9 { 0.9 } else { 1.0 };
                shade(STONE, tone * grain * lit * dark_rim)
            };
            out.push(p);
        }
    }
    out
}

const CLEAR: Rgba = [0, 0, 0, 0];

/// A sprite being drawn: opaque pixels on a transparent tile.
struct Sprite([Rgba; N * N]);

impl Sprite {
    fn new() -> Self {
        Self([CLEAR; N * N])
    }

    fn set(&mut self, x: i32, y: i32, c: [u8; 3]) {
        if (0..N as i32).contains(&x) && (0..N as i32).contains(&y) {
            self.0[y as usize * N + x as usize] = [c[0], c[1], c[2], 255];
        }
    }

    fn opaque(&self, x: i32, y: i32) -> bool {
        (0..N as i32).contains(&x)
            && (0..N as i32).contains(&y)
            && self.0[y as usize * N + x as usize][3] != 0
    }

    /// A one-pixel dark rim around everything drawn, so an icon reads against
    /// any slot colour and any other icon beside it.
    fn outlined(mut self) -> Vec<Rgba> {
        const RIM: [u8; 3] = [28, 24, 26];
        let mut rim = Vec::new();
        for y in 0..N as i32 {
            for x in 0..N as i32 {
                let touches = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|(dx, dy)| self.opaque(x + dx, y + dy));
                if !self.opaque(x, y) && touches {
                    rim.push((x, y));
                }
            }
        }
        for (x, y) in rim {
            self.set(x, y, RIM);
        }
        self.0.to_vec()
    }
}

const WOOD_LIGHT: [u8; 3] = [168, 122, 70];
const WOOD_DARK: [u8; 3] = [112, 78, 44];

/// A wooden handle from the bottom-left corner up towards the middle, two
/// pixels thick with the lower edge in shadow.
fn handle(s: &mut Sprite, from: i32, to: i32) {
    for x in from..=to {
        let y = 15 - x;
        s.set(x, y, WOOD_LIGHT);
        s.set(x + 1, y, WOOD_DARK);
    }
}

fn stick() -> Vec<Rgba> {
    let mut s = Sprite::new();
    handle(&mut s, 2, 12);
    s.outlined()
}

/// The head of a pick as a closed crescent: three pixels thick in the middle
/// and two at the points, drawn on one side of the handle and mirrored over it
/// -- (x, y) goes to (15 - y, 15 - x) -- so that its two arms are the same
/// shape (the light may differ by side; the shape may not).
fn pick_head(s: &mut Sprite, head: [u8; 3], light: [u8; 3], dark: [u8; 3]) {
    let spine: Vec<(i32, i32, i32)> = (0i32..=5)
        .map(|t| {
            let curl = ((t as f32 / 5.0).powi(2) * 2.5).round() as i32;
            (10 + t - curl, 5 + t + curl, t)
        })
        .collect();
    for (i, &(x, y, t)) in spine.iter().enumerate() {
        let tip = t >= 4;
        s.set(x, y, if tip { dark } else { light });
        s.set(x, y + 1, if tip { dark } else { head });
        if !tip {
            s.set(x - 1, y + 1, head);
            s.set(x - 1, y + 2, dark);
        }
        if let Some(&(nx, ny, _)) = spine.get(i + 1) {
            // The corner between this step and the next.
            s.set(nx, y, light);
            s.set(x, ny, head);
        }
    }
    // The other arm: the same pixels, mirrored over the handle's line.
    let n = N as i32;
    for y in 0..n {
        for x in 0..n {
            if s.opaque(x, y) {
                let c = s.0[y as usize * N + x as usize];
                let (mx, my) = (n - 1 - y, n - 1 - x);
                if !s.opaque(mx, my) {
                    s.set(mx, my, [c[0], c[1], c[2]]);
                }
            }
        }
    }
}

/// A pickaxe: the handle, and a curved head across it whose colour is the
/// tier -- wood, stone or iron -- lit along its top edge.
fn pick(head: [u8; 3], light: [u8; 3], dark: [u8; 3]) -> Vec<Rgba> {
    let mut s = Sprite::new();
    handle(&mut s, 2, 9);
    // The head runs across the handle's top along (1, 1), and its two ends
    // curl back towards the handle -- along (-1, 1) -- which is what makes it
    // a crescent rather than a straight bar.
    // The head on a sprite of its own, so that mirroring it does not mirror the
    // handle too, then laid over the handle.
    let mut h = Sprite::new();
    pick_head(&mut h, head, light, dark);
    for (dst, src) in s.0.iter_mut().zip(h.0) {
        if src[3] != 0 {
            *dst = src;
        }
    }
    s.outlined()
}

/// The three colours of a head: its body, the light along its top edge and its
/// shadow.
#[derive(Clone, Copy)]
struct Metal {
    head: [u8; 3],
    light: [u8; 3],
    dark: [u8; 3],
}

const WOODEN: Metal = Metal {
    head: WOOD_LIGHT,
    light: [196, 150, 96],
    dark: WOOD_DARK,
};
const COPPER_TOOLS: Metal = Metal {
    head: [214, 104, 50],
    light: [255, 190, 142],
    dark: [122, 48, 22],
};
const DIAMOND_TOOLS: Metal = Metal {
    head: [98, 212, 202],
    light: [240, 255, 252],
    dark: [30, 110, 116],
};
const STONE: Metal = Metal {
    head: [132, 135, 143],
    light: [170, 173, 180],
    dark: [88, 90, 98],
};

/// How steel is told from iron (`docs/ORES_AND_TOOLS.md` §14: nobody may take one
/// for the other). Iron is pale and neutral; every variant of steel is darker and
/// bluer, and differs in what else it has. Chosen with `STEEL_VARIANT=a|b|c`; the
/// shipped art is [`Steel::DEFAULT`], and the others are for pictures that are
/// judged side by side (`shots/tools`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Steel {
    /// Colour alone: the same shapes as iron, dark and cool.
    Colour,
    /// Colour, and a head of its own: a heavier head with a point at each end.
    Head,
    /// Colour, and a bright edge along every lit side.
    Edge,
}

impl Steel {
    const DEFAULT: Steel = Steel::Edge;

    fn from_env() -> Steel {
        match std::env::var("STEEL_VARIANT").as_deref() {
            Ok("a") => Steel::Colour,
            Ok("b") => Steel::Head,
            Ok("c") => Steel::Edge,
            _ => Steel::DEFAULT,
        }
    }

    fn metal(self) -> Metal {
        Metal {
            head: [88, 102, 128],
            light: if self == Steel::Edge {
                [214, 232, 252]
            } else {
                [150, 170, 198]
            },
            dark: [48, 58, 78],
        }
    }
}

/// An axe: the handle, and a blade on its upper side with a straight edge
/// facing out and a lit top.
fn axe(m: Metal) -> Vec<Rgba> {
    let mut s = Sprite::new();
    handle(&mut s, 2, 10);
    // The blade: a wedge wider at its cutting edge (the right), three rows
    // thick at the handle.
    for (i, y) in (2..=8).enumerate() {
        let reach = match i {
            0 | 6 => 1,
            1 | 5 => 3,
            _ => 4,
        };
        for x in (10 - 1)..(10 - 1 + reach + 1) {
            let edge = x == 10 - 1 + reach;
            s.set(
                x,
                y,
                if edge || i == 0 {
                    m.light
                } else if i >= 5 {
                    m.dark
                } else {
                    m.head
                },
            );
        }
    }
    s.outlined()
}

/// A shovel: the handle, and a spade's blade at its top end, with square
/// shoulders and a rounded end, lit along its upper side.
fn shovel(m: Metal) -> Vec<Rgba> {
    let mut s = Sprite::new();
    handle(&mut s, 2, 9);
    for y in 0..N as i32 {
        for x in 0..N as i32 {
            // `along` runs up the handle, `across` over it; the handle and its
            // shadow lie at 15 and 16 across.
            let (along, across) = (x - y, x + y);
            let half = match along {
                2..=8 => 3,
                9 | 10 => 11 - along,
                11 => 1,
                _ => continue,
            };
            if !(15 - half..=16 + half).contains(&across) {
                continue;
            }
            let colour = if across <= 12 || (along >= 10 && across <= 15) {
                m.light
            } else if across >= 18 || along == 2 {
                m.dark
            } else {
                m.head
            };
            s.set(x, y, colour);
        }
    }
    s.outlined()
}

/// A steel pick of the `Head` variant: a heavier head with a point at each end.
fn heavy_pick(m: Metal) -> Vec<Rgba> {
    let mut s = Sprite::new();
    handle(&mut s, 2, 9);
    for t in -6i32..=6 {
        let curl = ((t as f32 / 6.0).powi(2) * 3.0).round() as i32;
        let (x, y) = (10 + t - curl, 5 + t + curl);
        let tip = t.abs() >= 5;
        s.set(x, y, if tip { m.light } else { m.head });
        s.set(x - 1, y + 1, if tip { m.dark } else { m.head });
        s.set(x - 1, y + 2, m.dark);
        if t.abs() <= 3 {
            s.set(x, y - 1, m.light);
            s.set(x - 2, y + 2, m.dark);
        }
    }
    s.outlined()
}

fn steel_pick(v: Steel) -> Vec<Rgba> {
    match v {
        Steel::Head => heavy_pick(v.metal()),
        _ => {
            let m = v.metal();
            pick(m.head, m.light, m.dark)
        }
    }
}

fn steel_ingot(v: Steel) -> Vec<Rgba> {
    let (top, face, shade) = match v {
        Steel::Edge => ([196, 216, 238], [88, 102, 128], [48, 58, 78]),
        _ => ([142, 160, 188], [88, 102, 128], [48, 58, 78]),
    };
    let mut s = Sprite::new();
    for x in 3..=12 {
        s.set(x, 6, top);
    }
    for x in 2..=13 {
        s.set(x, 7, top);
    }
    for y in 8..=10 {
        for x in 2..=13 {
            s.set(x, y, face);
        }
    }
    for x in 2..=13 {
        s.set(x, 11, shade);
    }
    if v == Steel::Edge {
        // The bright edge: down the left end and under the lit top.
        for y in 8..=10 {
            s.set(2, y, [214, 232, 252]);
        }
        s.set(4, 7, [250, 252, 255]);
        s.set(5, 7, [250, 252, 255]);
    } else if v == Steel::Head {
        // A stamped bar: a notch in its face.
        for x in 6..=9 {
            s.set(x, 9, shade);
        }
    }
    s.outlined()
}

/// Plates of iron, riveted at the corners and seamed at the edges.
fn iron_block() -> Vec<Rgba> {
    const SEED: u32 = 0x1809_B10C;
    const PLATE: [u8; 3] = [188, 188, 198];
    const SEAM: [u8; 3] = [96, 96, 108];
    let mut out = Vec::with_capacity(N * N);
    for y in 0..N {
        for x in 0..N {
            let edge = x == 0 || y == 0 || x == N - 1 || y == N - 1;
            let rivet = [(2, 2), (13, 2), (2, 13), (13, 13)].contains(&(x, y));
            let grain = 0.94 + unit(SEED, x as u32, y as u32) * 0.1;
            out.push(if edge {
                shade(SEAM, grain)
            } else if rivet {
                shade([236, 236, 244], 1.0)
            } else {
                // Lit from the top-left a little.
                let lit = 1.05 - (x + y) as f32 * 0.005;
                shade(PLATE, grain * lit)
            });
        }
    }
    out
}

/// The blast furnace, seen from above: dark stone with an iron rim round a
/// round opening.
fn blast_furnace_top() -> Vec<Rgba> {
    const SEED: u32 = 0x0B1A_5701;
    let mut out = Vec::with_capacity(N * N);
    for y in 0..N {
        for x in 0..N {
            let (dx, dy) = (x as f32 + 0.5 - 8.0, y as f32 + 0.5 - 8.0);
            let r = (dx * dx + dy * dy).sqrt();
            let grain = 0.9 + unit(SEED, x as u32, y as u32) * 0.2;
            out.push(if r < 3.6 {
                shade([22, 20, 24], 1.0)
            } else if r < 5.2 {
                shade([150, 150, 162], grain)
            } else if x == 0 || y == 0 || x == N - 1 || y == N - 1 {
                shade([40, 40, 48], grain)
            } else {
                shade([62, 62, 72], grain)
            });
        }
    }
    out
}

/// The blast furnace's side: dark stone, an iron band top and bottom, and an
/// opening that glows.
fn blast_furnace_side() -> Vec<Rgba> {
    const SEED: u32 = 0x0B1A_5702;
    let mut out = Vec::with_capacity(N * N);
    for y in 0..N {
        for x in 0..N {
            let grain = 0.9 + unit(SEED, x as u32, y as u32) * 0.2;
            let band = y <= 1 || y >= 14;
            let mouth = (4..=11).contains(&x) && (6..=12).contains(&y);
            let arch = (5..=10).contains(&x) && y == 5;
            out.push(if band {
                shade(
                    [150, 150, 162],
                    grain * if y == 1 || y == 14 { 0.7 } else { 1.0 },
                )
            } else if mouth || arch {
                // A dark frame round a fire: bright in the middle, red at the rim.
                let inner = (5..=10).contains(&x) && (7..=11).contains(&y);
                if arch || !inner {
                    shade([30, 26, 28], 1.0)
                } else if (6..=9).contains(&x) && (8..=10).contains(&y) {
                    shade([255, 214, 96], grain)
                } else {
                    shade([226, 98, 32], grain)
                }
            } else {
                shade([62, 62, 72], grain)
            });
        }
    }
    out
}

fn iron_ingot() -> Vec<Rgba> {
    const TOP: [u8; 3] = [226, 226, 232];
    const FACE: [u8; 3] = [182, 182, 192];
    const SHADE: [u8; 3] = [128, 128, 140];
    let mut s = Sprite::new();
    // A bar seen from slightly above: a bevelled top, a front face, a shadow.
    for x in 3..=12 {
        s.set(x, 6, TOP);
    }
    for x in 2..=13 {
        s.set(x, 7, TOP);
    }
    for y in 8..=10 {
        for x in 2..=13 {
            s.set(x, y, FACE);
        }
    }
    for x in 2..=13 {
        s.set(x, 11, SHADE);
    }
    // A glint.
    s.set(4, 7, [250, 250, 252]);
    s.set(5, 7, [250, 250, 252]);
    s.outlined()
}

/// A knobbly nugget in four tones: raw metal, or a lump of coal.
fn nugget(seed: u32, tones: [[u8; 3]; 4]) -> Vec<Rgba> {
    // Three overlapping lumps make one knobbly nugget.
    const LUMPS: [(f32, f32, f32); 3] = [(6.5, 8.5, 3.6), (9.5, 7.0, 3.2), (8.5, 10.5, 3.0)];
    let mut s = Sprite::new();
    for y in 0..N as i32 {
        for x in 0..N as i32 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let inside = LUMPS
                .iter()
                .any(|&(cx, cy, r)| (px - cx).powi(2) + (py - cy).powi(2) <= r * r);
            if !inside {
                continue;
            }
            let pick = (hash(seed, x as u32, y as u32) % tones.len() as u32) as usize;
            // Lit from the top-left: the upper pixels lean to the light tones.
            let lit = if px + py < 15.0 { 1.08 } else { 0.9 };
            let [r, g, b, _] = shade(tones[pick], lit);
            s.set(x, y, [r, g, b]);
        }
    }
    s.outlined()
}

/// A little heap of dust, a few grains of it lying loose.
fn dust(seed: u32, tones: [[u8; 3]; 3]) -> Vec<Rgba> {
    let mut s = Sprite::new();
    for y in 6..=12i32 {
        // Wider towards the bottom.
        let half = (y - 5).min(6);
        for x in 8 - half..8 + half {
            let tone = (hash(seed, x as u32, y as u32) % 3) as usize;
            s.set(x, y, tones[tone]);
        }
    }
    for (x, y) in [(4, 5), (11, 4), (13, 8)] {
        s.set(x, y, tones[2]);
    }
    s.outlined()
}

/// A cut stone from the side: a flat crown over a point (`tall` false), or a long
/// one with eight sides (`tall` true). Lit from the left, `light` to `dark`.
fn gem(tall: bool, light: [u8; 3], face: [u8; 3], dark: [u8; 3]) -> Vec<Rgba> {
    let mut s = Sprite::new();
    // Half the width of each row, from the top.
    let rows: &[i32] = if tall {
        &[2, 3, 4, 4, 4, 4, 4, 4, 3, 2]
    } else {
        &[4, 5, 6, 6, 5, 4, 3, 2, 1]
    };
    for (row, &half) in rows.iter().enumerate() {
        let y = 3 + row as i32;
        for x in -half..half {
            let colour = match (row, x) {
                (0, _) => light,
                (_, x) if x < -half / 3 => light,
                (_, x) if x < half / 2 => face,
                _ => dark,
            };
            s.set(8 + x, y, colour);
        }
    }
    s.outlined()
}

/// The rock's own texture in one colour of the table (`cubara_voxel::rock`): stone
/// in another colour, calm enough that a wall of it reads as one band. A fine
/// grain, and beds: each row of texels a touch lighter or darker along its
/// whole width, so a wall shows faint level lines and tiles without a seam.
/// Both stay within a few percent, and the mean stays the table's colour,
/// which is what the far terrain draws the rock with.
fn rock(colour: usize) -> Vec<Rgba> {
    let base = cubara_voxel::rock::ROCKS[colour].srgb;
    let seed = 0xCA_0000 + colour as u32;
    (0..N * N)
        .map(|i| {
            let (x, y) = ((i % N) as u32, (i / N) as u32);
            let bed = 0.97 + 0.06 * unit(seed, N as u32, y);
            let grain = 0.96 + 0.08 * unit(seed, x, y);
            shade(base, bed * grain)
        })
        .collect()
}

/// The leaves of a wood (`docs/BIOMES.md` §8.3): eighty small ones. The seed is the best of
/// 1,200 at showing no pattern in a crown as wide as the view, and the mean is the lone
/// oak's own green, which every form of the tree further out goes by.
fn forest_leaves() -> Vec<Rgba> {
    trees::foliage(&trees::Foliage {
        seed: 939,
        leaves: 80,
        layer: 16,
        // The mean of `oak_leaves`, in linear light.
        green: [0.040154, 0.140566, 0.027255],
        shapes: &[
            &[(0, 0, 1.16), (1, 0, 1.0), (0, 1, 1.0), (1, 1, 0.82)],
            &[
                (1, 0, 1.14),
                (0, 1, 1.08),
                (1, 1, 1.0),
                (2, 1, 0.88),
                (1, 2, 0.8),
            ],
            &[(0, 0, 1.16), (1, 0, 1.06), (1, 1, 0.96), (2, 1, 0.82)],
            &[(1, 0, 1.12), (2, 0, 1.0), (0, 1, 1.02), (1, 1, 0.84)],
            &[(0, 0, 1.14), (0, 1, 1.0), (1, 1, 0.92), (1, 2, 0.8)],
        ],
        dark: 0.5,
        span: 0.5,
        hue: 1.0,
        spark: 0.0,
    })
}

/// How far apart two places of a texture that tiles are along one axis.
fn wrapped(d: f32) -> f32 {
    let d = d.abs();
    d.min(N as f32 - d)
}

/// Quiet sand in `base` (`docs/BIOMES.md` §7.4): a fine grain, four faint wavy lines
/// a shade darker, and a few light grains.
fn sand(base: [u8; 3], seed: u32) -> Vec<Rgba> {
    // How far a line hangs at each texel; it ends where it begins.
    const WAVE: [usize; N] = [0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 1, 0, 0];
    (0..N * N)
        .map(|i| {
            let (x, y) = (i % N, i / N);
            let line = (0..4).any(|k| y == 4 * k + 1 + WAVE[(x + 5 * k + 3 * (k % 2)) % N]);
            let grain = 0.985 + 0.05 * unit(seed, x as u32, y as u32);
            let by = if line {
                0.93
            } else if hash(seed ^ 0x11, x as u32, y as u32).is_multiple_of(31) {
                1.09
            } else {
                1.0
            };
            shade(base, grain * by)
        })
        .collect()
}

/// `n` places of a tile that lie as far apart as twelve tries each make it, so in no
/// rows, and over the edges of the tile. `room` is how much each axis counts in how far
/// apart two of them are.
fn spread(n: usize, room: [f32; 2], seed: u32) -> Vec<[f32; 2]> {
    let mut places: Vec<[f32; 2]> = Vec::new();
    for i in 0..n as u32 {
        let tries = (0..12u32).map(|t| [0, 1].map(|a| unit(seed, i, 100 + 2 * t + a) * N as f32));
        let free = |p: &[f32; 2]| {
            let to = |q: &[f32; 2]| {
                (wrapped(p[0] - q[0]) * room[0]).powi(2) + (wrapped(p[1] - q[1]) * room[1]).powi(2)
            };
            places.iter().map(to).fold(f32::MAX, f32::min)
        };
        let best = tries.max_by(|a, b| free(a).total_cmp(&free(b)));
        places.push(best.expect("twelve tries"));
    }
    places
}

/// Loose stones, `n` of them in `tones` with dark gaps `gap` between: round pebbles,
/// or `broken` ones with corners.
fn stones(n: usize, tones: &[[u8; 3]], gap: [u8; 3], broken: bool, seed: u32) -> Vec<Rgba> {
    let centres = spread(n, [1.0; 2], seed);
    let wide = if broken { 0.6 } else { 0.55 };
    (0..N * N)
        .map(|i| {
            let (x, y) = (i % N, i / N);
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut near: Vec<(f32, usize)> = centres
                .iter()
                .map(|c| {
                    let (dx, dy) = (wrapped(px - c[0]), wrapped(py - c[1]));
                    if broken {
                        0.55 * dx.max(dy) + 0.45 * (dx + dy)
                    } else {
                        (dx * dx + dy * dy).sqrt()
                    }
                })
                .zip(0..)
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            let grain = 0.95 + 0.1 * unit(seed, x as u32, y as u32);
            if near[1].0 - near[0].0 < wide {
                return shade(gap, grain);
            }
            // Each stone its own tone, lit from the top-left.
            let stone = near[0].1;
            let tone = tones[hash(seed ^ 0x5EED, stone as u32, 0) as usize % tones.len()];
            let half = N as f32 / 2.0;
            let from = |p: f32, c: f32| (p - c + 1.5 * N as f32) % N as f32 - half;
            let lit = match from(px, centres[stone][0]) + from(py, centres[stone][1]) {
                d if d < -1.0 => 1.08,
                d if d > 1.6 => 0.9,
                _ => 1.0,
            };
            shade(tone, grain * lit)
        })
        .collect()
}

/// What lies loose on a canyon's floor (`cubara_voxel::rock::LOOSE`).
fn loose(k: usize) -> Vec<Rgba> {
    let table = cubara_voxel::rock::LOOSE[k];
    let seed = 0xCD_0001 + k as u32;
    match table.texture {
        "gravel" => {
            let tones = [
                [152, 144, 133],
                [140, 133, 124],
                [130, 124, 116],
                [168, 161, 150],
                [146, 120, 98],
                [122, 117, 111],
            ];
            stones(17, &tones, [100, 93, 86], false, seed)
        }
        // The canyon's own rock, broken: its warm bands, a little greyer.
        "rubble" => {
            let tones = [
                [188, 126, 98],
                [174, 120, 96],
                [160, 106, 84],
                [178, 130, 106],
                [152, 106, 86],
                [170, 112, 86],
            ];
            stones(9, &tones, [118, 74, 58], true, seed + 0x10)
        }
        // Plates of dried mud, the cracks between them dark.
        "cracked_mud" => {
            let tones = [
                [164, 108, 80],
                [156, 102, 75],
                [170, 114, 84],
                [150, 98, 72],
            ];
            stones(7, &tones, [88, 54, 42], false, seed + 0x20)
        }
        _ => sand(table.srgb, seed),
    }
}

/// **A quiet floor of short strokes** (`docs/BIOMES.md` §7.4): straw, needles, the wet
/// streaks of mud. Strokes hardly lighter or darker than the ground they lie on, spread
/// evenly: what stands out in a tile stands out once a block in a field of it, in rows.
struct Floor {
    /// Each texel of the ground is somewhere between these two.
    ground: [[u8; 3]; 2],
    tones: &'static [[u8; 3]],
    strokes: usize,
    /// How long a stroke may be, in texels, and which ways it may lie.
    lengths: &'static [i32],
    ways: &'static [[i32; 2]],
    /// How much each axis counts in how far apart two strokes lie.
    room: [f32; 2],
    grain: f32,
    seed: u32,
}

fn floor(f: &Floor) -> Vec<Rgba> {
    let grain = |at: f32| 1.0 - f.grain / 2.0 + f.grain * at;
    let mut out: Vec<Rgba> = (0..N * N)
        .map(|i| {
            let (x, y) = ((i % N) as u32, (i / N) as u32);
            let t = unit(f.seed ^ 0x11, x, y);
            let [a, b] = f.ground;
            let mixed = [0, 1, 2].map(|c| f32::from(a[c]) * (1.0 - t) + f32::from(b[c]) * t);
            shade(mixed.map(|v| v.round() as u8), grain(unit(f.seed, x, y)))
        })
        .collect();
    let places = spread(f.strokes, f.room, f.seed ^ 0x22);
    for (k, [x, y]) in (0u32..).zip(places) {
        let pick = |n: usize, of: u32| hash(f.seed ^ 0x33, k, of) as usize % n;
        let [dx, dy] = f.ways[pick(f.ways.len(), 0)];
        let tone = f.tones[pick(f.tones.len(), 2)];
        for step in 0..f.lengths[pick(f.lengths.len(), 1)] {
            let at = |from: f32, by: i32| (from as i32 + by * step).rem_euclid(N as i32) as usize;
            let by = 0.97 + 0.06 * unit(f.seed ^ 0x44, k, step as u32);
            out[at(y, dy) * N + at(x, dx)] = shade(tone, by);
        }
    }
    out
}

/// The side of a turf: soil, and `top` hanging over it in a ragged fringe, `least` to
/// `least + more` texels deep, its shadow under it.
fn fringed(top: &[Rgba], least: u32, more: u32, seed: u32) -> Vec<Rgba> {
    const SOIL: [[u8; 3]; 4] = [[105, 67, 42], [110, 65, 45], [100, 72, 43], [104, 69, 45]];
    (0..N * N)
        .map(|i| {
            let (x, y) = ((i % N) as u32, (i / N) as u32);
            let deep = least + hash(seed ^ 0x66, x, 0) % (more + 1);
            if y < deep {
                let [r, g, b, _] = top[i];
                return shade([r, g, b], if y + 1 == deep { 0.9 } else { 1.0 });
            }
            let tone = SOIL[hash(seed ^ 0x77, x, y) as usize % SOIL.len()];
            let clod = if hash(seed ^ 0x88, x, y).is_multiple_of(37) {
                0.8
            } else {
                0.94 + 0.12 * unit(seed ^ 0x99, x, y)
            };
            shade(tone, clod * if y == deep { 0.86 } else { 1.0 })
        })
        .collect()
}

/// Blades that stand up or lean a little to one side.
const BLADES: &[[i32; 2]] = &[[0, -1], [0, -1], [1, -1], [-1, -1]];
/// Strokes that lie every way.
const CROSSED: &[[i32; 2]] = &[[1, 0], [0, 1], [1, 1], [1, -1]];

/// The steppe's grass: hay, well away from the desert's sand, with a few blades that are
/// still green.
const STRAW: Floor = Floor {
    ground: [[179, 171, 96], [170, 162, 91]],
    tones: &[
        [194, 186, 111],
        [188, 180, 105],
        [158, 151, 80],
        [164, 157, 84],
        [137, 157, 68],
    ],
    strokes: 42,
    lengths: &[2, 2, 3],
    ways: BLADES,
    room: [1.0; 2],
    grain: 0.05,
    seed: 0xD3,
};

/// The plain grass of the fields, the grassland and a swamp's meadow: a soft, muted green,
/// quiet under the trees.
const GRASS: Floor = Floor {
    ground: [[117, 150, 58], [111, 142, 54]],
    tones: &[
        [128, 164, 63],
        [122, 156, 60],
        [100, 128, 49],
        [106, 135, 52],
    ],
    seed: 0xD3,
    ..STRAW
};

/// The savanna's grass: a warm gold, well away from the desert's pale sand.
const SAVANNA: Floor = Floor {
    ground: [[192, 155, 74], [183, 146, 69]],
    tones: &[
        [209, 174, 92],
        [203, 166, 84],
        [169, 133, 62],
        [177, 140, 66],
    ],
    strokes: 44,
    lengths: &[2, 3, 3],
    seed: 0xD7,
    ..STRAW
};

/// The rainforest's: a deep emerald, and quiet, so that it does not flicker near by.
const JUNGLE: Floor = Floor {
    ground: [[57, 119, 45], [55, 115, 43]],
    tones: &[[65, 129, 50], [62, 125, 48], [49, 108, 40], [52, 111, 41]],
    strokes: 46,
    lengths: &[2, 3],
    grain: 0.025,
    seed: 0xB3,
    ..STRAW
};

/// The floor of the giant forest: deep moss, with leaves that fell ([`LITTER`]).
const MOSS: Floor = Floor {
    ground: [[80, 108, 50], [72, 99, 46]],
    tones: &[[92, 121, 56], [87, 115, 54], [65, 91, 43], [70, 96, 45]],
    strokes: 48,
    lengths: &[2, 3],
    ways: CROSSED,
    seed: 0xA5,
    ..STRAW
};
/// Few and dull: more and brighter ones were confetti, the same on every block.
const LITTER: &[Fleck] = &[
    Fleck(4, [2, 1], [122, 94, 48], 0x9A),
    Fleck(3, [1, 2], [108, 80, 42], 0x9B),
    Fleck(5, [1, 1], [112, 112, 56], 0x9C),
];

/// The tundra's lichen: a pale, greyish sage in a quiet mottle of two ([`PALE_LICHEN`]).
const LICHEN: Floor = Floor {
    ground: [[146, 148, 106], [138, 142, 102]],
    tones: &[
        [158, 161, 118],
        [153, 154, 110],
        [131, 136, 96],
        [136, 139, 100],
    ],
    strokes: 36,
    lengths: &[1, 2, 2],
    ways: CROSSED,
    grain: 0.05,
    seed: 0x66,
    ..STRAW
};
/// The paler of the two, the same strokes.
const PALE_LICHEN: Floor = Floor {
    ground: [[158, 160, 122], [150, 153, 116]],
    tones: &[
        [170, 172, 134],
        [163, 166, 128],
        [140, 144, 108],
        [146, 148, 112],
    ],
    ..LICHEN
};

/// The tundra's heath, late in summer: a russet shade of twigs, sprigs of calm berry red in
/// it ([`sprigged`]) and the sage ground showing between them ([`opened`]), so that from near
/// by it is low plants and no red clay.
const HEATH: Floor = Floor {
    ground: [[118, 58, 50], [128, 66, 54]],
    tones: &[[96, 50, 44], [144, 57, 50], [134, 72, 58], [154, 61, 52]],
    strokes: 46,
    lengths: &[2, 3],
    ways: &[[0, -1], [1, -1], [-1, -1]],
    grain: 0.05,
    seed: 0x74,
    ..STRAW
};

/// `floor` with thirty sprigs on it: a lit leaf at the top, two or three leaves under it, the
/// lowest in shade, and a dark stem.
fn sprigged(mut floor: Vec<Rgba>) -> Vec<Rgba> {
    const LEAVES: [[u8; 3]; 3] = [[190, 68, 58], [175, 58, 52], [194, 82, 60]];
    const STEM: [u8; 3] = [86, 44, 40];
    for (k, [x, y]) in (0u32..).zip(spread(30, [1.0, 1.3], 0x37)) {
        let red = LEAVES[k as usize % LEAVES.len()];
        let wide = cell(k, 1, 7) < 0.5;
        let lit = u32::from(cell(k, 2, 7) < 0.5);
        let mut set = |a: u32, b: u32, tone: [u8; 3], by: f32| {
            let at = (y as usize + b as usize) % N * N + (x as usize + a as usize) % N;
            floor[at] = shade(tone, by * (0.95 + 0.1 * cell(a + 4, b + 4, k)));
        };
        set(lit, 0, red, 1.16);
        set(0, 1, red, 1.0);
        set(1, 1, red, if wide { 1.04 } else { 0.8 });
        if wide {
            set(2, 1, red, 0.84);
        }
        set(1 - lit, 2, STEM, 1.0);
    }
    floor
}

/// `floor` with six small ragged openings in which the tundra's own sage shows.
fn opened(mut floor: Vec<Rgba>) -> Vec<Rgba> {
    const SAGE: [[u8; 3]; 3] = [[146, 148, 106], [138, 142, 102], [131, 136, 96]];
    const SHAPES: [&[[i32; 2]]; 3] = [
        &[[0, 0], [1, 0], [0, 1], [-1, 1]],
        &[[0, 0], [1, 0], [1, 1], [2, 1]],
        &[[0, 0], [0, 1], [1, 1], [1, 0], [2, 0]],
    ];
    let n = N as i32;
    for (k, [x, y]) in spread(6, [1.0; 2], 0x5B).into_iter().enumerate() {
        for (j, [a, b]) in SHAPES[k % SHAPES.len()].iter().enumerate() {
            let at = (y as i32 + b).rem_euclid(n) * n + (x as i32 + a).rem_euclid(n);
            floor[at as usize] = shade(SAGE[(k + j) % SAGE.len()], 1.0);
        }
    }
    floor
}

/// A number in `0..1` of a cell of a coarse lattice, for [`mottled`].
fn cell(x: u32, y: u32, seed: u32) -> f32 {
    let sum = x * 73 + y * 151 + seed * 977 + 13;
    let mut v = sum.wrapping_mul(2654435761);
    v ^= v >> 15;
    v = v.wrapping_mul(2246822519);
    v ^= v >> 13;
    v as f32 / 4294967296.0
}

/// `under` with soft, ragged patches of `over`, half a tile wide and wrapping with it.
fn mottled(under: &[Rgba], over: &[Rgba]) -> Vec<Rgba> {
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    (0..N * N)
        .map(|i| {
            let (x, y) = ((i % N) as u32, (i / N) as u32);
            let half = (N / 2) as u32;
            let (xi, yi) = (x / half, y / half);
            let u = ease((x % half) as f32 / half as f32);
            let w = ease((y % half) as f32 / half as f32);
            let at = |a: u32, b: u32| cell(a % 2, b % 2, 3);
            let soft = (at(xi, yi) * (1.0 - u) + at(xi + 1, yi) * u) * (1.0 - w)
                + (at(xi, yi + 1) * (1.0 - u) + at(xi + 1, yi + 1) * u) * w;
            let t = ((soft - 0.55) * 1.4 + 0.5 + (cell(x, y, 9) - 0.5) * 0.5).clamp(0.0, 1.0);
            let mix = |c: usize| f32::from(under[i][c]) * (1.0 - t) + f32::from(over[i][c]) * t;
            [0, 1, 2, 3].map(|c| mix(c).round() as u8)
        })
        .collect()
}

/// The meadow above the trees: short, fresh mountain grass.
const ALPINE: Floor = Floor {
    ground: [[104, 156, 92], [97, 147, 87]],
    tones: &[
        [114, 171, 100],
        [109, 162, 95],
        [87, 131, 79],
        [92, 139, 83],
    ],
    strokes: 48,
    lengths: &[1, 2, 2],
    seed: 0xC3,
    ..STRAW
};
/// The meadow's flowers, two texels by two, so that one is still seen ten blocks off: two
/// daisies with a yellow corner and a yellow flower, in no row or column of one another's.
/// Few: a drift repeats the tile, and many stood in a grid of dots.
const FLOWERS: &[(usize, usize, [u8; 3])] = &[
    (3, 3, [240, 242, 230]),
    (4, 3, [240, 242, 230]),
    (3, 4, [240, 242, 230]),
    (4, 4, [236, 206, 64]),
    (11, 9, [236, 206, 64]),
    (12, 9, [216, 182, 50]),
    (11, 10, [216, 182, 50]),
    (12, 10, [236, 206, 64]),
    (7, 13, [240, 242, 230]),
    (8, 13, [236, 206, 64]),
    (7, 14, [216, 222, 208]),
    (8, 14, [240, 242, 230]),
];

/// `floor` with [`FLOWERS`] in it.
fn flowering(mut floor: Vec<Rgba>) -> Vec<Rgba> {
    for &(x, y, tone) in FLOWERS {
        floor[y * N + x] = shade(tone, 1.0);
    }
    floor
}

/// The floor of a needle wood: short needles across each other in dark brown and a darker
/// one, and a green one here and there.
const NEEDLES: Floor = Floor {
    ground: [[75, 63, 45], [66, 55, 40]],
    tones: &[[90, 77, 54], [85, 72, 50], [55, 46, 35], [60, 50, 37]],
    strokes: 44,
    lengths: &[2, 3],
    ways: CROSSED,
    room: [1.0; 2],
    grain: 0.07,
    seed: 0xE3,
};
const GREEN_NEEDLES: &[Fleck] = &[
    Fleck(7, [2, 1], [84, 112, 50], NEEDLES.seed ^ 0x55),
    Fleck(4, [1, 2], [76, 101, 46], NEEDLES.seed ^ 0x56),
    Fleck(5, [2, 1], [128, 94, 60], NEEDLES.seed ^ 0x57),
];

/// What lies strewn over a floor: how many, how wide and high, their tone, and the seed of
/// their places.
struct Fleck(usize, [usize; 2], [u8; 3], u32);

fn strewn(mut floor: Vec<Rgba>, flecks: &[Fleck]) -> Vec<Rgba> {
    for &Fleck(count, [wide, high], tone, seed) in flecks {
        for [x, y] in spread(count, [1.0; 2], seed) {
            for k in 0..wide * high {
                let (x, y) = (x as usize + k % wide, y as usize + k / wide);
                floor[y % N * N + x % N] = shade(tone, 1.0);
            }
        }
    }
    floor
}

/// Wet ground: smooth and dark, flat streaks on it that are lighter and cooler where water
/// stands.
const MUD: Floor = Floor {
    ground: [[76, 64, 54], [70, 58, 49]],
    tones: &[[82, 72, 64], [84, 75, 68], [67, 55, 46], [70, 58, 48]],
    strokes: 20,
    lengths: &[3, 4, 5],
    ways: &[[1, 0]],
    room: [0.7, 1.3],
    grain: 0.04,
    seed: 0xF5,
};

/// A torch as an item: the stick, the charred cloth round its end, and a flame
/// that points up out of it, hot in the middle.
fn torch_icon() -> Vec<Rgba> {
    let mut s = Sprite::new();
    handle(&mut s, 2, 8);
    for y in 5..=7 {
        for x in 8..=10 {
            let thread = (x - y) % 3 == 1;
            s.set(x, y, if thread { [74, 60, 52] } else { [44, 35, 32] });
        }
    }
    // Row by row from the tip down: the flame, its hot part, its core.
    type Run = (i32, i32);
    const NONE: Run = (16, 0);
    const ROWS: [[Run; 3]; 6] = [
        [(12, 12), NONE, NONE],
        [(11, 12), (11, 11), NONE],
        [(10, 13), (11, 12), NONE],
        [(9, 13), (10, 12), (11, 11)],
        [(9, 13), (10, 12), (11, 11)],
        [(11, 12), (11, 11), NONE],
    ];
    const HOT: [[u8; 3]; 3] = [[240, 112, 28], [255, 184, 58], [255, 236, 160]];
    for (y, runs) in ROWS.iter().enumerate() {
        for (&(from, to), tone) in runs.iter().zip(HOT) {
            for x in from..=to {
                s.set(x, y as i32 + 1, tone);
            }
        }
    }
    s.outlined()
}

/// Charcoal: a piece of a branch burnt black, its bark still in ridges, with ash
/// in them. Coal is a round lump.
fn charcoal() -> Vec<Rgba> {
    const TONES: [[u8; 3]; 3] = [[30, 26, 26], [46, 40, 38], [66, 58, 54]];
    const ASH: [u8; 3] = [92, 84, 78];
    let mut s = Sprite::new();
    for y in 0..N as i32 {
        for x in 0..N as i32 {
            // Twice how far along it, from the bottom left, and how far across.
            let (along, across) = (x + 15 - y, x - (15 - y));
            if !(7..=23).contains(&along) || across.abs() > 4 {
                continue;
            }
            // Ridges along it, lit from the top left.
            let ridge = (across + 4) / 2;
            let tone = TONES[[1, 2, 1, 0, 0][ridge as usize]];
            let ash = (along + ridge) % 5 == 0;
            s.set(x, y, if ash { ASH } else { tone });
        }
    }
    s.outlined()
}

/// The stick of a torch's model (`cubara_render::torch`): a light and a dark
/// column by turns, so that the two that make a side of it have a lit edge.
fn torch_wood() -> Vec<Rgba> {
    let tone = |x: u32, _: u32| if x % 2 == 1 { WOOD_LIGHT } else { WOOD_DARK };
    grained(0x0012_0A30, 0.08, tone)
}

/// The cloth round its end, charred, a thread of it still showing here and there.
fn torch_wrap() -> Vec<Rgba> {
    let thread = |x: u32, y: u32| (x + y).is_multiple_of(4);
    let tone = |x, y| {
        if thread(x, y) {
            [78, 62, 52]
        } else {
            [46, 37, 33]
        }
    };
    grained(0x0012_0A31, 0.1, tone)
}

/// Its flame: hot down the middle of each side, and redder at the tip. It is
/// drawn in the lamps' own colour, which makes it warmer still.
fn torch_flame() -> Vec<Rgba> {
    let tone = |x: u32, y: u32| match (matches!(x % 4, 0 | 3), y < 5) {
        (true, false) => [255, 238, 160],
        (true, true) => [255, 206, 96],
        (false, false) => [255, 172, 58],
        (false, true) => [250, 136, 38],
    };
    grained(0x0012_0A32, 0.03, tone)
}

/// A whole tile of `tone`, each texel up to `by` lighter or darker.
fn grained(seed: u32, by: f32, tone: impl Fn(u32, u32) -> [u8; 3]) -> Vec<Rgba> {
    let texels = (0..N as u32).flat_map(|y| (0..N as u32).map(move |x| (x, y)));
    texels
        .map(|(x, y)| shade(tone(x, y), 1.0 - by + 2.0 * by * unit(seed, x, y)))
        .collect()
}

/// The colour of each ore's lumps, by the ore's texture, and how far their lit edge
/// goes to white: coal's farther, or that edge would be its rock's own colour. Iron ore is not among them:
/// it keeps the texture it has until the world lays it in its rock.
const LUMPS: [(&str, [u8; 3], f32); 6] = [
    ("emerald_ore", [16, 150, 72], 0.25),
    ("power_ore", [255, 24, 24], 0.25),
    ("copper_ore", [176, 66, 8], 0.25),
    ("coal_ore", [6, 6, 8], 0.45),
    ("gold_ore", [255, 250, 190], 0.25),
    ("diamond_ore", [24, 170, 214], 0.25),
];

/// An ore: its rock's own texture, with four lumps in it, one in each quarter of the
/// tile. Lit from the top-left as the nuggets are: a light edge there, a dark one
/// below right.
fn ore(rock_index: usize, lump: [u8; 3], lit: f32) -> Vec<Rgba> {
    let seed = 0xCB_0000 + rock_index as u32;
    let mut out = rock(rock_index);
    let light = lump.map(|v| (f32::from(v) + f32::from(255 - v) * lit) as u8);
    let dark = lump.map(|v| (f32::from(v) * 0.6) as u8);
    for quarter in 0..4u32 {
        // Lumps of 4 texels across with their corners off, one of them moved in or
        // out, so that no two lie alike.
        let at = |axis: u32| 1 + (hash(seed, quarter, axis) % 4) as usize;
        let (x0, y0) = (
            at(0) + 8 * (quarter % 2) as usize,
            at(1) + 8 * (quarter / 2) as usize,
        );
        let extra = hash(seed, quarter, 2) % 4;
        let inside = |x: i32, y: i32| {
            let corner = matches!((x, y), (0, 0) | (3, 0) | (0, 3) | (3, 3));
            let kept = [(0, 0), (3, 0), (0, 3), (3, 3)][extra as usize] == (x, y);
            (0..4).contains(&x) && (0..4).contains(&y) && (!corner || kept)
        };
        for (x, y) in (0..16)
            .map(|i| (i % 4, i / 4))
            .filter(|&(x, y)| inside(x, y))
        {
            let colour = if x + y < 2 {
                light
            } else if x + y > 3 && (x == 3 || y == 3) {
                dark
            } else {
                lump
            };
            let (px, py) = (x0 + x as usize, y0 + y as usize);
            out[py * N + px] = [colour[0], colour[1], colour[2], 255];
        }
    }
    out
}

// Copper, gold, gems and coal (`ORES_AND_TOOLS.md` steps 5 and 6) are drawn texel
// by texel: a row of letters a row of texels, `.` for none, the colours in a
// palette beside them. Their tools are not: a tool has one shape, whatever it
// is made of, and the metal is its colour.

/// The colour each letter of a drawing stands for.
type Palette = &'static [(u8, [u8; 3])];

const COPPER: Palette = &[
    (b'M', [222, 108, 52]),
    (b'L', [255, 172, 112]),
    (b'D', [146, 60, 28]),
    (b'W', [255, 224, 190]),
];
const GOLD: Palette = &[
    (b'M', [240, 188, 24]),
    (b'L', [255, 238, 120]),
    (b'D', [168, 112, 4]),
    (b'W', [255, 252, 220]),
];
const COPPER_BLOCK_TONES: Palette = &[
    (b'M', [214, 104, 52]),
    (b'm', [200, 94, 46]),
    (b'L', [252, 160, 104]),
    (b'D', [132, 54, 26]),
    (b'W', [255, 214, 180]),
];
const GOLD_BLOCK_TONES: Palette = &[
    (b'M', [236, 184, 22]),
    (b'm', [222, 168, 16]),
    (b'L', [255, 236, 112]),
    (b'D', [164, 108, 4]),
    (b'W', [255, 252, 220]),
];
const COAL_BLOCK_TONES: Palette = &[
    (b'M', [30, 30, 36]),
    (b'D', [10, 10, 14]),
    (b'L', [96, 110, 136]),
    (b'W', [196, 216, 244]),
];
const DIAMOND_BLOCK_TONES: Palette = &[
    (b'M', [112, 214, 196]),
    (b'm', [84, 188, 176]),
    (b'L', [186, 250, 234]),
    (b'D', [42, 134, 136]),
    (b'W', [244, 255, 253]),
];
const EMERALD_BLOCK_TONES: Palette = &[
    (b'M', [32, 168, 84]),
    (b'm', [22, 136, 68]),
    (b'L', [118, 228, 156]),
    (b'D', [10, 86, 44]),
    (b'W', [214, 255, 228]),
];
const COAL_TONES: Palette = &[
    (b'M', [30, 30, 36]),
    (b'D', [12, 12, 16]),
    (b'L', [92, 108, 134]),
    (b'W', [200, 220, 248]),
];

const COPPER_BLOCK: [&str; 16] = [
    "LLLLLLLDLLLLLLLD",
    "LMMMMmmDLMMMmMMD",
    "LMMmMmMDLmMMMMMD",
    "LmMWDmmDLMmWDMMD",
    "LmMDDMMDLMMDDmmD",
    "LmMMMMmDLMMMMMMD",
    "LMMMmMMDLMmmMMmD",
    "DDDDDDDDDDDDDDDD",
    "LLLLLLLDLLLLLLLD",
    "LMMMMMMDLMMmMMMD",
    "LMMMMMmDLMmMmMMD",
    "LMMWDMMDLMMWDMMD",
    "LMmDDMmDLMMDDMMD",
    "LMmMMMMDLMmMmMMD",
    "LmMMMMmDLMMmmMMD",
    "DDDDDDDDDDDDDDDD",
];

const GOLD_BLOCK: [&str; 16] = [
    "LLLLLLLLLLLLLLLL",
    "LmmMMMMMMmMMmMMD",
    "LmMMmMMMmMMMMMMD",
    "LMMDDDDDDDDDDMmD",
    "LMMDMMLLMmMMLMMD",
    "LMMDMLLMmMMMLmmD",
    "LMmDLLMmMMMMLmMD",
    "LMMDLMmMMMMMLMmD",
    "LMMDMmMMMMMMLmMD",
    "LMMDmMMMMMMMLMMD",
    "LMMDMMMMMMMMLMMD",
    "LMMDMMMMMMMMLMmD",
    "LMmDLLLLLLLLLmMD",
    "LmMMmMMmMMMMMmMD",
    "LmMMmMMmmmmmMMMD",
    "LDDDDDDDDDDDDDDD",
];

const COAL_BLOCK: [&str; 16] = [
    "DDDDDDDDDDDDDDDD",
    "DMMMLDDDMMMMMDDD",
    "DMMWMMDDMMWLMMDD",
    "DMMMMMDDMMMMMMMD",
    "DDMMMDDDDMMMMMDD",
    "DDDDDDLLDDDDDDDD",
    "DDDMMMMMMDDDMMLD",
    "DDMMWLMMMMDMMWMD",
    "DMMMMMMMMDDMMMMD",
    "DMMMMMMDDDDMMMDD",
    "DDMMMDDDDDDDDDDD",
    "DDDDDDDMMMMDDDMM",
    "DMLMDDMMWLMMDDMM",
    "DMMMDDMMMMMMDDMD",
    "DDMDDDDMMMMDDDDD",
    "DDDDDDDDDDDDDDDD",
];

const DIAMOND_BLOCK: [&str; 16] = [
    "WWWWWWWWWWWWWWWW",
    "WLLLLLLDLMMMMMMD",
    "WLLLLLDLMLMMMMMD",
    "WLLLLDLLMMLMMMMD",
    "WLLLDLLLMMMLMMMD",
    "WLLDLLLLMMMMLMMD",
    "WLDLLLLWLMMMMLMD",
    "WDLLLLWWLLMMMMLD",
    "WDMMMMLLLLmmmmDD",
    "WMDMMMMLLmmmmDmD",
    "WMMDMMMMmmmmDmmD",
    "WMMMDMMMmmmDmmmD",
    "WMMMMDMMmmDmmmmD",
    "WMMMMMDMmDmmmmmD",
    "WMMMMMMDDmmmmmmD",
    "WDDDDDDDDDDDDDDD",
];

const EMERALD_BLOCK: [&str; 16] = [
    "DDDLLLLLLLLLLDDD",
    "DDMMMMMMMMMMMMDD",
    "DMMMMMMMMMMMMmmD",
    "LMMDDDDDDDDDLmmD",
    "LMMDMMMMMMMMLmmD",
    "LMMDMWWMMMMMLmmD",
    "LMMDMWMMMMMmLmmD",
    "LMMDMMMMMMmmLmmD",
    "LMMDMMMMMmmmLmmD",
    "LMMDMMMMmmmmLmmD",
    "LMMDMMMmmmmmLmmD",
    "LMMDMMmmmmmmLmmD",
    "LMMLLLLLLLLLLmmD",
    "DMmmmmmmmmmmmmmD",
    "DDmmmmmmmmmmmmDD",
    "DDDDDDDDDDDDDDDD",
];

const COPPER_INGOT: [&str; 16] = [
    "................",
    "................",
    "................",
    "................",
    "................",
    "....LLLLLLLL....",
    "...LWWLLLLLLL...",
    "..LLLLLLLLLLLL..",
    "..MMMMMMMMMMMM..",
    "..MMDMMMMMMDMM..",
    "...DDDDDDDDDD...",
    "................",
    "................",
    "................",
    "................",
    "................",
];

const GOLD_INGOT: [&str; 16] = [
    "................",
    "................",
    "................",
    "................",
    ".....LLLLLL.....",
    "....LWWLLLLL....",
    "....LLLLLLLL....",
    "...MMMMMMMMMM...",
    "...MMMDDDDMMM...",
    "..MMMMDLLDMMMM..",
    "..MMMMMMMMMMMM..",
    ".DDDDDDDDDDDDDD.",
    "................",
    "................",
    "................",
    "................",
];

const COAL: [&str; 16] = [
    "................",
    "................",
    "................",
    "................",
    "......LLL.......",
    "....LLMMWL......",
    "...LMWMMMDLL....",
    "...LMMMMDMMWM...",
    "...MMMMDMMMMMD..",
    "...DMMDMMMMMDD..",
    "....DDLMWMMDD...",
    ".....MMMMMDD....",
    "......DDDD......",
    "................",
    "................",
    "................",
];

/// Draws `rows` onto `s`; a `.` leaves what is there.
fn draw(s: &mut Sprite, rows: &[&str; N], palette: Palette) {
    for (y, row) in rows.iter().enumerate() {
        for (x, letter) in row.bytes().enumerate().filter(|&(_, c)| c != b'.') {
            let (_, colour) = palette
                .iter()
                .find(|(l, _)| *l == letter)
                .unwrap_or_else(|| panic!("no colour for {}", letter as char));
            s.set(x as i32, y as i32, *colour);
        }
    }
}

/// An ingot or a lump: the drawing alone, with the icons' dark rim.
fn drawn(rows: &[&str; N], palette: Palette) -> Vec<Rgba> {
    let mut s = Sprite::new();
    draw(&mut s, rows, palette);
    s.outlined()
}

/// A block's face: the drawing fills the tile, with no rim.
fn face(rows: &[&str; N], palette: Palette) -> Vec<Rgba> {
    let mut s = Sprite::new();
    draw(&mut s, rows, palette);
    s.0.to_vec()
}

/// What a chest is made of (`shots/chest`): the same frame, lid seam and latch,
/// in three looks that are judged side by side. `CHEST_VARIANT=a|b|c`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Chest {
    /// The wall's own planks, framed in dark wood.
    Plain,
    /// The same planks, and a band of copper round the lid and the latch.
    Copper,
    /// A darker wood than the planks it stands against.
    Dark,
}

impl Chest {
    const DEFAULT: Chest = Chest::Dark;

    fn from_env() -> Chest {
        match std::env::var("CHEST_VARIANT").as_deref() {
            Ok("a") => Chest::Plain,
            Ok("b") => Chest::Copper,
            Ok("c") => Chest::Dark,
            _ => Chest::DEFAULT,
        }
    }

    fn wood(self) -> [u8; 3] {
        match self {
            Chest::Dark => [120, 81, 45],
            _ => [176, 132, 76],
        }
    }

    fn frame(self) -> [u8; 3] {
        match self {
            Chest::Dark => [61, 38, 19],
            _ => [96, 62, 30],
        }
    }
}

/// One face of the chest: boards, a frame round the edge, a seam a third of the
/// way down where the lid meets the body, a latch under it, and for the copper
/// variant a band over the seam and a plate on the latch.
fn chest_face(variant: Chest, top: bool) -> Vec<Rgba> {
    const SEED: u32 = 0x0C4E_5701;
    const COPPER: [u8; 3] = [214, 112, 62];
    const COPPER_DARK: [u8; 3] = [150, 70, 34];
    let mut out = Vec::with_capacity(N * N);
    for y in 0..N {
        for x in 0..N {
            let grain = 0.92 + unit(SEED, x as u32 / 3, y as u32) * 0.16;
            let edge = x == 0 || y == 0 || x == N - 1 || y == N - 1;
            let inner_edge = x == 1 || y == 1 || x == N - 2 || y == N - 2;
            let mut px = if edge {
                shade(variant.frame(), 1.0)
            } else if inner_edge {
                shade(variant.frame(), 1.25)
            } else if top {
                // The lid from above: boards running across.
                let seam = y % 5 == 0;
                shade(variant.wood(), if seam { 0.78 } else { grain })
            } else {
                // The side: boards standing up.
                let seam = x % 5 == 0;
                shade(variant.wood(), if seam { 0.78 } else { grain })
            };
            if !top {
                let lid_seam = y == 5;
                let latch = (7..=8).contains(&x) && (4..=8).contains(&y);
                if lid_seam {
                    px = shade(variant.frame(), 0.8);
                }
                if variant == Chest::Copper {
                    let band = (y == 4 || y == 6) && !edge;
                    let plate = (6..=9).contains(&x) && (3..=9).contains(&y);
                    if plate {
                        px = shade(COPPER, if x == 6 || y == 9 { 0.7 } else { grain });
                    } else if band {
                        px = shade(COPPER_DARK, grain);
                    }
                }
                // A light row under the rim, so the lid reads as a lid.
                if y == 6 && !edge && !inner_edge {
                    px = shade(variant.wood(), 1.3);
                }
                // The latch, with a one-pixel light edge on its lit sides.
                if latch {
                    px = shade([200, 200, 210], 1.0);
                }
                if (x == 6 && (4..=8).contains(&y)) || (y == 3 && (6..=9).contains(&x)) {
                    px = shade([236, 236, 244], 1.0);
                }
                // Iron corners: three pixels along each edge of the frame.
                let (cx, cy) = (x.min(N - 1 - x), y.min(N - 1 - y));
                if (cx == 0 && cy <= 2) || (cy == 0 && cx <= 2) {
                    px = shade([150, 150, 162], if cx + cy == 0 { 1.0 } else { 0.85 });
                }
            }
            out.push(px);
        }
    }
    out
}

fn main() {
    // `TEXTURE_OUT` writes elsewhere, for the variants of `shots/tools`.
    let dir = std::env::var_os("TEXTURE_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/textures"));
    save(&dir, "cobble", &cobble());
    for (k, table) in cubara_voxel::rock::ROCKS.iter().enumerate() {
        save(&dir, table.texture, &rock(k));
        let texture = table.ore.map(|ore| ore.trim_start_matches("cubara:"));
        for (name, lump, lit) in LUMPS.iter().filter(|lumps| Some(lumps.0) == texture) {
            save(&dir, name, &ore(k, *lump, *lit));
        }
    }

    for (k, table) in cubara_voxel::rock::LOOSE.iter().enumerate() {
        save(&dir, table.texture, &loose(k));
    }
    // The lands' own grounds (`docs/BIOMES.md` §7.4).
    // A deep fringe on the side: from below one sees more side than top, and a hill has to
    // have its land's colour from there too.
    let turf = |name: &str, f: &Floor, flecks: &[Fleck], [least, more]: [u32; 2]| {
        let top = strewn(floor(f), flecks);
        let side = fringed(&top, least, more, f.seed);
        save(&dir, &format!("{name}_side"), &side);
        save(&dir, &format!("{name}_top"), &top);
    };
    turf("dry_grass", &STRAW, &[], [8, 4]);
    turf("grass", &GRASS, &[], [8, 4]);
    turf("savanna_grass", &SAVANNA, &[], [8, 4]);
    turf("jungle_grass", &JUNGLE, &[], [8, 5]);
    turf("forest_moss", &MOSS, LITTER, [8, 4]);
    turf("alpine_grass", &ALPINE, &[], [8, 3]);
    turf("podzol", &NEEDLES, GREEN_NEEDLES, [2, 1]);
    save(&dir, "mud", &floor(&MUD));
    // The tundra's two: their sides hang as their tops do.
    let lichen = mottled(&floor(&LICHEN), &floor(&PALE_LICHEN));
    let heath = opened(sprigged(floor(&HEATH)));
    for (name, top) in [("tundra_lichen", lichen), ("tundra_heath", heath)] {
        save(&dir, &format!("{name}_side"), &fringed(&top, 8, 3, 0x64));
        save(&dir, &format!("{name}_top"), &top);
    }
    // Flowers are never on a side: their block's sides are the meadow's own.
    save(&dir, "alpine_flowers_top", &flowering(floor(&ALPINE)));

    // Item icons: sprites on a transparent tile, named `item_<item>` so no
    // block can ever pick one up as a face texture by accident.
    save(&dir, "forest_leaves", &forest_leaves());
    save(&dir, "oak_sapling", &trees::sapling(&trees::OAK));
    for (name, picture) in trees::pictures() {
        save(&dir, &name, &picture);
    }
    save(&dir, "item_stick", &stick());
    save(&dir, "item_torch", &torch_icon());
    save(&dir, "item_charcoal", &charcoal());
    save(&dir, "torch_wood", &torch_wood());
    save(&dir, "torch_wrap", &torch_wrap());
    save(&dir, "torch_flame", &torch_flame());
    save(
        &dir,
        "item_wooden_pick",
        &pick(WOOD_LIGHT, [196, 150, 96], WOOD_DARK),
    );
    save(
        &dir,
        "item_stone_pick",
        &pick([132, 135, 143], [170, 173, 180], [88, 90, 98]),
    );
    save(
        &dir,
        "item_iron_pick",
        &pick([200, 200, 208], [238, 238, 244], [140, 140, 150]),
    );
    save(&dir, "item_iron_ingot", &iron_ingot());
    // Step 1 and 2 of ORES_AND_TOOLS.md: an axe and a shovel for wood and
    // stone, steel (`STEEL_VARIANT=a|b|c` picks how it differs from iron), the
    // block of iron and the blast furnace.
    save(&dir, "item_wooden_axe", &axe(WOODEN));
    save(&dir, "item_wooden_shovel", &shovel(WOODEN));
    save(&dir, "item_stone_axe", &axe(STONE));
    save(&dir, "item_stone_shovel", &shovel(STONE));
    let steel = Steel::from_env();
    save(&dir, "item_steel_ingot", &steel_ingot(steel));
    save(&dir, "item_steel_pick", &steel_pick(steel));
    save(&dir, "item_steel_axe", &axe(steel.metal()));
    save(&dir, "item_steel_shovel", &shovel(steel.metal()));
    save(&dir, "iron_block", &iron_block());
    save(&dir, "blast_furnace_top", &blast_furnace_top());
    save(&dir, "blast_furnace_side", &blast_furnace_side());
    // Step 3: the chest (`CHEST_VARIANT=a|b|c` picks its look).
    let chest = Chest::from_env();
    save(&dir, "chest_top", &chest_face(chest, true));
    save(&dir, "chest_side", &chest_face(chest, false));
    let raw_iron = [
        [118, 74, 40],
        [163, 110, 62],
        [196, 142, 88],
        [128, 118, 112],
    ];
    save(&dir, "item_raw_iron", &nugget(0x0012_0A1E, raw_iron));
    let raw_copper = [[150, 62, 24], [196, 92, 44], [226, 128, 74], [92, 132, 108]];
    save(&dir, "item_raw_copper", &nugget(0x0012_0A1F, raw_copper));
    let raw_gold = [
        [178, 126, 24],
        [222, 176, 48],
        [250, 218, 104],
        [140, 122, 96],
    ];
    save(&dir, "item_raw_gold", &nugget(0x0012_0A20, raw_gold));
    save(&dir, "item_coal", &drawn(&COAL, COAL_TONES));
    let power = [[150, 10, 14], [214, 20, 24], [255, 74, 60]];
    save(&dir, "item_power_dust", &dust(0x0012_0A22, power));
    // Steps 5 and 6: copper with its tools, gold, the diamond tools and the
    // blocks of coal, copper, gold, diamond and emerald.
    save(&dir, "item_copper_ingot", &drawn(&COPPER_INGOT, COPPER));
    save(&dir, "item_gold_ingot", &drawn(&GOLD_INGOT, GOLD));
    for (name, m) in [("copper", COPPER_TOOLS), ("diamond", DIAMOND_TOOLS)] {
        save(
            &dir,
            &format!("item_{name}_pick"),
            &pick(m.head, m.light, m.dark),
        );
        save(&dir, &format!("item_{name}_axe"), &axe(m));
        save(&dir, &format!("item_{name}_shovel"), &shovel(m));
    }
    save(
        &dir,
        "copper_block",
        &face(&COPPER_BLOCK, COPPER_BLOCK_TONES),
    );
    save(&dir, "gold_block", &face(&GOLD_BLOCK, GOLD_BLOCK_TONES));
    save(&dir, "coal_block", &face(&COAL_BLOCK, COAL_BLOCK_TONES));
    save(
        &dir,
        "diamond_block",
        &face(&DIAMOND_BLOCK, DIAMOND_BLOCK_TONES),
    );
    save(
        &dir,
        "emerald_block",
        &face(&EMERALD_BLOCK, EMERALD_BLOCK_TONES),
    );
    save(
        &dir,
        "item_diamond",
        &gem(false, [210, 255, 244], [120, 226, 212], [44, 150, 150]),
    );
    save(
        &dir,
        "item_emerald",
        &gem(true, [132, 236, 168], [36, 180, 92], [12, 112, 56]),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pick's head, as a shape, is its own mirror over the handle (the
    /// regression: one arm was a checkerboard with holes in its outline).
    #[test]
    fn a_picks_head_is_its_own_mirror_over_the_handle() {
        let mut s = Sprite::new();
        pick_head(&mut s, [1, 2, 3], [4, 5, 6], [7, 8, 9]);
        let n = N as i32;
        let mut count = 0;
        for y in 0..n {
            for x in 0..n {
                assert_eq!(
                    s.opaque(x, y),
                    s.opaque(n - 1 - y, n - 1 - x),
                    "({x}, {y}) has no mirror"
                );
                count += s.opaque(x, y) as usize;
            }
        }
        assert!(count > 20, "the head is drawn at all");
    }
}
