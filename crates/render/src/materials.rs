//! Texture array + per-block texture-layer resolution.
//!
//! Builds a `texture_2d_array` from the registry's texture names — 16×16
//! tiles, one layer per name, magnified nearest (pixel art) and minified
//! trilinearly through a full mip chain, matching
//! `docs/PHASE1_ARCHITECTURE.md` §11. Each name loads `{textures_dir}/
//! {name}.png` (block 1.4c's original art, `assets/textures/`); a name with
//! no matching file falls back to a flat, deterministically-derived
//! placeholder colour, so a registry entry a texture file hasn't caught up
//! to yet still renders as *something* distinct rather than failing to load.

use std::collections::HashMap;
use std::path::Path;

use cubara_voxel::{BlockRegistry, WaterLook};

use crate::water::WaterPaint;

const TILE_SIZE: u32 = 16;
const TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Mip levels per tile: 16×16 down to 1×1 inclusive.
const MIP_LEVELS: u32 = TILE_SIZE.ilog2() + 1;

/// Maps a texture *name* (as authored in a material's `faces`) to its
/// texture-array layer. Keyed by name rather than `BlockId` because face
/// selection already happened by the time this is consulted -- the mesher
/// resolves a quad's `(BlockId, Face)` to a texture name via the registry's
/// `Sided`/`All` data (block 1.4b), and this is the last step, turning that
/// name into a GPU layer index.
pub struct TextureLayers {
    layer_of: HashMap<String, u32>,
}

impl TextureLayers {
    pub fn layer_of(&self, name: &str) -> u32 {
        self.layer_of.get(name).copied().unwrap_or(0)
    }

    /// The same deterministic name → layer mapping [`build`] produces,
    /// without needing a GPU device to get it. `build`'s own mapping is a
    /// pure function of `registry.texture_names()`'s sorted order (see its
    /// doc comment) with no GPU calls mixed in, so this and a `build`'s
    /// worth of texture array agree on every layer number by construction —
    /// for a caller that needs to resolve `tex_layer` per quad (mesh a node)
    /// before, or entirely without, building the actual texture array: e.g.
    /// `cubara-app`'s mesh-worker pool (which must stay `wgpu`-free,
    /// `ARCHITECTURE.md` §1), or a headless test meshing ahead of a separate
    /// `render_arena` call that builds its own array later.
    pub fn from_registry(registry: &BlockRegistry) -> Self {
        Self {
            layer_of: name_to_layer(registry),
        }
    }
}

/// Every texture name the registry references, mapped to its layer, in the
/// same sorted order [`BlockRegistry::texture_names`] returns — deterministic,
/// so the mapping doesn't depend on `HashMap` iteration order anywhere
/// upstream. The one place this number is decided; both [`build`] and
/// [`TextureLayers::from_registry`] call this rather than each computing
/// their own copy.
fn name_to_layer(registry: &BlockRegistry) -> HashMap<String, u32> {
    registry
        .texture_names()
        .iter()
        .enumerate()
        .map(|(i, &n)| (n.to_string(), i as u32))
        .collect()
}

