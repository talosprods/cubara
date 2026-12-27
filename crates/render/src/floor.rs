//! What lies on the floor: a dropped block as a small turning cube, a torch as
//! its own model, anything else as its picture, a thin flat thing. And the
//! torches that stand in the land and the one in the hand, which are that same
//! model ([`crate::torch`]).
//!
//! What is drawn is decided by pure functions, testable with no GPU: [`piles`]
//! (which things, and how many copies), [`instances`] (where, turned how, in
//! which picture) and [`flat_mesh`] (the shape of a picture). The GPU half,
//! [`FloorRenderer`], only uploads that and draws it inside the one scene pass:
//! one instanced draw per shape present -- one for all the cubes together, one
//! for all the torches, one per kind of flat thing -- and nothing at all when
//! there is none of it in sight.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::anchor::Anchor;

/// One thing lying somewhere, as the renderer needs it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloorItem {
    /// Which thing this is: it sets the pile's order and its phase, so
    /// neighbours do not turn in step.
    pub key: u64,
    /// The item's id, the index into [`FloorLooks::looks`].
    pub kind: u16,
    pub count: u8,
    /// The centre of its little collision box.
    pub pos: [f64; 3],
    /// The daylight in the block it lies in, 0 to 15 (`docs/LIGHT.md` §9.5):
    /// it is drawn as dark as the ground under it, or it would glow in a
    /// cave. [`cubara_voxel::MAX_LIGHT`] where nothing is drawn in the light
    /// of the world.
    pub sky: u8,
    /// The light of lamps in that block, 0 to 15.
    pub lamp: u8,
}

/// How one kind of item looks on the floor, as layers of [`FloorLooks::tiles`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorLook {
    /// A small cube; its faces' layers in the order +x, -x, +y, -y, +z, -z.
    Cube([u16; 6]),
    /// A picture stood upright, one texel thick.
    Flat(u16),
    /// A torch ([`crate::torch::model`]): the layers of its flame, its stick
    /// and the cloth between them.
    Torch([u16; 3]),
}

/// The pictures, and which one each item wears.
#[derive(Clone, Debug, Default)]
pub struct FloorLooks {
    /// 16x16 RGBA tiles.
    pub tiles: Vec<Vec<u8>>,
    /// Indexed by item id.
    pub looks: Vec<Option<FloorLook>>,
}

/// Half the edge of a dropped block: the cube is a quarter of a block, the
/// size of the box the simulation lets it fall with, so it rests on the
/// ground and not in it.
pub const HALF: f32 = 0.125;
/// The edge of a flat picture's square. Its margins are clear, so what shows
/// is about the cube's size. PROVISIONAL.
pub const FLAT_SIZE: f32 = 0.4;
/// Radians a second: a turn in six seconds. PROVISIONAL.
pub const SPIN: f64 = std::f64::consts::TAU / 6.0;
/// Seconds for one rise and fall. PROVISIONAL.
pub const BOB_PERIOD: f64 = 3.0;
/// How high it rises above where it rests, in blocks. PROVISIONAL.
pub const BOB_HEIGHT: f32 = 0.1;
/// The size of a torch that lies about, against one that stands. PROVISIONAL.
pub const TORCH_SIZE: f32 = 0.5;
/// Beyond this a quarter-block is a few pixels and is not drawn. PROVISIONAL.
pub const DRAW_DISTANCE: f32 = 48.0;
/// The phase from one key to the next (the golden angle).
const PHASE: f64 = 2.399_963;

/// Where the second and third copy of a pile sit beside the first, before the
/// pile turns. Cubes: one beside, one half on top. Pictures: sheets one behind
/// the other. PROVISIONAL.
const CUBE_PILE: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [0.17, 0.02, 0.11], [0.02, 0.19, -0.07]];
const FLAT_PILE: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [0.16, 0.03, 0.1], [-0.15, 0.07, -0.1]];

