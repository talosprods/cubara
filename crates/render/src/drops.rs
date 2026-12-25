//! The drops that jump up where water falls and where it goes over an edge
//! (`docs/WATER_FLOW.md` section 7.7).
//!
//! The mesh of a chunk's water says where ([`Splash`]), and those places are
//! all there is: `drops.wgsl` works every drop out of its place and the clock.
//! They lie in one buffer beside the water's own ([`crate::water::WaterArena`]),
//! and the frame draws those of the nodes near the eye. A node without a fall
//! holds nothing here, and a frame with no fall near binds nothing.

use std::collections::BTreeMap;
use std::ops::Range;

use cubara_voxel::stream::{Splash, SplashKind, HIGHEST_FALL};
use cubara_voxel::{Chunk, WaterLook};

use crate::anchor::{self, Anchor};
use crate::arena::{NodeId, SlabAllocator};

/// Past how many blocks from the eye there is no drop, and from where on they
/// are fewer. Chosen: a drop at the first is a pixel and a half wide.
pub const DROPS_FAR: f32 = 40.0;
pub const DROPS_NEAR: f32 = 16.0;

/// How many places there is room for. Chosen: a flood's falls in every chunk
/// within [`DROPS_FAR`] are a tenth of it, and it is 192 KiB. A node past it
/// has no drops.
pub const PLACES: u32 = 16_384;

/// A [`Splash`] as `drops.wgsl` unpacks it. Word 0: x, y and z in sixteenths of
/// a block, nine bits each, y from a block under the chunk's floor; the way
/// its wall looks, two; a lip or a foot; and of a foot how high its fall is,
/// two. Word 1: its node's origin, fourteen bits; how deep under a lip the
/// water lands, in half blocks, 15 for deeper than is known; and what tells its
/// drops from other places', fourteen. Word 2: how much of the daylight
/// reaches it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Place([u32; 3]);

impl Place {
    fn new(splash: &Splash, origin: [i32; 3], node_index: u32) -> Self {
        let [x, y, z] = splash.at;
        let units = [x, y + 16, z].map(|v| v.clamp(0, 0x1FF) as u32);
        let (lip, blocks, deep) = match splash.kind {
            SplashKind::Foot { blocks } => (0, blocks.clamp(1, HIGHEST_FALL) - 1, 0),
            SplashKind::Lip { half_blocks } => (1, 0, half_blocks.map_or(15, |n| n.min(14))),
        };
        // Of its place in the world, so that a chunk made anew throws the same.
        let looks = (splash.looks + 1).wrapping_mul(0x2545_F491);
        let own = (0..3).fold(looks, |all, k| {
            let v = (origin[k] * 16).wrapping_add(splash.at[k]) as u32;
            (all.rotate_left(5) ^ v).wrapping_mul(0x9E37_79B1)
        });
        debug_assert!(node_index < 1 << 14);
        Self([
            units[0]
                | units[1] << 9
                | units[2] << 18
                | (splash.looks & 3) << 27
                | lip << 29
                | blocks << 30,
            node_index | deep << 14 | (own >> 18) << 18,
            u32::from(splash.sky),
        ])
    }
}

/// The places of one node.
struct Held {
    origin: [i32; 3],
    at: u32,
    n: u32,
}

/// The places of every resident node that has any.
pub(crate) struct Drops {
    buffer: wgpu::Buffer,
    room: SlabAllocator,
    nodes: BTreeMap<NodeId, Held>,
    warned_full: bool,
}

impl Drops {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("water-drops"),
                size: u64::from(PLACES) * std::mem::size_of::<Place>() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            room: SlabAllocator::new(PLACES),
            nodes: BTreeMap::new(),
            warned_full: false,
        }
    }

    /// `id`'s places in place of any it had, its corner at the block `origin`.
    pub(crate) fn insert(
        &mut self,
        queue: &wgpu::Queue,
        id: NodeId,
        (origin, node_index): ([i32; 3], u32),
        splashes: &[Splash],
    ) {
        self.remove(id);
        if splashes.is_empty() {
            return;
        }
        let n = splashes.len() as u32;
        let Some(at) = self.room.alloc(n) else {
            if !self.warned_full {
                log::warn!("no room for {n} places of drops: {PLACES} is chosen, not derived");
                self.warned_full = true;
            }
            return;
        };
        let places: Vec<Place> = splashes
            .iter()
            .map(|s| Place::new(s, origin, node_index))
            .collect();
        queue.write_buffer(
            &self.buffer,
            u64::from(at) * std::mem::size_of::<Place>() as u64,
            bytemuck::cast_slice(&places),
        );
        self.nodes.insert(id, Held { origin, at, n });
    }

    pub(crate) fn remove(&mut self, id: NodeId) {
        if let Some(held) = self.nodes.remove(&id) {
            self.room.free(held.at, held.n);
        }
    }

    /// The places of the nodes `drawn` that an `eye`, from `anchor`, may see
    /// drops of.
    fn near(
        &self,
        (anchor, eye): (Anchor, glam::Vec3),
        drawn: impl Fn(NodeId) -> bool,
    ) -> Vec<Range<u32>> {
        let nodes = self.nodes.iter();
        nodes
            .filter(|(id, held)| near(anchor::offset(held.origin, anchor), eye) && drawn(**id))
            .map(|(_, held)| held.at..held.at + held.n)
            .collect()
    }

    /// Draw them, `each` a place. Returns how many places were drawn.
    pub(crate) fn encode(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        (pipeline, camera, origins): (&wgpu::RenderPipeline, &wgpu::BindGroup, &wgpu::BindGroup),
        from: (Anchor, glam::Vec3),
        each: u8,
        drawn: impl Fn(NodeId) -> bool,
    ) -> u32 {
        if each == 0 {
            return 0;
        }
        let near = self.near(from, drawn);
        if near.is_empty() {
            return 0;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, origins, &[]);
        let stride = std::mem::size_of::<Place>() as u64;
        for run in &near {
            // A slice and not a first instance, as the trees do.
            let bytes = u64::from(run.start) * stride..u64::from(run.end) * stride;
            pass.set_vertex_buffer(0, self.buffer.slice(bytes));
            pass.draw(0..u32::from(each) * 6, 0..run.len() as u32);
        }
        near.iter().map(|run| run.len() as u32).sum()
    }
}