/// A deterministic placeholder colour for a texture name — stands in for real
/// art (block 1.4c). Hashing the name, rather than a hand-picked table, keeps
/// this generic: it works for any material a data file adds, not just
/// today's three.
/// The same deterministic colour as [`placeholder_color`], as linear floats --
/// for a caller that needs a stand-in swatch rather than a texture, e.g. the
/// hotbar drawing an item that has no art yet.
///
/// Shares `placeholder_color`'s hash on purpose: an item and a block of the
/// same name get the same colour, so a stone block in the world and a stone
/// item in the hotbar read as the same material even before either has art.
pub fn swatch_color(name: &str) -> [f32; 3] {
    let [r, g, b] = placeholder_color(name);
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

fn placeholder_color(name: &str) -> [u8; 3] {
    let mut hash: u32 = 2166136261; // FNV-1a offset basis
    for b in name.bytes() {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    // Three separated bytes of the hash, each folded into the upper half of
    // 0..255 so tiles read as distinct, reasonably bright colours rather than
    // a muddy dark cluster.
    let r = 128 + (hash & 0x7F) as u8;
    let g = 128 + ((hash >> 8) & 0x7F) as u8;
    let b = 128 + ((hash >> 16) & 0x7F) as u8;
    [r, g, b]
}

/// A plain tile of a [`swatch_color`], for an item with no art.
pub fn swatch_tile(color: [f32; 3]) -> Vec<u8> {
    solid_tile(color.map(|c| (c * 255.0).round() as u8))
}

fn solid_tile(color: [u8; 3]) -> Vec<u8> {
    let [r, g, b] = color;
    (0..TILE_SIZE * TILE_SIZE)
        .flat_map(|_| [r, g, b, 255])
        .collect()
}

/// The sRGB transfer function, both directions.
///
/// [`TEXTURE_FORMAT`] is `Rgba8UnormSrgb`, so a tile's bytes are *encoded*
/// values, not light. Box-filtering them directly -- the obvious way to build
/// a mip -- averages in the wrong space and comes out visibly darker than the
/// surface it is standing in for, which reads as the terrain dimming with
/// distance. Decode to linear, average there, re-encode.
pub(crate) fn srgb_to_linear(b: u8) -> f32 {
    let c = b as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> u8 {
    let v = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// One 2×2 box-filter step: `src` is `size`×`size` RGBA8, the result is half
/// that on each axis. RGB is averaged in linear light (see [`srgb_to_linear`]);
/// alpha is already linear and is averaged as-is.
fn downsample(src: &[u8], size: u32) -> Vec<u8> {
    let half = size / 2;
    let mut out = Vec::with_capacity((half * half * 4) as usize);
    for y in 0..half {
        for x in 0..half {
            let mut rgb = [0f32; 3];
            let mut alpha = 0f32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let i = (((y * 2 + dy) * size + (x * 2 + dx)) * 4) as usize;
                    for (c, acc) in rgb.iter_mut().enumerate() {
                        *acc += srgb_to_linear(src[i + c]);
                    }
                    alpha += src[i + 3] as f32;
                }
            }
            out.extend_from_slice(&[
                linear_to_srgb(rgb[0] / 4.0),
                linear_to_srgb(rgb[1] / 4.0),
                linear_to_srgb(rgb[2] / 4.0),
                (alpha / 4.0).round() as u8,
            ]);
        }
    }
    out
}

/// The full mip chain for one tile, level 0 (the source) first.
///
/// Generated on the CPU rather than with a GPU blit pass: the tiles are 16×16
/// and this runs once at startup, so the whole chain for every layer is a few
/// microseconds of work -- and doing it here keeps it a pure function that
/// unit tests can check, instead of something only observable by rendering.
fn mip_chain(base: Vec<u8>) -> Vec<Vec<u8>> {
    let mut levels = vec![base];
    let mut size = TILE_SIZE;
    while size > 1 {
        let next = downsample(levels.last().expect("chain is never empty"), size);
        size /= 2;
        levels.push(next);
    }
    debug_assert_eq!(levels.len() as u32, MIP_LEVELS);
    levels
}

/// The texture whose own features are only for near by: the alpine flowers. Every block of
/// a drift has the same ones, so from a middle distance they were a grid of dots.
const FADED_TEXTURE: &str = "alpine_flowers_top";
/// How much of its difference from the mean colour each smaller picture of
/// [`FADED_TEXTURE`] keeps, from level 1 on; the levels after the last keep none. Chosen, not
/// derived. PROVISIONAL.
const FADED_KEEP: [f32; 1] = [0.5];

/// Draws every level of `chain` below the first towards the tile's mean colour, in linear
/// light ([`FADED_KEEP`]).
fn fade_mips(chain: &mut [Vec<u8>]) {
    let mean = linear_mean(&chain[0]);
    for (level, data) in chain.iter_mut().enumerate().skip(1) {
        let keep = FADED_KEEP.get(level - 1).copied().unwrap_or(0.0);
        for texel in data.as_chunks_mut::<4>().0 {
            for c in 0..3 {
                let own = srgb_to_linear(texel[c]);
                texel[c] = linear_to_srgb(mean[c] + (own - mean[c]) * keep);
            }
        }
    }
}

/// **A diagnostic recolouring of the ground's textures** (issue #493: the
/// owner chooses a soil colour from screenshots of candidates). The default
/// changes nothing -- the game's colours are its texture files, as authored.
///
/// It is applied in [`load_tile`], the one place a texture's bytes are read:
/// the texture array (the voxels at every level of detail, through its
/// mips) and [`mean_color_in`] (the far terrain's colours) both get their
/// texels from there, so a variant cannot colour one of them and not the
/// others (#423).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Palette {
    /// The colour bare soil averages to, as sRGB bytes; `None` leaves the
    /// textures as they are. See [`recolour_soil`].
    pub soil: Option<[u8; 3]>,
    /// The trees are those of a world of woods, as the game's: the models are made of
    /// [`StructureRegistry::in_a_wood`](cubara_voxel::StructureRegistry::in_a_wood), and
    /// their leaves have the shades of [`LEAF_GREENS`].
    pub wood: bool,
    /// ...and each land has a ground of its own, as the game's: the grass keeps its green,
    /// which under one forest over all of the land is a floor of moss.
    pub lands: bool,
}

impl Palette {
    /// **What the game draws its world in**: the trees and the grounds of its ten lands.
    /// (The default is the old land of the picture tests, with its one ground and its
    /// small oak.)
    pub const GAME: Self = Self {
        soil: None,
        wood: true,
        lands: true,
    };

    /// `--dirt-color RRGGBB`: six hex digits, with or without a leading `#`.
    pub fn parse_soil(text: &str) -> Option<[u8; 3]> {
        let hex = text.strip_prefix('#').unwrap_or(text);
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some([byte(0)?, byte(2)?, byte(4)?])
    }
}

/// The texture that is bare soil, whose mean a [`Palette`] moves.
const SOIL_TEXTURE: &str = "soil";
/// The textures with soil in them: the soil itself, and the grass block's
/// side, which is soil under a green edge.
const SOIL_TEXTURES: [&str; 2] = [SOIL_TEXTURE, "grass_side"];

/// The mean of an RGBA8 tile's colour, in linear light.
fn linear_mean(tile: &[u8]) -> [f32; 3] {
    let mut sum = [0f32; 3];
    let texels = tile.len() / 4;
    for texel in tile.as_chunks::<4>().0 {
        for (c, acc) in sum.iter_mut().enumerate() {
            *acc += srgb_to_linear(texel[c]);
        }
    }
    sum.map(|c| c / texels as f32)
}

/// Recolour the soil texels of `tile` so that a tile whose mean is
/// `soil_mean` (linear) comes to average `target` (sRGB): each channel is
/// multiplied, in linear light, by what takes the one to the other, so the
/// texture keeps its grain and only its colour moves.
///
/// A soil texel is one with more red than green. That is every texel of
/// `soil.png`, and of `grass_side.png` the soil and the brownish texels
/// where the green edge dips into it -- never the green ones, which a
/// multiply fitted to brown would turn grey.
fn recolour_soil(tile: &mut [u8], soil_mean: [f32; 3], target: [u8; 3]) {
    let scale: [f32; 3] =
        std::array::from_fn(|c| srgb_to_linear(target[c]) / soil_mean[c].max(1e-6));
    for texel in tile.as_chunks_mut::<4>().0 {
        if texel[0] > texel[1] {
            for c in 0..3 {
                texel[c] = linear_to_srgb(srgb_to_linear(texel[c]) * scale[c]);
            }
        }
    }
}

/// `assets/textures/{name}.png` as a 16x16 RGBA tile, for the HUD's item icons,
/// or `None` if there is no such file.
///
/// Quiet about a missing file, unlike [`load_tile`]: a block with no art is a
/// gap worth a warning, but most items are *expected* to have no icon of their
/// own and to borrow their block's instead, so the caller tries several names.
pub fn load_icon(name: &str) -> Option<Vec<u8>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/textures");
    if !dir.join(format!("{name}.png")).exists() {
        return None;
    }
    load_tile(&dir, name, &Palette::default())
}