/// One or more of the same thing in one block's space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pile {
    /// The lowest key in it, and where that one lies.
    pub key: u64,
    pub kind: u16,
    pub pos: [f64; 3],
    /// The light where that one lies ([`FloorItem::sky`], [`FloorItem::lamp`]):
    /// a pile is in one block's space, so it is every copy's.
    pub sky: u8,
    pub lamp: u8,
    /// How many are drawn: one, two, or three for that many and more.
    pub copies: u8,
}

/// What lies there, gathered: the same kind in the same block's space is one
/// pile. In the order of the lowest key.
pub fn piles(items: &[FloorItem]) -> Vec<Pile> {
    let mut sorted = items.to_vec();
    sorted.sort_by_key(|i| i.key);
    let mut at: BTreeMap<(u16, [i64; 3]), usize> = BTreeMap::new();
    let mut out: Vec<Pile> = Vec::new();
    for item in sorted {
        let cell = item.pos.map(|c| c.floor() as i64);
        let n = *at.entry((item.kind, cell)).or_insert_with(|| {
            out.push(Pile {
                key: item.key,
                kind: item.kind,
                pos: item.pos,
                sky: item.sky,
                lamp: item.lamp,
                copies: 0,
            });
            out.len() - 1
        });
        out[n].copies = out[n].copies.saturating_add(item.count).min(3);
    }
    out
}

/// How far turned and how high a pile is at `time` seconds: the angle in
/// radians and the rise above its resting place.
pub fn motion(key: u64, time: f64) -> (f32, f32) {
    let phase = (key % 1024) as f64 * PHASE;
    let angle = (time * SPIN + phase).rem_euclid(std::f64::consts::TAU);
    let swing = (time / BOB_PERIOD * std::f64::consts::TAU + phase).sin();
    (angle as f32, (swing as f32 + 1.0) * 0.5 * BOB_HEIGHT)
}

/// One copy, as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FloorInstance {
    /// Relative to the render anchor.
    pub at: [f32; 3],
    pub size: f32,
    /// How it is turned, as a quaternion.
    pub turn: [f32; 4],
    /// Six layers, two to a word.
    pub layers: [u32; 3],
    /// The light where it is ([`light_word`]).
    pub light: u32,
}

/// The daylight and the lamps' light where a thing is, 0 to 15 each, as
/// `floor.wgsl` reads them: the lamps' in the bits a block's vertex has it in
/// (`cubara_voxel::Vertex::with_block_light`), for `lamp.wgsl` to read both
/// alike.
pub fn light_word(sky: u8, lamp: u8) -> u32 {
    u32::from(sky) | u32::from(lamp) << 18
}

/// Six layers as an instance has them.
fn packed(layers: [u16; 6]) -> [u32; 3] {
    [0, 2, 4].map(|i| u32::from(layers[i]) | u32::from(layers[i + 1]) << 16)
}

/// The shape every torch is drawn in.
const TORCH: u32 = u32::MAX;

/// The shape of a look: the cube's is 0, a picture's its own.
pub fn shape_of(look: FloorLook) -> u32 {
    match look {
        FloorLook::Cube(_) => 0,
        FloorLook::Torch(_) => TORCH,
        FloorLook::Flat(tile) => 1 + tile as u32,
    }
}

