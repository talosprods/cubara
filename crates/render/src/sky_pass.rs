//! What stands in the sky, drawn (light design §7.3, step 11): the sun, the
//! moon, the stars, and behind a switch a colour gradient. `scene.rs` encodes
//! it into its one pass, after everything opaque; where the depth is not the
//! far plane's nothing of it is shaded. What there is to draw is
//! [`Heavens`]'s, worked out from the hour (`sky.rs`); a frame without an hour
//! has none, and then nothing is bound or drawn.

use glam::{Mat3, Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::sky::Heavens;

const SKY_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/sky.wgsl")
);

/// How many stars there are over the whole sphere; half of them stand above
/// the horizon. Chosen, not derived.
pub const STARS: u32 = 2_400;

/// The sun's and the moon's own instances, before the stars'.
const DISCS: u32 = 2;

/// `sky.wgsl`'s `SkyThings`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SkyUniform {
    ray: [[f32; 4]; 3],
    sun: [f32; 4],
    moon: [f32; 4],
    sun_color: [f32; 4],
    zenith: [f32; 4],
    glow: [f32; 4],
    turn: [[f32; 4]; 3],
}

fn vec4(v: Vec3, w: f32) -> [f32; 4] {
    [v.x, v.y, v.z, w]
}

/// The columns that make a pixel's place in clip space (x, y, 1) the direction
/// through it: the inverse of the projection of directions.
fn rays(view_proj: Mat4) -> Mat3 {
    let row = |i| view_proj.row(i).truncate();
    Mat3::from_cols(row(0), row(1), row(3))
        .transpose()
        .inverse()
}

impl SkyUniform {
    fn new(view_proj: Mat4, h: &Heavens) -> Self {
        let ray = rays(view_proj);
        let turn = h.star_turn();
        Self {
            ray: [ray.x_axis, ray.y_axis, ray.z_axis].map(|c| vec4(c, 0.0)),
            sun: vec4(h.sun, crate::sky::SUN_HALF),
            moon: vec4(h.moon, crate::sky::MOON_HALF),
            sun_color: vec4(h.sun_color, 1.0),
            zenith: vec4(h.zenith, 0.0),
            glow: vec4(crate::sky::GLOW, h.glow),
            turn: [
                vec4(turn.x_axis, h.stars),
                vec4(turn.y_axis, 0.0),
                vec4(turn.z_axis, 0.0),
            ],
        }
    }
}

/// The sky's pipelines and its uniform.
pub(crate) struct SkyPass {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    things: wgpu::RenderPipeline,
    gradient: wgpu::RenderPipeline,
    /// What the frame's sky holds, from [`SkyPass::write`].
    now: Option<Heavens>,
}

impl SkyPass {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        camera_bgl: &wgpu::BindGroupLayout,
    ) -> Self {
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sky-uniform"),
            contents: &[0; std::mem::size_of::<SkyUniform>()],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky-bind-group"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky-shader"),
            source: wgpu::ShaderSource::Wgsl(SKY_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky-layout"),
            bind_group_layouts: &[Some(camera_bgl), Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = |label, vs, fs, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: crate::render::DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    // Reversed-Z, and the sky at the far plane: it shows only
                    // where nothing was drawn.
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            things: pipeline(
                "sky-things-pipeline",
                "vs_thing",
                "fs_thing",
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ),
            gradient: pipeline("sky-gradient-pipeline", "vs_gradient", "fs_gradient", None),
            buffer,
            bind_group,
            now: None,
        }
    }

    /// What the next frame's sky holds; `None` draws nothing.
    pub(crate) fn write(&mut self, queue: &wgpu::Queue, view_proj: Mat4, now: Option<Heavens>) {
        if let Some(h) = &now {
            queue.write_buffer(
                &self.buffer,
                0,
                bytemuck::bytes_of(&SkyUniform::new(view_proj, h)),
            );
        }
        self.now = now;
    }

    /// Draw it into the scene's pass; how many draws that took. The camera's
    /// bind group is bound here, as every block of the pass does its own.
    pub(crate) fn encode(&self, pass: &mut wgpu::RenderPass<'_>, camera: &wgpu::BindGroup) -> u32 {
        let Some(h) = &self.now else {
            return 0;
        };
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &self.bind_group, &[]);
        let mut draws = 1;
        if h.gradient {
            pass.set_pipeline(&self.gradient);
            pass.draw(0..3, 0..1);
            draws += 1;
        }
        pass.set_pipeline(&self.things);
        // The stars first, so that the moon covers those behind it; by day
        // there are none.
        if h.stars > 0.0 {
            pass.draw(0..6, DISCS..DISCS + STARS);
            draws += 1;
        }
        pass.draw(0..6, 0..DISCS);
        draws
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pixels_ray_is_the_direction_the_camera_sees_there() {
        let pose = crate::CameraPose {
            eye: glam::DVec3::new(10.0, 80.0, -3.0),
            look_dir: glam::Vec3::new(0.4, 0.3, -0.8).normalize(),
        };
        let vp = pose.view_proj(16.0 / 9.0, crate::anchor::Anchor::default());
        let ray = rays(vp);
        let middle = (ray * Vec3::Z).normalize();
        assert!((middle - pose.look_dir).length() < 1e-4, "{middle}");
        for at in [glam::vec2(0.9, -0.7), glam::vec2(-0.3, 0.6)] {
            let clip = vp * (ray * at.extend(1.0)).extend(0.0);
            let back = clip.truncate().truncate() / clip.w;
            assert!((back - at).length() < 1e-3, "{at} came back as {back}");
        }
    }
}