/// The average colour of the texture `name`, in linear light -- what a patch
/// of that material looks like from far enough away that its texels are
/// smaller than a pixel (the far terrain, `docs/PROPOSAL_FAR_VIEW.md`).
/// Averaged in linear light for the same reason [`downsample`] is. `None`
/// when there is no such texture.
pub fn mean_color(name: &str) -> Option<[f32; 3]> {
    mean_color_in(name, &Palette::default())
}

/// [`mean_color`] under `palette`: the mean of the very texels the texture
/// array is given under it ([`load_tile`]).
pub fn mean_color_in(name: &str, palette: &Palette) -> Option<[f32; 3]> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/textures");
    let file = name.split('~').next().unwrap_or(name);
    if !dir.join(format!("{file}.png")).exists() {
        return None;
    }
    Some(linear_mean(&load_tile(&dir, name, palette)?))
}

/// `{textures_dir}/{name}.png` as raw RGBA8 tile bytes, or `None` if the file
/// doesn't exist or isn't exactly [`TILE_SIZE`]-square -- either way, the
/// caller falls back to a placeholder rather than failing to start, since a
/// registry entry can outpace the art that names it (a data file adding a
/// material is meant to need no code change, per #54; it just won't have
/// real art until someone draws it).
///
/// Recoloured by `palette` where it asks ([`Palette`]); the default returns
/// the file's own bytes.
fn load_tile(textures_dir: &Path, name: &str, palette: &Palette) -> Option<Vec<u8>> {
    // `oak_leaves~2`: the leaves in that shade of green.
    let (file, shade) = name.split_once('~').unwrap_or((name, "0"));
    let drawn = match file {
        "oak_leaves" if palette.wood => LEAF_TILE,
        _ => file,
    };
    let is_leaves = palette.wood && file.ends_with("_leaves");
    let mut tile = read_tile(textures_dir, drawn)?;
    if palette.wood {
        let of_leaves = shade.parse().ok().and_then(|k: usize| LEAF_GREENS.get(k));
        match file {
            _ if is_leaves => tint(&mut tile, *of_leaves?),
            "oak_log_side" => tint(&mut tile, WOOD_BARK),
            // (Of the grass block's side the green edge, not the soil.)
            "grass_top" | "grass_side" if !palette.lands => {
                for texel in tile.as_chunks_mut::<4>().0 {
                    if texel[1] > texel[0] {
                        tint(texel, WOOD_GRASS);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(target) = palette.soil {
        if SOIL_TEXTURES.contains(&name) {
            let soil_mean = linear_mean(&read_tile(textures_dir, SOIL_TEXTURE)?);
            recolour_soil(&mut tile, soil_mean, target);
        }
    }
    Some(tile)
}

/// **The shades of green of a wood's leaves**, each [`LEAF_TILE`] times this in
/// linear light: as it is, warm, cool, deep. A tree has one of them, in blocks and as a
/// model alike, and together they are the texture's own green in the mean, which is what
/// a wood far away shows. And after those the dark under the crowns, as a wood's edge
/// shows it from afar between its trunks. PROVISIONAL.
const LEAF_GREENS: [[f32; 3]; cubara_voxel::LEAF_SHADES + 1] = [
    [1.0, 1.0, 1.0],
    [1.62, 1.2, 0.92],
    [0.72, 0.9, 1.22],
    [0.66, 0.9, 0.86],
    [0.42, 0.34, 0.4],
];
/// The texture of a wood's leaves, as green as the lone oak's in the mean: seen by the
/// hundred the lone oak's own show their tile. PROVISIONAL.
const LEAF_TILE: &str = "forest_leaves";
/// The bark in a wood, lighter and greyer than a lone tree's: it stands in the shade of its
/// crown, where the oak's own bark is a dark red post. PROVISIONAL.
const WOOD_BARK: [f32; 3] = [2.2, 3.0, 4.3];
/// The grass of a wood's floor: moss, warmer and darker than a field's. PROVISIONAL.
const WOOD_GRASS: [f32; 3] = [0.66, 0.61, 0.88];

/// Each texel of the tile times `by`, in linear light.
fn tint(tile: &mut [u8], by: [f32; 3]) {
    for texel in tile.as_chunks_mut::<4>().0 {
        for c in 0..3 {
            texel[c] = linear_to_srgb((srgb_to_linear(texel[c]) * by[c]).min(1.0));
        }
    }
}

/// The file's own bytes, for [`load_tile`].
fn read_tile(textures_dir: &Path, name: &str) -> Option<Vec<u8>> {
    let path = textures_dir.join(format!("{name}.png"));
    let img = match image::open(&path) {
        Ok(img) => img,
        Err(err) => {
            log::warn!("no texture for {name:?} at {}: {err}", path.display());
            return None;
        }
    };
    if img.width() != TILE_SIZE || img.height() != TILE_SIZE {
        log::warn!(
            "{}: {}x{}, expected {TILE_SIZE}x{TILE_SIZE} -- using a placeholder instead",
            path.display(),
            img.width(),
            img.height()
        );
        return None;
    }
    Some(img.to_rgba8().into_raw())
}

/// A texture array of 16x16 RGBA `tiles`, one layer each, every layer with
/// its full mip chain: the blocks' array, and the one for what lies on the
/// floor ([`crate::floor`]).
pub(crate) fn tile_array(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &'static str,
    tiles: Vec<Vec<u8>>,
    faded: Option<usize>,
) -> wgpu::TextureView {
    // Never zero layers: wgpu refuses an empty texture.
    let layer_count = tiles.len().max(1) as u32;

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: TILE_SIZE,
            height: TILE_SIZE,
            depth_or_array_layers: layer_count,
        },
        // A full mip chain. The comment that stood here said phase 1's camera
        // never gets far enough from a block for minification aliasing to be
        // worth spending on -- true when it was written against radius 12, and
        // no longer true since block 1.10 made the horizon 64 chunks (1,024
        // blocks) away. At that range a 16x16 tile covers well under a pixel,
        // and sampling it with no mip chain is textbook minification aliasing:
        // it shimmers under movement, which a screenshot does not show.
        mip_level_count: MIP_LEVELS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TEXTURE_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    // Uploads level 0 *and* every mip below it, so no caller can add a layer
    // and leave its chain undefined.
    let write_layer = |layer: u32, pixels: Vec<u8>| {
        let mut chain = mip_chain(pixels);
        if faded == Some(layer as usize) {
            fade_mips(&mut chain);
        }
        for (level, data) in chain.iter().enumerate() {
            let size = TILE_SIZE >> level;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size * 4),
                    rows_per_image: Some(size),
                },
                wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
            );
        }
    };

    for (layer, pixels) in tiles.into_iter().enumerate() {
        write_layer(layer as u32, pixels);
    }

    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

/// How a tile array is sampled.
pub(crate) fn tile_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("block-texture-sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        // Nearest magnification keeps the pixel-art look up close; linear
        // min + mipmap filtering makes that trilinear at distance, which is
        // what the mip chain above is for. These two lines were already here
        // before the chain existed, where they were inert -- filtering
        // settings that looked configured and did nothing.
        //
        // No `anisotropy_clamp`: wgpu requires min, mag *and* mipmap filters
        // all be Linear for it, and Nearest magnification is a deliberate
        // look, not an oversight.
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    })
}