/// The copies to draw this frame, sorted by shape, and each shape's run in
/// them. `eye` is relative to `anchor`.
pub fn instances(
    items: &[FloorItem],
    looks: &[Option<FloorLook>],
    time: f64,
    anchor: Anchor,
    eye: glam::Vec3,
) -> (Vec<FloorInstance>, Vec<(u32, Range<u32>)>) {
    let mut by_shape: BTreeMap<u32, Vec<FloorInstance>> = BTreeMap::new();
    for pile in piles(items) {
        let Some(look) = looks.get(pile.kind as usize).copied().flatten() else {
            continue;
        };
        let centre = crate::anchor::relative_eye(anchor, glam::DVec3::from_array(pile.pos));
        if centre.distance(eye) > DRAW_DISTANCE {
            continue;
        }
        let (angle, rise) = motion(pile.key, time);
        // The cube and the picture are made about the middle of the box an item
        // falls with; a torch from its foot, which rests where that box does.
        let (offsets, layers, size, foot) = match look {
            FloorLook::Cube(f) => (CUBE_PILE, f, 1.0, 0.0),
            FloorLook::Flat(tile) => (FLAT_PILE, [tile; 6], 1.0, 0.0),
            FloorLook::Torch([a, b, c]) => (FLAT_PILE, [a, b, c, 0, 0, 0], TORCH_SIZE, -HALF),
        };
        let layers = packed(layers);
        let (sin, cos) = angle.sin_cos();
        // As `at` turns below: from x towards z.
        let turn = glam::Quat::from_rotation_y(-angle).to_array();
        for [x, y, z] in offsets.into_iter().take(pile.copies as usize) {
            by_shape
                .entry(shape_of(look))
                .or_default()
                .push(FloorInstance {
                    at: [
                        centre.x + x * cos - z * sin,
                        centre.y + y + rise + foot,
                        centre.z + x * sin + z * cos,
                    ],
                    size,
                    turn,
                    layers,
                    light: light_word(pile.sky, pile.lamp),
                });
        }
    }
    let mut all = Vec::new();
    let mut runs = Vec::new();
    for (shape, mut list) in by_shape {
        let start = all.len() as u32;
        all.append(&mut list);
        runs.push((shape, start..all.len() as u32));
    }
    (all, runs)
}

/// A vertex of a shape, about the centre of its collision box.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FloorVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub normal: [f32; 3],
    /// Which of the instance's six layers it wears; and [`SHINES`].
    pub face: u32,
}

/// Set in [`FloorVertex::face`] on what gives light itself, a torch's flame: as
/// bright at every hour and in the dark.
pub const SHINES: u32 = 8;

/// Each face's normal and the two axes its picture runs along (right, down),
/// with right x up = normal, so the two triangles face out.
pub(crate) const FACES: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
    ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, -1.0, 0.0]),
    ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]),
    ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
    ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
    ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
];

/// Two triangles from the corners in the picture's order: top left, top
/// right, bottom right, bottom left.
fn quad(out: &mut Vec<FloorVertex>, face: u32, corners: [([f32; 3], [f32; 2]); 4]) {
    for i in [0, 3, 2, 0, 2, 1] {
        let (pos, uv) = corners[i];
        out.push(FloorVertex {
            pos,
            uv,
            normal: FACES[face as usize].0,
            face,
        });
    }
}

/// The small cube.
pub fn cube_mesh(out: &mut Vec<FloorVertex>) {
    for (face, (n, right, down)) in FACES.into_iter().enumerate() {
        let corner = |u: f32, v: f32| {
            let pos = std::array::from_fn(|a| {
                HALF * (n[a] + right[a] * (2.0 * u - 1.0) + down[a] * (2.0 * v - 1.0))
            });
            (pos, [u, v])
        };
        quad(
            out,
            face as u32,
            [
                corner(0.0, 0.0),
                corner(1.0, 0.0),
                corner(1.0, 1.0),
                corner(0.0, 1.0),
            ],
        );
    }
}

const SIDE: usize = 16;

fn opaque(tile: &[u8], x: i32, y: i32) -> bool {
    (0..SIDE as i32).contains(&x)
        && (0..SIDE as i32).contains(&y)
        && tile[(y as usize * SIDE + x as usize) * 4 + 3] >= 128
}

/// The runs of `true` among the sixteen of `line`.
fn runs(line: impl Fn(i32) -> bool) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    let mut x = 0;
    while x < SIDE as i32 {
        if !line(x) {
            x += 1;
            continue;
        }
        let start = x;
        while x < SIDE as i32 && line(x) {
            x += 1;
        }
        out.push((start, x));
    }
    out
}

