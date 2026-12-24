//! What stands in the sky, drawn (light design §7.3, step 11): the sun, the
//! moon, the stars, and behind them the air's colours unless they are off.
//! `scene.rs` encodes it into its one pass, after everything opaque; where the
//! depth is not the far plane's nothing of it is shaded. What there is to draw
//! is [`Heavens`]'s, worked out from the hour (`sky.rs`); a frame without an hour
//! has none, and then nothing is bound or drawn.

use glam::{Mat3, Mat4, Vec3};

use crate::clouds::{lit_by, CloudMaps, Colours};
use crate::sky::Heavens;

const SKY_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/sky_colour.wgsl"),
    include_str!("shaders/scramble.wgsl"),
    include_str!("shaders/dome.wgsl"),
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
    turn: [[f32; 4]; 3],
    heap_light: [f32; 4],
    heap_shade: [f32; 4],
    veil: [f32; 4],
    way: [f32; 4],
    lit_by: [f32; 4],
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
    fn new(view_proj: Mat4, h: &Heavens, clouds: Option<&CloudMaps>) -> Self {
        let ray = rays(view_proj);
        let turn = h.star_turn();
        // Without clouds the shader reads none of theirs.
        let (share, way) = clouds.map_or((0.0, [0.0; 4]), CloudMaps::drift);
        let colours = Colours::at(h.hour);
        let (body, _) = lit_by(h);
        Self {
            ray: [ray.x_axis, ray.y_axis, ray.z_axis].map(|c| vec4(c, 0.0)),
            sun: vec4(h.sun, crate::sky::SUN_HALF),
            moon: vec4(h.moon, crate::sky::MOON_HALF),
            sun_color: vec4(h.sun_color, h.air.glow_share),
            turn: [
                vec4(turn.x_axis, h.stars),
                vec4(turn.y_axis, 0.0),
                vec4(turn.z_axis, 0.0),
            ],
            heap_light: vec4(colours.light, share),
            heap_shade: vec4(colours.shade, 0.0),
            veil: vec4(colours.veil, 0.0),
            way,
            lit_by: vec4(body, 0.0),
        }
    }
}

/// The pipeline of the sun, the moon and the stars, and the one of the sky
/// behind them.
struct Pipelines {
    things: wgpu::RenderPipeline,
    gradient: wgpu::RenderPipeline,
}

/// The sky's pipelines, its uniform and the clouds' maps.
pub(crate) struct SkyPass {
    format: wgpu::TextureFormat,
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    buffer: wgpu::Buffer,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Stands in for the maps while there are none; nothing reads it then.
    blank: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    clear: Pipelines,
    /// The clouds and the pipelines that show them, made when a frame first
    /// has some and gone with the first that has none.
    clouds: Option<(CloudMaps, Pipelines)>,
    /// What the frame's sky holds, and the camera ([`SkyPass::set`]).
    now: Option<(Mat4, Heavens)>,
}

impl SkyPass {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        camera_bgl: &wgpu::BindGroupLayout,
    ) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky-uniform"),
            size: std::mem::size_of::<SkyUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let map = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky-bgl"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(1, map),
                entry(2, map),
                entry(
                    3,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud-map-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let blank = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("no-clouds"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky-shader"),
            source: wgpu::ShaderSource::Wgsl(SKY_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky-layout"),
            bind_group_layouts: &[Some(camera_bgl), Some(&bgl)],
            immediate_size: 0,
        });
        Self {
            bind_group: bind(device, &bgl, &buffer, [&blank; 2], &sampler),
            clear: Pipelines::new(device, format, &shader, &layout, false),
            clouds: None,
            format,
            shader,
            layout,
            buffer,
            bgl,
            sampler,
            blank,
            now: None,
        }
    }

    /// What the next frame's sky holds; `None` draws nothing.
    pub(crate) fn set(&mut self, view_proj: Mat4, now: Option<Heavens>) {
        self.now = now.map(|h| (view_proj, h));
    }

    /// The clouds of the frame ([`SkyPass::set`]), their maps made if there
    /// are none yet.
    fn clouds(&mut self, device: &wgpu::Device) -> Option<&mut CloudMaps> {
        let clouds = self.now.and_then(|(_, h)| h.clouds.filter(|_| h.gradient));
        let Some(clouds) = clouds else {
            if self.clouds.take().is_some() {
                self.bind(device);
            }
            return None;
        };
        let (maps, _) = self.clouds.get_or_insert_with(|| {
            (
                CloudMaps::new(device, clouds),
                Pipelines::new(device, self.format, &self.shader, &self.layout, true),
            )
        });
        maps.look(clouds);
        Some(maps)
    }

    /// Bind the maps that show.
    fn bind(&mut self, device: &wgpu::Device) {
        let shown = self.clouds.as_ref().and_then(|(maps, _)| maps.shown());
        self.bind_group = bind(
            device,
            &self.bgl,
            &self.buffer,
            shown.unwrap_or([&self.blank; 2]),
            &self.sampler,
        );
    }

    /// Before the scene's pass: draw what is due of the clouds' next map, and
    /// hand the frame's sky over. How many tiles of the map that took.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) -> u32 {
        let mut tiles = 0;
        let turned = self
            .clouds(device)
            .is_some_and(|maps| maps.draw(queue, encoder, &mut tiles));
        if turned {
            self.bind(device);
        }
        if let Some((view_proj, h)) = &self.now {
            let maps = self.clouds.as_ref().map(|(maps, _)| maps);
            queue.write_buffer(
                &self.buffer,
                0,
                bytemuck::bytes_of(&SkyUniform::new(*view_proj, h, maps)),
            );
        }
        tiles
    }

    /// Draw the clouds of the frame at once, at exactly its moment
    /// ([`CloudMaps::finish`]).
    pub(crate) fn finish(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if let Some(maps) = self.clouds(device) {
            maps.finish(device, queue);
            self.bind(device);
        }
    }

    /// Draw it into the scene's pass; how many draws that took. The camera's
    /// bind group is bound here, as every block of the pass does its own.
    pub(crate) fn encode(&self, pass: &mut wgpu::RenderPass<'_>, camera: &wgpu::BindGroup) -> u32 {
        let Some((_, h)) = &self.now else {
            return 0;
        };
        let pipelines = match &self.clouds {
            Some((maps, clouded)) if maps.shown().is_some() => clouded,
            _ => &self.clear,
        };
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &self.bind_group, &[]);
        let mut draws = 1;
        if h.gradient {
            pass.set_pipeline(&pipelines.gradient);
            pass.draw(0..3, 0..1);
            draws += 1;
        }
        pass.set_pipeline(&pipelines.things);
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

fn bind(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
    maps: [&wgpu::TextureView; 2],
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sky-bind-group"),
        layout: bgl,
        entries: &[
            entry(0, buffer.as_entire_binding()),
            entry(1, wgpu::BindingResource::TextureView(maps[0])),
            entry(2, wgpu::BindingResource::TextureView(maps[1])),
            entry(3, wgpu::BindingResource::Sampler(sampler)),
        ],
    })
}

impl Pipelines {
    fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
        clouds: bool,
    ) -> Self {
        let style = std::env::var("SKY_STYLE").ok().and_then(|s| s.parse().ok());
        let constants = [
            ("CLOUDS", f64::from(u8::from(clouds))),
            ("STYLE", style.unwrap_or(0.0)),
        ];
        let options = || wgpu::PipelineCompilationOptions {
            constants: &constants,
            ..Default::default()
        };
        let pipeline = |label, vs, fs, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some(vs),
                    buffers: &[],
                    compilation_options: options(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: options(),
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
        }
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