/// Build the texture array (view + sampler) and the texture-name -> layer
/// table from `registry`. Every texture name the registry references gets
/// its own layer, in the same sorted order [`BlockRegistry::texture_names`]
/// returns — deterministic, so the mapping doesn't depend on `HashMap`
/// iteration order anywhere upstream. `textures_dir` is where each name's
/// `.png` lives (`assets/textures/` for the real app; see [`load_tile`]),
/// and `palette` what recolours them (the default: nothing).
pub fn build(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    registry: &BlockRegistry,
    textures_dir: &Path,
    palette: &Palette,
) -> (wgpu::TextureView, wgpu::Sampler, TextureLayers) {
    let names = registry.texture_names();
    let tiles = names.iter().map(|&name| {
        load_tile(textures_dir, name, palette)
            .unwrap_or_else(|| solid_tile(placeholder_color(name)))
    });
    let faded = names.iter().position(|&name| name == FADED_TEXTURE);
    let view = tile_array(device, queue, "block-texture-array", tiles.collect(), faded);
    let sampler = tile_sampler(device);

    (view, sampler, TextureLayers::from_registry(registry))
}

/// The bind group layout for the texture array + sampler (`@group(2)` in
/// `mesh.wgsl`), fragment-stage only.
pub fn bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("texture-array-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

pub fn bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("texture-array-bind-group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

/// Registry + the render-specific texture-layer mapping built from it,
/// bundled since a mesh job always needs both together and this is what
/// travels as one `Arc` to every worker thread (`crate::mesher::MeshPool`).
///
/// There is deliberately no `fn context(&self) -> MeshContext` here: a
/// `MeshContext` borrows a `Fn(&str) -> u32` by reference, and that closure
/// has to live at the call site (a method can't hand back a reference to a
/// closure it only just created and is about to drop). Build it where it's
/// used:
/// ```ignore
/// let layer_of = |name: &str| assets.layers.layer_of(name);
/// let ctx = MeshContext { registry: &assets.registry, layer_of: &layer_of };
/// ```
pub struct MeshAssets {
    pub registry: BlockRegistry,
    pub layers: TextureLayers,
    /// What the tree models are made of ([`Palette::wood`]).
    pub structures: cubara_voxel::StructureRegistry,
}

impl MeshAssets {
    /// What the voxel water is drawn with: its layer of the block texture
    /// array ([`water_layer`]), that texture's mean colour, and `look` where
    /// it runs.
    pub fn water_paint(&self, look: WaterLook) -> WaterPaint {
        WaterPaint {
            layer: water_layer(&self.registry, &self.layers),
            mean: mean_color("water").unwrap_or_default(),
            look,
        }
    }
}

/// The layer of the block texture array the voxel water is drawn with
/// (issue #341): the texture of the registry's water block, the first by id
/// if there are several. A constant of the water pipeline rather than a
/// field of each water vertex, whose layer field is left for the ice of #371
/// (`docs/PHASE3_ARCHITECTURE.md` §5). 0 for a registry with no water block,
/// which makes no water mesh to draw with it.
pub fn water_layer(registry: &BlockRegistry, layers: &TextureLayers) -> u32 {
    registry
        .ids()
        .find(|&id| registry.is_water(id))
        .and_then(|id| registry.texture_for_face(id, cubara_voxel::Face::PosY))
        .map_or(0, |name| layers.layer_of(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A wood's greens are its leaves' green in the mean**, which is what it shows from
    /// afar, where a quad is many trees; they differ, and so does the floor from a field's;
    /// and in a world without woods every texture is its file.
    #[test]
    fn a_woods_greens_are_its_leaves_in_the_mean() {
        let wood = Palette {
            wood: true,
            ..Palette::default()
        };
        let of = |name: &str, palette: &Palette| mean_color_in(name, palette).expect(name);
        let shades = (0..cubara_voxel::LEAF_SHADES).map(|k| of(&format!("oak_leaves~{k}"), &wood));
        let shades: Vec<[f32; 3]> = shades.collect();
        let own = of("oak_leaves", &Palette::default());
        for c in 0..3 {
            let mean = shades.iter().map(|shade| shade[c]).sum::<f32>() / shades.len() as f32;
            assert!((mean / own[c] - 1.0).abs() < 0.02, "{shades:?} for {own:?}");
        }
        for (k, shade) in shades.iter().enumerate() {
            assert!(!shades[..k].contains(shade), "shade {k} is there twice");
        }
        for name in ["grass_top", "grass_side", "oak_log_side"] {
            let (field, floor) = (of(name, &Palette::default()), of(name, &wood));
            assert_ne!(field, floor, "{name}");
            assert_eq!(Some(field), mean_color(name), "{name}");
        }
    }

    /// **The rock's textures are the table's colours** (`cubara_voxel::rock`,
    /// `docs/PHASE3_ARCHITECTURE.md` §12.21.9): each colour has its texture,
    /// whose mean is that colour to within two steps of 255 a channel, so
    /// what the far terrain draws a canyon's rock with (the mean) is what the
    /// table says, and no two colours look alike. `texture_art` draws them.
    #[test]
    fn every_rock_texture_averages_to_its_colour_of_the_table() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/textures");
        let mut means = Vec::new();
        for colour in cubara_voxel::rock::ROCKS {
            let tile = load_tile(&dir, colour.texture, &Palette::default())
                .unwrap_or_else(|| panic!("no texture {}", colour.texture));
            let texels = tile.len() as f64 / 4.0;
            let mean: [f64; 3] = [0, 1, 2].map(|c| {
                tile.iter()
                    .skip(c)
                    .step_by(4)
                    .map(|v| *v as f64)
                    .sum::<f64>()
                    / texels
            });
            for (c, (&got, &said)) in mean.iter().zip(&colour.srgb).enumerate() {
                assert!(
                    (got - said as f64).abs() <= 2.0,
                    "{}: channel {c} averages {got:.1}, the table says {said}",
                    colour.texture
                );
            }
            // Calm: no texel strays more than a tenth from the colour.
            for texel in tile.as_chunks::<4>().0 {
                assert_eq!(texel[3], 255, "{}: opaque", colour.texture);
                for c in 0..3 {
                    let off = (texel[c] as f64 - colour.srgb[c] as f64).abs();
                    assert!(
                        off <= 0.1 * colour.srgb[c] as f64 + 1.0,
                        "{}: {texel:?}",
                        colour.texture
                    );
                }
            }
            let linear = mean_color(colour.texture).expect("the far terrain's colour");
            means.push(linear);
        }
        for (i, a) in means.iter().enumerate() {
            for b in &means[..i] {
                let apart = (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max);
                assert!(apart > 0.02, "two colours of rock look alike: {a:?} {b:?}");
            }
        }
    }

    /// **An ore is its rock with lumps in it** (`docs/ROCK_LAYERS.md` §4.3): 18 to
    /// 25% of its texels differ from the rock's own texture, in one colour far from
    /// it, so an ore is seen on a wall of its rock. Iron ore keeps the texture it
    /// has until the world lays it in its rock.
    #[test]
    fn every_ores_texture_is_its_rock_with_lumps() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/textures");
        let load = |name: &str| {
            load_tile(&dir, name, &Palette::default()).unwrap_or_else(|| panic!("no {name}"))
        };
        let mut ores = 0;
        for rock in cubara_voxel::rock::ROCKS {
            let Some(ore) = rock.ore.filter(|ore| *ore != "cubara:iron_ore") else {
                continue;
            };
            let (plain, tile) = (load(rock.texture), load(ore.trim_start_matches("cubara:")));
            let lumps: Vec<[u8; 4]> = tile
                .as_chunks::<4>()
                .0
                .iter()
                .zip(plain.as_chunks::<4>().0)
                .filter(|(a, b)| a != b)
                .map(|(a, _)| *a)
                .collect();
            let share = lumps.len() as f64 * 4.0 / tile.len() as f64;
            assert!((0.18..=0.25).contains(&share), "{ore}: {share:.3} lumps");
            assert!(lumps.iter().all(|texel| texel[3] == 255), "{ore}: opaque");
            // The colour most of a lump has, between its lit and its dark edge.
            let count = |a: &[u8; 4]| lumps.iter().filter(|b| *b == a).count();
            let colour = lumps.iter().copied().max_by_key(count).expect("lumps");
            let apart = (0..3)
                .map(|c| colour[c].abs_diff(rock.srgb[c]))
                .max()
                .expect("three channels");
            assert!(apart >= 40, "{ore}: {apart} from its rock");
            ores += 1;
        }
        assert_eq!(ores, 6);
    }

    /// The water pipeline samples the water block's own texture, whichever
    /// layer the registry's order gives it.
    #[test]
    fn the_water_layer_is_the_water_blocks_texture() {
        let registry = crate::render::load_registry();
        let layers = TextureLayers::from_registry(&registry);
        let layer = water_layer(&registry, &layers);
        assert_eq!(layer, layers.layer_of("water"));
        // Not the fallback an unknown name gets, and not another block's.
        assert_ne!(layer, 0, "the water's layer fell back to layer 0");
        assert_ne!(layer, layers.layer_of("stone"));
    }

    #[test]
    fn placeholder_color_is_deterministic_and_distinguishes_names() {
        assert_eq!(placeholder_color("stone"), placeholder_color("stone"));
        assert_ne!(placeholder_color("stone"), placeholder_color("soil"));
    }

    /// **The flowers are only for near by**: level 0 is the file's own, level 1 keeps half of
    /// what sets a texel apart from the mean, and every level after it is the mean.
    #[test]
    fn a_faded_tiles_smaller_pictures_go_to_its_mean() {
        let tile = load_icon(FADED_TEXTURE).expect("the flowers ship");
        let plain = mip_chain(tile.clone());
        let mut faded = plain.clone();
        fade_mips(&mut faded);
        assert_eq!(faded[0], tile);
        let mean = linear_mean(&tile).map(linear_to_srgb);
        let apart = |level: &[u8]| {
            let texels = level.as_chunks::<4>().0;
            let far = texels
                .iter()
                .flat_map(|t| (0..3).map(|c| t[c].abs_diff(mean[c])));
            far.max().expect("a texel")
        };
        let (half, whole) = (apart(&faded[1]), apart(&plain[1]));
        assert!(whole > 30, "nothing to fade: {whole}");
        assert!(half > 0 && half * 3 < whole * 2, "{half} of {whole}");
        for level in &faded[2..] {
            assert!(apart(level) <= 1, "{}", apart(level));
        }
    }

    #[test]
    fn mip_chain_halves_down_to_one_pixel() {
        let chain = mip_chain(solid_tile([10, 20, 30]));
        assert_eq!(chain.len() as u32, MIP_LEVELS);
        for (level, data) in chain.iter().enumerate() {
            let size = TILE_SIZE >> level;
            assert_eq!(
                data.len() as u32,
                size * size * 4,
                "level {level} should be {size}x{size} RGBA"
            );
        }
        assert_eq!(
            chain.last().unwrap().len(),
            4,
            "last level is a single texel"
        );
    }

    #[test]
    fn a_flat_tile_keeps_its_colour_all_the_way_down() {
        // Nothing to average away, so every level must be the same colour --
        // any drift here is the filter losing energy, not detail.
        let chain = mip_chain(solid_tile([200, 100, 50]));
        for (level, data) in chain.iter().enumerate() {
            assert_eq!(
                &data[..4],
                &[200, 100, 50, 255],
                "level {level} shifted colour"
            );
        }
    }

    #[test]
    fn downsampling_averages_in_linear_light_not_srgb() {
        // The whole reason `downsample` decodes and re-encodes. A 2x2 of two
        // black and two white texels is half the light, and half of full
        // brightness encodes to sRGB ~188 -- not 127. Averaging the *encoded*
        // bytes directly gives 127, a mip visibly darker than the surface it
        // stands in for, which reads in-game as terrain dimming with distance.
        let black_white = [
            0, 0, 0, 255, 255, 255, 255, 255, // row 0
            255, 255, 255, 255, 0, 0, 0, 255, // row 1
        ];
        let out = downsample(&black_white, 2);
        assert_eq!(out.len(), 4, "2x2 downsamples to a single texel");
        let grey = out[0];
        assert!(
            (186..=190).contains(&grey),
            "expected the linear-light average (~188), got {grey}              ({} is what averaging sRGB bytes gives)",
            127
        );
        assert_eq!(out[3], 255, "alpha is averaged as-is and stays opaque");
    }

    #[test]
    fn a_textures_mean_colour_is_its_linear_average() {
        // Grass tops are green: more green than red or blue, and not black.
        let [r, g, b] = mean_color("grass_top").expect("grass_top.png ships");
        assert!(g > r && g > b && g > 0.05, "{r} {g} {b}");
        // Exactly the last mip level's colour, which averages the same way.
        let tile = load_icon("grass_top").unwrap();
        let smallest = mip_chain(tile).pop().unwrap();
        for c in 0..3 {
            let mip = srgb_to_linear(smallest[c]);
            let mean = [r, g, b][c];
            assert!(
                (mip - mean).abs() < 0.01,
                "channel {c}: mip {mip}, mean {mean}"
            );
        }
        assert_eq!(mean_color("no_such_texture"), None);
    }

    fn textures_dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/textures")
    }

    /// A mean colour as the sRGB bytes it encodes to.
    fn encoded(mean: [f32; 3]) -> [u8; 3] {
        mean.map(linear_to_srgb)
    }

    /// `--dirt-color` is a diagnostic (issue #493): without it the game's
    /// colours are the texture files, byte for byte, and the far terrain's
    /// means are the ones written here. The numbers are the game's own
    /// colours since the owner chose the soil (#493, `#68442c`); a chosen palette changes them
    /// on purpose, and only then.
    #[test]
    fn the_default_palette_is_the_texture_files_byte_for_byte() {
        let dir = textures_dir();
        let default = Palette::default();
        assert_eq!(default.soil, None);
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).expect("assets/textures") {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "png") {
                continue;
            }
            let name = path.file_stem().unwrap().to_str().unwrap();
            let file = image::open(&path).unwrap().to_rgba8().into_raw();
            assert_eq!(
                load_tile(&dir, name, &default),
                Some(file),
                "{name}: the default palette changed a texture"
            );
            seen += 1;
        }
        assert!(seen >= SOIL_TEXTURES.len(), "no textures were compared");
        for (name, srgb) in [
            ("soil", [104, 68, 44]),
            ("grass_side", [109, 121, 51]),
            ("grass_top", [114, 146, 56]),
            ("stone", [126, 130, 136]),
        ] {
            assert_eq!(encoded(mean_color(name).unwrap()), srgb, "{name}");
            assert_eq!(mean_color(name), mean_color_in(name, &default), "{name}");
        }
    }

    /// A soil colour moves the soil to that colour -- the texture's mean,
    /// which is what a large face of it reads as and what the far terrain
    /// draws -- and with it the soil under the grass block's green edge,
    /// while everything that is not soil keeps its bytes.
    #[test]
    fn a_soil_colour_moves_the_soil_and_nothing_else() {
        let dir = textures_dir();
        let target = [0x59, 0x3c, 0x25];
        let palette = Palette {
            soil: Some(target),
            ..Default::default()
        };
        let plain = Palette::default();

        let got = encoded(mean_color_in("soil", &palette).unwrap());
        for c in 0..3 {
            assert!(
                got[c].abs_diff(target[c]) <= 1,
                "soil averages {got:?} under a palette asking for {target:?}"
            );
        }

        for name in ["grass_top", "stone", "oak_log_side", "plank"] {
            assert_eq!(
                load_tile(&dir, name, &palette),
                load_tile(&dir, name, &plain),
                "{name} is not soil and was recoloured"
            );
        }

        let before = load_tile(&dir, "grass_side", &plain).unwrap();
        let after = load_tile(&dir, "grass_side", &palette).unwrap();
        let (mut green, mut soil) = (0, 0);
        for (b, a) in before
            .as_chunks::<4>()
            .0
            .iter()
            .zip(after.as_chunks::<4>().0)
        {
            if b[0] > b[1] {
                soil += 1;
                assert_ne!(b, a, "a soil texel of the grass side kept its colour");
            } else {
                green += 1;
                assert_eq!(b, a, "a green texel of the grass side was recoloured");
            }
            assert_eq!(a[3], b[3], "alpha moved");
        }
        // The turf hangs 8 to 12 of 16 rows deep: at least 4 rows are soil.
        assert!(green >= 48 && soil >= 64, "{green} green, {soil} soil");
        // The soil under the green edge is the soil of the block below it:
        // the same colour, to within the two textures' own difference.
        let soil_part: Vec<u8> = after
            .as_chunks::<4>()
            .0
            .iter()
            .zip(before.as_chunks::<4>().0)
            .filter(|(_, b)| b[0] > b[1])
            .flat_map(|(a, _)| *a)
            .collect();
        let part = encoded(linear_mean(&soil_part));
        for c in 0..3 {
            assert!(
                part[c].abs_diff(target[c]) <= 4,
                "the grass side's soil averages {part:?}, the soil {target:?}"
            );
        }
    }

    #[test]
    fn a_dirt_colour_is_six_hex_digits() {
        assert_eq!(Palette::parse_soil("6b5138"), Some([0x6b, 0x51, 0x38]));
        assert_eq!(Palette::parse_soil("#6B5138"), Some([0x6b, 0x51, 0x38]));
        for bad in ["", "6b513", "6b51388", "6b513g", "+b5138", "brown"] {
            assert_eq!(Palette::parse_soil(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn srgb_round_trips_through_linear() {
        for b in [0u8, 1, 37, 128, 200, 254, 255] {
            assert_eq!(
                linear_to_srgb(srgb_to_linear(b)),
                b,
                "byte {b} did not survive"
            );
        }
    }
}