/// A picture as a thing one texel thick: its front and back, row by row, and
/// a rim round whatever is opaque, so it does not vanish edge-on. Its lowest
/// opaque row stands where the cube's underside would.
pub fn flat_mesh(tile: &[u8], out: &mut Vec<FloorVertex>) {
    assert_eq!(tile.len(), SIDE * SIDE * 4, "a 16x16 RGBA tile");
    let texel = FLAT_SIZE / SIDE as f32;
    let lowest = (0..SIDE as i32)
        .rev()
        .find(|&y| (0..SIDE as i32).any(|x| opaque(tile, x, y)));
    let Some(lowest) = lowest else {
        return;
    };
    let x_at = |x: i32| (x - SIDE as i32 / 2) as f32 * texel;
    let y_at = |row: i32| -HALF + (lowest + 1 - row) as f32 * texel;
    let uv = |c: i32| c as f32 / SIDE as f32;
    let mid = |c: i32| (c as f32 + 0.5) / SIDE as f32;
    let (near, far) = (texel * 0.5, -texel * 0.5);
    for y in 0..SIDE as i32 {
        for (a, b) in runs(|x| opaque(tile, x, y)) {
            let (x0, x1, y0, y1) = (x_at(a), x_at(b), y_at(y), y_at(y + 1));
            let (u0, u1, v0, v1) = (uv(a), uv(b), uv(y), uv(y + 1));
            quad(
                out,
                4,
                [
                    ([x0, y0, near], [u0, v0]),
                    ([x1, y0, near], [u1, v0]),
                    ([x1, y1, near], [u1, v1]),
                    ([x0, y1, near], [u0, v1]),
                ],
            );
            quad(
                out,
                5,
                [
                    ([x1, y0, far], [u1, v0]),
                    ([x0, y0, far], [u0, v0]),
                    ([x0, y1, far], [u0, v1]),
                    ([x1, y1, far], [u1, v1]),
                ],
            );
        }
        // The rim above and below this row.
        for (a, b) in runs(|x| opaque(tile, x, y) && !opaque(tile, x, y - 1)) {
            let (x0, x1, h, v) = (x_at(a), x_at(b), y_at(y), mid(y));
            quad(
                out,
                2,
                [
                    ([x0, h, far], [uv(a), v]),
                    ([x1, h, far], [uv(b), v]),
                    ([x1, h, near], [uv(b), v]),
                    ([x0, h, near], [uv(a), v]),
                ],
            );
        }
        for (a, b) in runs(|x| opaque(tile, x, y) && !opaque(tile, x, y + 1)) {
            let (x0, x1, h, v) = (x_at(a), x_at(b), y_at(y + 1), mid(y));
            quad(
                out,
                3,
                [
                    ([x0, h, near], [uv(a), v]),
                    ([x1, h, near], [uv(b), v]),
                    ([x1, h, far], [uv(b), v]),
                    ([x0, h, far], [uv(a), v]),
                ],
            );
        }
    }
    // The rim left and right, column by column.
    for x in 0..SIDE as i32 {
        let u = mid(x);
        for (a, b) in runs(|y| opaque(tile, x, y) && !opaque(tile, x + 1, y)) {
            let (w, y0, y1) = (x_at(x + 1), y_at(a), y_at(b));
            quad(
                out,
                0,
                [
                    ([w, y0, near], [u, uv(a)]),
                    ([w, y0, far], [u, uv(a)]),
                    ([w, y1, far], [u, uv(b)]),
                    ([w, y1, near], [u, uv(b)]),
                ],
            );
        }
        for (a, b) in runs(|y| opaque(tile, x, y) && !opaque(tile, x - 1, y)) {
            let (w, y0, y1) = (x_at(x), y_at(a), y_at(b));
            quad(
                out,
                1,
                [
                    ([w, y0, far], [u, uv(a)]),
                    ([w, y0, near], [u, uv(a)]),
                    ([w, y1, near], [u, uv(b)]),
                    ([w, y1, far], [u, uv(b)]),
                ],
            );
        }
    }
}

/// A picture's clear texels given the mean colour of the rest, so its smaller
/// mips do not darken toward the black nobody sees at full size.
fn bleed(tile: &mut [u8]) {
    let mut sum = [0u32; 3];
    let mut n = 0;
    for p in tile.as_chunks::<4>().0.iter().filter(|p| p[3] >= 128) {
        for c in 0..3 {
            sum[c] += p[c] as u32;
        }
        n += 1;
    }
    if n == 0 {
        return;
    }
    for p in tile
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .filter(|p| p[3] < 128)
    {
        for c in 0..3 {
            p[c] = (sum[c] / n) as u8;
        }
    }
}

