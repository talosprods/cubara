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

/// A shovel: the handle, and a rounded blade at its top end.
fn shovel(m: Metal) -> Vec<Rgba> {
    let mut s = Sprite::new();
    handle(&mut s, 2, 9);
    // The blade, a rounded spade whose axis is the handle's (1, -1).
    for (dx, dy, c) in [
        (0, 0, m.light),
        (1, -1, m.light),
        (-1, -1, m.head),
        (0, -1, m.head),
        (1, 0, m.head),
        (2, -2, m.light),
        (0, -2, m.head),
        (-1, -2, m.dark),
        (1, -2, m.head),
        (2, -1, m.dark),
        (-1, 0, m.dark),
        (-2, -1, m.dark),
        (3, -3, m.light),
        (2, -3, m.head),
        (1, -3, m.head),
        (0, -3, m.dark),
        (3, -2, m.dark),
        (4, -4, m.light),
        (3, -4, m.head),
        (2, -4, m.dark),
        (4, -3, m.dark),
    ] {
        s.set(10 + dx - 1, 5 + dy + 3, c);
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

/// Loose stones, `n` of them in `tones` with dark gaps `gap` between: round pebbles,
/// or `broken` ones with corners. They lie as far apart as twelve tries each make
/// it, so in no rows, and over the edges of the tile.
fn stones(n: usize, tones: &[[u8; 3]], gap: [u8; 3], broken: bool, seed: u32) -> Vec<Rgba> {
    let mut centres: Vec<[f32; 2]> = Vec::new();
    for i in 0..n as u32 {
        let tries = (0..12u32).map(|t| [0, 1].map(|a| unit(seed, i, 100 + 2 * t + a) * N as f32));
        let room = |p: &[f32; 2]| {
            let to = |q: &[f32; 2]| wrapped(p[0] - q[0]).powi(2) + wrapped(p[1] - q[1]).powi(2);
            centres.iter().map(to).fold(f32::MAX, f32::min)
        };
        let best = tries.max_by(|a, b| room(a).total_cmp(&room(b)));
        centres.push(best.expect("twelve tries"));
    }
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

/// A sapling: a thin trunk and a small crown of leaves on a transparent tile.
/// The block draws it as two crossed pictures; the item shows it flat.
fn sapling() -> Vec<Rgba> {
    let mut s = Sprite::new();
    const LEAF: [u8; 3] = [76, 140, 52];
    const LEAF_LIGHT: [u8; 3] = [112, 176, 72];
    const LEAF_DARK: [u8; 3] = [48, 98, 40];
    // The trunk, from the ground up.
    for y in 9..16 {
        s.set(7, y, WOOD_LIGHT);
        s.set(8, y, WOOD_DARK);
    }
    // The crown: a rough round of leaves, lit at the top, shaded below.
    for y in 2..10 {
        let half = match y {
            2 | 9 => 2,
            3 | 8 => 4,
            _ => 5,
        };
        for x in (8 - half)..(8 + half) {
            let c = if y <= 4 && (x + y) % 3 != 0 {
                LEAF_LIGHT
            } else if y >= 7 && (x + y) % 2 == 0 {
                LEAF_DARK
            } else {
                LEAF
            };
            s.set(x, y, c);
        }
    }
    s.0.to_vec()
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

/// Noise along a row that comes round again at the tile's edge: a value every
/// `step` texels, smooth between them, each row's set off by its own.
fn along(seed: u32, x: usize, row: usize, step: usize) -> f32 {
    let at = (x + hash(seed ^ 0x0FF5, row as u32, 0) as usize) % N;
    let t = (at % step) as f32 / step as f32;
    let knot = at / step;
    let [a, b] = [knot, (knot + 1) % (N / step)].map(|k| unit(seed, k as u32, row as u32));
    a + (b - a) * (t * t * (3.0 - 2.0 * t))
}

/// Streaks along x, a texel or two wide. Each row is three quarters evened
/// out, so none stands out: a river of the tile would show it as a band a
/// block apart.
fn streaks(seed: u32) -> Vec<f32> {
    let mut out = Vec::with_capacity(N * N);
    for y in 0..N {
        let row: [f32; N] = std::array::from_fn(|x| {
            along(seed, x, y, 8) * 0.85
                + along(seed ^ 0x71, x, y, 4) * 0.15
                + along(seed ^ 0x55, x, y / 2, 8) * 0.35
                + unit(seed ^ 0xAA, x as u32, y as u32) * 0.05
        });
        let mean = row.iter().sum::<f32>() / N as f32;
        out.extend(row.map(|v| v - mean * 0.75));
    }
    out
}

/// Where each value stands among all of them, the lowest at 0.
fn ranks(values: &[f32]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|&a, &b| values[a].total_cmp(&values[b]).then(a.cmp(&b)));
    let mut rank = vec![0; values.len()];
    for (place, i) in order.into_iter().enumerate() {
        rank[i] = place;
    }
    rank
}

/// The tile of water that runs (`docs/WATER_FLOW.md` 7.3), once for each foam
/// it can have: streaks along x, which the shader turns downstream, and in
/// the alpha where foam lies -- on a few of the streaks where a river grows
/// wild, on nearly all of the tile at a fall's foot, and always where it lay
/// with less.
///
/// `tones` are its colours from dark to light, each with how many of the 256
/// texels it has: a count and not a threshold, so that the tile's mean is
/// known beforehand. It is the still water's, because a river is the colour
/// of the lake it runs into (`the_flow_tile_is_the_water_tiles_colour`).
fn water_flow(tones: [([u8; 3], usize); 4]) -> [Vec<Rgba>; 3] {
    // Of the first 600 seeds one with long streaks that shows little of the
    // tile coming round again.
    const SEED: u32 = 128;
    /// How many texels foam covers whole, and how many beside those half.
    const COVER: [(usize, usize); 3] = [(12, 40), (64, 56), (170, 40)];
    let light = streaks(SEED);
    let other = streaks(SEED ^ 0xF0A);
    let foam: Vec<f32> = light
        .iter()
        .zip(&other)
        .map(|(l, o)| l * 0.7 + o * 0.3)
        .collect();
    let tones: Vec<[u8; 3]> = tones
        .into_iter()
        .flat_map(|(tone, texels)| std::iter::repeat_n(tone, texels))
        .collect();
    let (light, foam) = (ranks(&light), ranks(&foam));
    COVER.map(|(whole, half)| {
        let texels = light.iter().zip(&foam);
        texels
            .map(|(&tone, &foam)| {
                let [r, g, b] = tones[tone];
                // How many texels are likelier to have foam than this one.
                let before = N * N - 1 - foam;
                let foam = if before < whole {
                    255
                } else if before < whole + half {
                    128
                } else {
                    0
                };
                [r, g, b, foam]
            })
            .collect()
    })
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

    // Item icons: sprites on a transparent tile, named `item_<item>` so no
    // block can ever pick one up as a face texture by accident.
    save(&dir, "oak_sapling", &sapling());
    save(&dir, "item_stick", &stick());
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
    let coal = [[26, 26, 30], [42, 42, 48], [62, 62, 70], [34, 32, 36]];
    save(&dir, "item_coal", &nugget(0x0012_0A21, coal));
    let power = [[150, 10, 14], [214, 20, 24], [255, 74, 60]];
    save(&dir, "item_power_dust", &dust(0x0012_0A22, power));
    save(
        &dir,
        "item_diamond",
        &gem(false, [190, 242, 252], [92, 206, 236], [36, 138, 190]),
    );
    save(
        &dir,
        "item_emerald",
        &gem(true, [132, 236, 168], [36, 180, 92], [12, 112, 56]),
    );

    // Water that runs, and the same with more contrast (`--water-look
    // tile=strong`).
    for (name, tones) in [
        (
            "water_flow",
            [
                ([35, 91, 155], 66),
                ([43, 101, 168], 104),
                ([53, 112, 179], 62),
                ([72, 134, 200], 24),
            ],
        ),
        (
            "water_flow_strong",
            [
                ([24, 77, 143], 72),
                ([36, 95, 164], 100),
                ([54, 119, 188], 58),
                ([92, 157, 218], 26),
            ],
        ),
    ] {
        for (foam, tile) in (1..).zip(water_flow(tones)) {
            save(&dir, &format!("{name}_{foam}"), &tile);
        }
    }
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