/// Whether a place in the chunk whose corner is `low` can be within
/// [`DROPS_FAR`] of `eye`.
fn near(low: glam::Vec3, eye: glam::Vec3) -> bool {
    // A surface may stand a little under its chunk's floor.
    let nearest = eye.clamp(low - glam::Vec3::Y, low + Chunk::SIZE as f32);
    nearest.distance(eye) <= DROPS_FAR
}

/// The drops' pipeline, how they look a constant of it.
pub fn build_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    camera_bgl: &wgpu::BindGroupLayout,
    origins_bgl: &wgpu::BindGroupLayout,
    look: &WaterLook,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("drops-shader"),
        source: wgpu::ShaderSource::Wgsl(crate::haze::DROPS_WGSL.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("drops-layout"),
        bind_group_layouts: &[Some(camera_bgl), Some(origins_bgl)],
        immediate_size: 0,
    });
    let constants = [
        ("drops_near", f64::from(DROPS_NEAR)),
        ("drops_far", f64::from(DROPS_FAR)),
        ("drops_high", f64::from(look.drops_high)),
    ];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("drops-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Place>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Uint32x3],
            })],
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: crate::render::DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            // Reversed-Z: nearer fragments have greater depth.
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_voxel::stream::ABOVE;
    use cubara_voxel::water::{MAX_DROPS, MAX_DROPS_HIGH};

    /// `name`'s value as `drops.wgsl` writes it.
    fn written(name: &str) -> f32 {
        let source = include_str!("shaders/drops.wgsl");
        let line = source
            .lines()
            .find(|l| l.contains(&format!(" {name}: f32 = ")));
        let line = line.unwrap_or_else(|| panic!("{name} is declared"));
        let value = line.rsplit("= ").next().unwrap().trim_end_matches(';');
        value.parse().unwrap()
    }

    /// A drop is down before it is thrown again, at any height that can be
    /// asked for and over any edge: else it would be gone in the air. And the
    /// clock and the reach are the ones the shader was given.
    #[test]
    fn no_throw_outlasts_its_turn() {
        let gravity = written("GRAVITY");
        let turn = written("CLOCK_SECONDS") / (written("THROWS") + written("MORE_THROWS"));
        let life = |high: f32, below: f32| {
            let up = (2.0 * gravity * high).sqrt();
            (up + (up * up + 2.0 * gravity * below).sqrt()) / gravity
        };
        // The deepest a lip's drop falls: 15 half blocks, for one past what a
        // sheet knows.
        assert!(ABOVE as f32 + 1.0 < 7.5);
        assert!(life(MAX_DROPS_HIGH, 0.125) < turn);
        assert!(life(0.25 * MAX_DROPS_HIGH, 7.5) < turn);
        let clock = cubara_voxel::water::CLOCK_SECONDS as f32;
        assert_eq!(written("CLOCK_SECONDS"), clock);
        assert_eq!(written("drops_far"), DROPS_FAR);
        assert_eq!(written("drops_near"), DROPS_NEAR);
        assert_eq!(written("drops_high"), WaterLook::GAME.drops_high);
        // `own` counts sixteen drops a place.
        const { assert!(MAX_DROPS <= 16) };
    }

    /// The chunks that are asked are those with a place in reach, and a surface
    /// a little under a chunk's floor counts as the chunk's.
    #[test]
    fn a_chunk_is_near_while_any_of_it_is() {
        let far = DROPS_FAR;
        let eye = glam::vec3(8.0, 8.0, 8.0);
        for way in [glam::Vec3::X, glam::Vec3::Z, glam::Vec3::NEG_X] {
            // From side to side: half a chunk of each.
            assert!(near(way * (far + 7.9), eye));
            assert!(!near(way * (far + 8.1), eye));
        }
        assert!(near(glam::Vec3::Y * (far + 8.9), eye));
        assert!(!near(glam::Vec3::Y * (far + 9.1), eye));
    }

    /// A place keeps its drops when its chunk is made anew, whatever slot it
    /// gets, and no two places near each other have the same.
    #[test]
    fn a_place_throws_its_own_drops() {
        let splash = |x: i32, looks: u32| Splash {
            at: [x, 64, 72],
            looks,
            kind: SplashKind::Foot { blocks: 2 },
            sky: 15,
        };
        let own = |x, looks, origin, node| Place::new(&splash(x, looks), origin, node).0[1] >> 18;
        assert_eq!(own(16, 0, [32, 0, 0], 3), own(16, 0, [32, 0, 0], 9));
        // The same block of the world, seen from two chunks.
        assert_eq!(own(256, 0, [32, 0, 0], 3), own(0, 0, [48, 0, 0], 3));
        let all: std::collections::BTreeSet<u32> = (0..16)
            .flat_map(|x| (0..4).map(move |looks| (16 * x, looks)))
            .map(|(x, looks)| own(x, looks, [32, 0, -64], 3))
            .collect();
        assert!(all.len() > 62, "{} of 64 differ", all.len());
    }
}