/// Every shape of `looks` in one vertex list, and where each lies in it.
pub fn shapes(looks: &FloorLooks) -> (Vec<FloorVertex>, BTreeMap<u32, Range<u32>>) {
    let mut vertices = Vec::new();
    let mut ranges = BTreeMap::new();
    cube_mesh(&mut vertices);
    ranges.insert(0, 0..vertices.len() as u32);
    for look in looks.looks.iter().flatten() {
        ranges.entry(shape_of(*look)).or_insert_with(|| {
            let start = vertices.len() as u32;
            match *look {
                FloorLook::Cube(_) => unreachable!("its shape is there from the start"),
                FloorLook::Flat(tile) => flat_mesh(&looks.tiles[tile as usize], &mut vertices),
                FloorLook::Torch(_) => crate::torch::model(&mut vertices),
            }
            start..vertices.len() as u32
        });
    }
    (vertices, ranges)
}

const VERTEX_ATTRS: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x3, 3 => Uint32];
const INSTANCE_ATTRS: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![4 => Float32x4, 5 => Float32x4, 6 => Uint32x3, 7 => Uint32];

/// The pictures and shapes on the GPU, made once per [`FloorLooks`].
struct Models {
    bind_group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    ranges: BTreeMap<u32, Range<u32>>,
    looks: Vec<Option<FloorLook>>,
}

impl Models {
    /// The layers of a torch, if these looks have one.
    fn torch(&self) -> Option<[u32; 3]> {
        self.looks.iter().flatten().find_map(|look| match *look {
            FloorLook::Torch([a, b, c]) => Some(packed([a, b, c, 0, 0, 0])),
            _ => None,
        })
    }
}

/// Draws what lies on the floor, the torches of the land and the one in the
/// hand, inside the scene pass.
pub(crate) struct FloorRenderer {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    models: Option<Models>,
    items: Vec<FloorItem>,
    /// The kind of item in the hand of the one who looks.
    held: Option<u16>,
    time: f64,
    instances: Option<wgpu::Buffer>,
    capacity: usize,
    runs: Vec<(u32, Range<u32>)>,
}

impl FloorRenderer {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        camera_bgl: &wgpu::BindGroupLayout,
    ) -> Self {
        let layout = crate::materials::bind_group_layout(device);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("floor-shader"),
            source: wgpu::ShaderSource::Wgsl(crate::haze::FLOOR_WGSL.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("floor-layout"),
            bind_group_layouts: &[Some(camera_bgl), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("floor-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<FloorVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &VERTEX_ATTRS,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<FloorInstance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &INSTANCE_ATTRS,
                    }),
                ],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::render::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                // Reversed-Z, like the terrain.
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            layout,
            models: None,
            items: Vec::new(),
            held: None,
            time: 0.0,
            instances: None,
            capacity: 0,
            runs: Vec::new(),
        }
    }

    pub(crate) fn set_looks(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        looks: &FloorLooks,
    ) {
        use wgpu::util::DeviceExt;
        let mut tiles = looks.tiles.clone();
        for look in looks.looks.iter().flatten() {
            if let FloorLook::Flat(tile) = *look {
                bleed(&mut tiles[tile as usize]);
            }
        }
        let view = crate::materials::tile_array(device, queue, "floor-texture-array", tiles, None);
        let sampler = crate::materials::tile_sampler(device);
        let (vertices, ranges) = shapes(looks);
        self.models = Some(Models {
            bind_group: crate::materials::bind_group(device, &self.layout, &view, &sampler),
            vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("floor-vertices"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            ranges,
            looks: looks.looks.clone(),
        });
    }

    /// What lies there from now on, at `time` seconds.
    pub(crate) fn set_items(&mut self, items: Vec<FloorItem>, time: f64) {
        self.items = items;
        self.time = time;
    }

    /// What is in the hand from now on. Only a torch is drawn there.
    pub(crate) fn set_held(&mut self, kind: Option<u16>) {
        self.held = kind;
    }

    /// Before the pass: this frame's copies, uploaded; `torches` are the ones
    /// that stand in sight, and `look` where the eye looks. Nothing to do, and
    /// nothing done, when there is nothing of it all.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        anchor: Anchor,
        (eye, look): (glam::Vec3, glam::Vec3),
        torches: &[crate::torch::InSight],
    ) {
        self.runs.clear();
        if self.items.is_empty() && torches.is_empty() && self.held.is_none() {
            return;
        }
        let Some(models) = &self.models else {
            return;
        };
        let (mut copies, mut runs) = instances(&self.items, &models.looks, self.time, anchor, eye);
        // The torch's shape is the last there is, so what stands and what is
        // held goes behind the ones that lie about, in one draw with them.
        if let Some(layers) = models.torch() {
            let from = copies.len() as u32;
            let held = self.held.and_then(|kind| *models.looks.get(kind as usize)?);
            let held = held.filter(|look| shape_of(*look) == TORCH);
            let held = held.map(|_| crate::torch::InSight {
                placed: crate::torch::in_hand(eye, look),
                sky: 0,
            });
            copies.extend(torches.iter().chain(&held).map(|torch| FloorInstance {
                at: torch.placed.foot.to_array(),
                size: torch.placed.size,
                turn: torch.placed.turn.to_array(),
                layers,
                light: light_word(torch.sky, crate::torch::LEVEL),
            }));
            let to = copies.len() as u32;
            match runs.last_mut() {
                Some((TORCH, lying)) => lying.end = to,
                _ if to > from => runs.push((TORCH, from..to)),
                _ => {}
            }
        }
        if copies.is_empty() {
            return;
        }
        if self.instances.is_none() || copies.len() > self.capacity {
            self.capacity = copies.len().next_power_of_two().max(64);
            self.instances = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("floor-instances"),
                size: (self.capacity * std::mem::size_of::<FloorInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(buffer) = &self.instances {
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(&copies));
            self.runs = runs;
        }
    }

    /// How many draws this frame makes of it all.
    pub(crate) fn draws(&self) -> usize {
        self.runs.len()
    }

    pub(crate) fn encode(&self, pass: &mut wgpu::RenderPass<'_>, camera: &wgpu::BindGroup) {
        let (Some(models), Some(buffer)) = (&self.models, &self.instances) else {
            return;
        };
        if self.runs.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &models.bind_group, &[]);
        pass.set_vertex_buffer(0, models.vertices.slice(..));
        let stride = std::mem::size_of::<FloorInstance>() as u64;
        for (shape, run) in &self.runs {
            let Some(vertices) = models.ranges.get(shape).filter(|r| !r.is_empty()) else {
                continue;
            };
            // A slice and not a first instance, as the trees do.
            pass.set_vertex_buffer(
                1,
                buffer.slice(run.start as u64 * stride..run.end as u64 * stride),
            );
            pass.draw(vertices.clone(), 0..run.len() as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: Anchor = crate::anchor::ORIGIN;

    fn item(key: u64, kind: u16, count: u8, x: f64) -> FloorItem {
        FloorItem {
            key,
            kind,
            count,
            pos: [x, 10.125, 0.5],
            sky: cubara_voxel::MAX_LIGHT,
            lamp: 0,
        }
    }

    /// Kind 1 is a cube with six different faces, kind 2 a picture.
    const LOOKS: [Option<FloorLook>; 3] = [
        None,
        Some(FloorLook::Cube([10, 11, 12, 13, 14, 15])),
        Some(FloorLook::Flat(3)),
    ];

    fn drawn(items: &[FloorItem], time: f64) -> (Vec<FloorInstance>, Vec<(u32, Range<u32>)>) {
        instances(items, &LOOKS, time, ORIGIN, glam::Vec3::new(0.0, 11.0, 0.0))
    }

    #[test]
    fn every_copy_of_a_pile_has_the_light_of_where_it_lies() {
        // Two piles, one in a dark place by a lamp: were the light not carried
        // from the item to each copy drawn, a thing in a cave would glow, and
        // one by a torch would be black.
        let dark = FloorItem {
            sky: 3,
            lamp: 13,
            ..item(0, 1, 3, 0.5)
        };
        let (all, _) = drawn(&[dark, item(1, 1, 2, 4.5)], 0.0);
        let lit: Vec<u32> = all.iter().map(|i| i.light).collect();
        let [dim, open] = [light_word(3, 13), light_word(15, 0)];
        assert_eq!(lit, [dim, dim, dim, open, open]);
    }

    #[test]
    fn the_same_thing_in_one_place_is_one_pile_of_at_most_three() {
        let of = |items: &[FloorItem]| -> Vec<(u16, u8)> {
            piles(items).iter().map(|p| (p.kind, p.copies)).collect()
        };
        assert_eq!(of(&[item(0, 1, 1, 0.5)]), [(1, 1)]);
        assert_eq!(of(&[item(0, 1, 2, 0.5)]), [(1, 2)]);
        assert_eq!(of(&[item(0, 1, 64, 0.5)]), [(1, 3)]);
        assert_eq!(
            of(&[item(1, 1, 1, 0.6), item(0, 1, 1, 0.4)]),
            [(1, 2)],
            "two of one kind in one block's space"
        );
        assert_eq!(
            of(&[item(0, 1, 1, 0.5), item(1, 2, 1, 0.5)]),
            [(1, 1), (2, 1)],
            "another kind is another pile"
        );
        assert_eq!(
            of(&[item(0, 1, 1, 0.5), item(1, 1, 1, 1.5)]),
            [(1, 1), (1, 1)],
            "another block is another pile"
        );
        let p = piles(&[item(5, 1, 1, 0.9), item(2, 1, 1, 0.1)]);
        assert_eq!((p[0].key, p[0].pos[0]), (2, 0.1), "the lowest key leads");
    }

    /// A torch that lies about is the torch's own model in its three pictures, a
    /// size smaller, resting where a cube of a block does; and all torches are
    /// one shape, the last, which what stands in the land is drawn with.
    #[test]
    fn a_torch_is_its_own_model_at_half_its_size() {
        let looks = [None, LOOKS[2], Some(FloorLook::Torch([5, 6, 7]))];
        let eye = glam::Vec3::new(0.0, 11.0, 0.0);
        let items = [item(0, 2, 2, 0.5), item(1, 1, 1, 2.5)];
        let (copies, runs) = instances(&items, &looks, 0.0, ORIGIN, eye);
        assert_eq!(runs, [(4, 0..1), (TORCH, 1..3)]);
        let torch = copies[1];
        assert_eq!(torch.layers, [5 | 6 << 16, 7, 0]);
        assert_eq!(torch.size, TORCH_SIZE);
        let (_, rise) = motion(0, 0.0);
        assert!((torch.at[1] - rise - 10.0).abs() < 1e-5, "{torch:?}");
    }

    #[test]
    fn a_block_is_a_cube_with_its_faces_and_a_tool_its_picture() {
        let (copies, runs) = drawn(&[item(0, 2, 1, 2.5), item(1, 1, 3, 0.5)], 0.0);
        assert_eq!(
            runs,
            [(0, 0..3), (4, 3..4)],
            "cubes together, pictures after"
        );
        assert_eq!(
            copies[0].layers,
            [10 | 11 << 16, 12 | 13 << 16, 14 | 15 << 16]
        );
        assert_eq!(copies[3].layers, [3 | 3 << 16; 3]);
        assert!(
            drawn(&[item(0, 7, 1, 0.5), item(1, 0, 1, 0.5)], 0.0)
                .0
                .is_empty(),
            "a kind with no look is not drawn"
        );
        assert!(drawn(&[], 0.0).0.is_empty());
    }

    #[test]
    fn a_thing_turns_and_bobs_above_where_it_rests_and_never_below() {
        let lone = [item(0, 1, 1, 0.5)];
        let mut lowest = f32::MAX;
        let mut highest = f32::MIN;
        for step in 0..300 {
            let at = drawn(&lone, step as f64 * 0.01).0[0].at;
            assert_eq!([at[0], at[2]], [0.5, 0.5], "a lone thing stays put");
            lowest = lowest.min(at[1]);
            highest = highest.max(at[1]);
        }
        assert!((lowest - 10.125).abs() < 1e-3, "it touches down: {lowest}");
        assert!((highest - 10.225).abs() < 1e-3, "it rises: {highest}");
        let (a, _) = motion(0, 0.0);
        let (b, _) = motion(0, 1.0);
        assert!(
            (b - a - SPIN as f32).abs() < 1e-5,
            "a sixth of a turn a second"
        );
        assert_ne!(motion(0, 1.0), motion(1, 1.0), "neighbours are out of step");
    }

    #[test]
    fn the_copies_of_a_pile_turn_round_the_first() {
        let pile = [item(0, 1, 3, 0.5)];
        let beside = |t: f64| {
            let c = drawn(&pile, t).0;
            [c[1].at[0] - c[0].at[0], c[1].at[2] - c[0].at[2]]
        };
        let (a, b) = (beside(0.0), beside(1.5));
        let len = |v: [f32; 2]| (v[0] * v[0] + v[1] * v[1]).sqrt();
        assert!((len(a) - len(b)).abs() < 1e-5, "as far off as before");
        assert!((a[0] - b[0]).abs() > 0.05, "but carried round: {a:?} {b:?}");
    }

    #[test]
    fn far_away_is_not_drawn_and_a_far_anchor_changes_nothing() {
        let far = 0.5 + DRAW_DISTANCE as f64 + 1.0;
        assert!(drawn(&[item(0, 1, 1, far)], 0.0).0.is_empty());
        let shift = 1_048_576.0;
        let there = instances(
            &[item(0, 1, 1, shift + 0.3)],
            &LOOKS,
            0.7,
            [1_048_576, 0, 0],
            glam::Vec3::new(0.0, 11.0, 0.0),
        );
        assert_eq!(there, drawn(&[item(0, 1, 1, 0.3)], 0.7));
    }

    /// Every triangle faces the way its normal says, or the pipeline's
    /// back-face cull would eat it.
    fn faces_outward(v: &[FloorVertex]) {
        for t in v.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|i| glam::Vec3::from(t[i].pos));
            let n = (b - a).cross(c - a);
            assert!(n.dot(glam::Vec3::from(t[0].normal)) > 0.0, "{t:?}");
        }
    }

    #[test]
    fn the_cube_is_a_quarter_block_and_faces_outward() {
        let mut v = Vec::new();
        cube_mesh(&mut v);
        assert_eq!(v.len(), 36);
        assert!(v.iter().all(|x| x.pos.iter().all(|c| c.abs() == HALF)));
        faces_outward(&v);
        // Upright: on a side face the top of the picture is the top.
        assert!(v
            .iter()
            .filter(|x| x.normal[1] == 0.0)
            .all(|x| (x.uv[1] == 0.0) == (x.pos[1] > 0.0)));
    }

    #[test]
    fn a_picture_is_a_thin_thing_that_stands_on_its_lowest_texel() {
        let mut tile = vec![0u8; SIDE * SIDE * 4];
        tile[(5 * SIDE + 7) * 4..][..4].copy_from_slice(&[200, 100, 50, 255]);
        let mut v = Vec::new();
        flat_mesh(&tile, &mut v);
        assert_eq!(v.len(), 6 * 6, "one texel is a tiny box");
        faces_outward(&v);
        let texel = FLAT_SIZE / 16.0;
        let span = |a: usize| {
            let c = v.iter().map(|x| x.pos[a]);
            (
                c.clone().fold(f32::MAX, f32::min),
                c.fold(f32::MIN, f32::max),
            )
        };
        assert_eq!(span(1).0, -HALF, "it rests where a cube would");
        for a in 0..3 {
            assert!((span(a).1 - span(a).0 - texel).abs() < 1e-6);
        }
        let mut none = Vec::new();
        flat_mesh(&vec![0u8; SIDE * SIDE * 4], &mut none);
        assert!(none.is_empty());
    }

    #[test]
    fn a_pictures_clear_texels_take_its_colour() {
        let mut tile = [10, 20, 30, 255, 0, 0, 0, 0].to_vec();
        bleed(&mut tile);
        assert_eq!(tile, [10, 20, 30, 255, 10, 20, 30, 0]);
    }
}
