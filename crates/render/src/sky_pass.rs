//! What stands in the sky, drawn (light design §7.3, step 11): the sun, the
//! moon, the stars, and behind them the air's colours unless they are off.
//! `scene.rs` encodes it into its one pass, after everything opaque; where the
//! depth is not the far plane's nothing of it is shaded. What there is to draw
//! is [`Heavens`]'s, worked out from the hour (`sky.rs`); a frame without an hour
//! has none, and then nothing is bound or drawn.
//!
//! **A pixel of sky reads one map** (§7.4): the air and the clouds, finished,
//! over the whole dome. Two of them change places; [`Redraw`] says which strips
//! of the next one a frame draws.

use std::ops::Range;

use glam::{DVec2, Vec3};

use crate::clouds::{entry, lit_by, CloudMaps, Clouds, Colours, Pair, MAP};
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

/// `sky.wgsl`'s `Star`.
const STAR_BYTES: u64 = 32;

/// `sky.wgsl`'s `SkyThings`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SkyUniform {
    sun: [f32; 4],
    moon: [f32; 4],
    sun_color: [f32; 4],
    turn: [[f32; 4]; 3],
    heap_light: [[f32; 4]; 2],
    veil: [[f32; 4]; 2],
    heap_shade: [f32; 4],
    shine: [[f32; 4]; 2],
    way: [f32; 4],
    lit_by: [f32; 4],
    drawn: [f32; 4],
}

fn vec4(v: Vec3, w: f32) -> [f32; 4] {
    [v.x, v.y, v.z, w]
}

/// Land lies no deeper than this under y = 0, in blocks: the deepest sea floors.
const DEEPEST: f32 = 6_500.0;

/// The sky is drawn at least this far under the horizon, as a slope: two
/// degrees. Land that is still being loaded leaves that open for a moment.
const UNDER: f32 = 0.035;

/// How far under the horizon sky can show, as a slope, to an eye at a height of
/// `eye` blocks: past `fog_end` the land has gone over into the haze, and ends.
/// Without fog there is no end, and the sky goes straight down.
fn reaches(eye: f32, fog_end: f32) -> f32 {
    let slope = (eye + DEEPEST).max(0.0) / fog_end.max(1e-3);
    slope.clamp(UNDER, 1e3)
}

impl SkyUniform {
    fn new(under: f32, h: &Heavens, clouds: Option<&CloudMaps>) -> Self {
        let turn = h.star_turn();
        let bare = Self {
            sun: vec4(h.sun, crate::sky::SUN_HALF),
            moon: vec4(h.moon, crate::sky::MOON_HALF),
            sun_color: vec4(h.sun_color, h.air.glow_share),
            turn: [
                vec4(turn.x_axis, h.stars),
                vec4(turn.y_axis, 0.0),
                vec4(turn.z_axis, 0.0),
            ],
            drawn: [under, 0.0, 0.0, 0.0],
            ..bytemuck::Zeroable::zeroed()
        };
        // The rest is the clouds', and without them the shader reads none of it.
        let Some(maps) = clouds else {
            return bare;
        };
        let (share, way) = maps.drift();
        let colours = Colours::at(h.hour);
        let (body, _) = lit_by(h);
        Self {
            heap_light: colours.light.map(|c| vec4(c, share)),
            veil: colours.veil.map(|c| vec4(c, 0.0)),
            heap_shade: vec4(colours.shade, 0.0),
            shine: colours.shine.map(|s| vec4(s, 0.0)),
            way,
            lit_by: vec4(body, 0.0),
            ..bare
        }
    }
}

/// A map of the finished sky is as fine as the clouds' own, and drawn in
/// strips of so many rows. A few large ones: every one is a compute pass, and
/// on a graphics chip that works on two frames at once each holds up the next.
const STRIP: u32 = 256;
const STRIPS: u32 = MAP / STRIP;
/// As the screen holds its colours, in the 256 steps that look alike. A shader
/// cannot write to that format: it is written as the plain one.
const WHOLE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const WHOLE_SHOWN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// How long one shows, in days: three tenths of a second of the game's 3,000.
/// The colours change by less than a step of the screen in that, and the wind
/// carries the picture on between two ([`SkyUniform::drawn`]).
const SHOWS: f32 = 1.0 / 10_000.0;

/// The same while one sky goes over into another ([`Pair`]): so much more of it
/// changes then that it would show in steps.
const TO_OTHERS: f32 = SHOWS / 4.0;

/// One that is older than this is no use any more: the clock has jumped, or no
/// eye has looked at the sky for a while.
const TOO_OLD: f32 = 4.0 * SHOWS;

/// What the finished sky is made of: the air's colours, or none, and the clouds
/// of two maps.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shown {
    gradient: bool,
    clouds: Option<Pair>,
}

/// **Which strips of the next map a frame draws**: as many as the clock has gone
/// on since the last map came to show, and all at once where the one that shows
/// is of no use. While the clock stands still there is nothing to draw.
#[derive(Clone, Copy, Debug, Default)]
struct Redraw {
    /// The hour the map that shows was drawn for.
    shows: Option<f32>,
    /// What there was to draw at the last look.
    of: Option<Shown>,
    /// Since when the next map is due, the hour it is drawn for, and how many
    /// of its strips are there.
    since: f32,
    begun: f32,
    done: u32,
}

impl Redraw {
    /// The strips of this frame. The first of a map takes the frame's moment and
    /// the others keep to it; with the last one it is whole, and shows.
    fn step(&mut self, hour: f32, of: Shown) -> Range<u32> {
        let turned = self.of.replace(of) != Some(of);
        // One map alone is there all at once.
        let alone = turned && of.clouds.is_none_or(|pair| pair.from == Some(pair.to));
        let old = self.shows.is_none_or(|of| (hour - of).abs() > TOO_OLD);
        let due = if alone || old {
            STRIPS
        } else {
            let to_others = of.clouds.is_some_and(|pair| pair.others);
            let shows = if to_others { TO_OTHERS } else { SHOWS };
            let share = (hour - self.since) / shows;
            ((share * STRIPS as f32).max(0.0) as u32).min(STRIPS)
        };
        // Strips of other clouds, or of another day, do not fit the rest.
        if turned || old {
            self.done = 0;
        }
        let strips = self.done..due.max(self.done);
        if strips.is_empty() {
            return strips;
        }
        if strips.start == 0 {
            self.begun = hour;
        }
        self.done = strips.end % STRIPS;
        if self.done == 0 {
            self.shows = Some(self.begun);
            self.since = hour;
        }
        strips
    }
}

/// The pipelines that differ with clouds and without: the sun and the moon, the
/// finished sky's map, and how much of each star is seen.
struct Pipelines {
    discs: wgpu::RenderPipeline,
    whole: wgpu::ComputePipeline,
    stars: wgpu::ComputePipeline,
}

/// A map of the finished sky.
struct Whole {
    view: wgpu::TextureView,
    /// Bound as the one to draw.
    target: wgpu::BindGroup,
    /// The moment it is drawn for: the pass's uniform then, and how far the
    /// wind had carried the clouds, if there are any in it.
    uniform: SkyUniform,
    way: Option<DVec2>,
}

/// The sky's pipelines, its uniform and the maps.
pub(crate) struct SkyPass {
    format: wgpu::TextureFormat,
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    map_layout: wgpu::PipelineLayout,
    buffer: wgpu::Buffer,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The finished sky and the stars on the screen.
    sky: wgpu::RenderPipeline,
    star: wgpu::RenderPipeline,
    /// The stars, as `cs_stars` wrote them with the map that shows.
    stars: wgpu::Buffer,
    /// The map of it that shows, and the one being drawn.
    whole: [Whole; 2],
    redraw: Redraw,
    /// What the second is drawn from: its moment's uniform, with the clouds.
    next_buffer: wgpu::Buffer,
    next_group: wgpu::BindGroup,
    /// An empty map of the clouds: what the first ones come up out of. While
    /// there are none it is bound as well, and nothing reads it.
    blank: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    clear: Pipelines,
    /// The clouds and the pipelines that show them, made when a frame first
    /// has some and gone with the first that has none.
    clouds: Option<(CloudMaps, Pipelines)>,
    /// How far under the horizon the frame's sky is drawn, and what it holds
    /// ([`SkyPass::set`]).
    now: Option<(f32, Heavens)>,
    /// The height of the frame's eye.
    eye: f32,
}

impl SkyPass {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        camera_bgl: &wgpu::BindGroupLayout,
    ) -> Self {
        let [buffer, next_buffer] = ["sky-uniform", "next-sky-uniform"].map(|label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<SkyUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let stages = wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE;
        let slot = |visibility, binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let map = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let of_bytes = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky-bgl"),
            entries: &[
                slot(stages, 0, of_bytes(wgpu::BufferBindingType::Uniform)),
                slot(stages, 1, map),
                slot(stages, 2, map),
                slot(stages, 3, filtering),
                slot(stages, 4, map),
            ],
        });
        let next_map = wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: WHOLE_FORMAT,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let written = of_bytes(wgpu::BufferBindingType::Storage { read_only: false });
        let next_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("next-sky-bgl"),
            entries: &[
                slot(wgpu::ShaderStages::COMPUTE, 0, next_map),
                slot(wgpu::ShaderStages::COMPUTE, 1, written),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud-map-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let texture = |label, side, usage, view_formats| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: WHOLE_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | usage,
                view_formats,
            })
        };
        let blank = texture("no-clouds", 1, wgpu::TextureUsages::empty(), &[])
            .create_view(&wgpu::TextureViewDescriptor::default());
        let stars = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("stars"),
            size: STARS as u64 * STAR_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        });
        let whole = [0, 1].map(|_| {
            let usage = wgpu::TextureUsages::STORAGE_BINDING;
            let map = texture("whole-sky", MAP, usage, &[WHOLE_SHOWN]);
            let view = |format, usage| {
                map.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(format),
                    usage: Some(usage),
                    ..Default::default()
                })
            };
            let next = view(WHOLE_FORMAT, usage);
            Whole {
                view: view(WHOLE_SHOWN, wgpu::TextureUsages::TEXTURE_BINDING),
                target: device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("next-sky-bind-group"),
                    layout: &next_bgl,
                    entries: &[
                        entry(0, wgpu::BindingResource::TextureView(&next)),
                        entry(1, stars.as_entire_binding()),
                    ],
                }),
                uniform: bytemuck::Zeroable::zeroed(),
                way: None,
            }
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
        let map_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("whole-sky-layout"),
            bind_group_layouts: &[Some(camera_bgl), Some(&bgl), Some(&next_bgl)],
            immediate_size: 0,
        });
        let sky = Stage {
            label: "sky-pipeline",
            stages: ["vs_sky", "fs_sky"],
            topology: wgpu::PrimitiveTopology::TriangleList,
            buffers: &[],
            blend: None,
            clouds: false,
        };
        let star = Stage {
            label: "stars-pipeline",
            stages: ["vs_star", "fs_star"],
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: STAR_BYTES,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
            })],
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            clouds: false,
        };
        let [sky, star] = [sky, star].map(|s| s.pipeline(device, format, &shader, &layout));
        Self {
            bind_group: bind(
                device,
                &bgl,
                &buffer,
                [&blank, &blank, &whole[0].view],
                &sampler,
            ),
            next_group: bind(device, &bgl, &next_buffer, [&blank; 3], &sampler),
            clear: Pipelines::new(device, format, &shader, [&layout, &map_layout], false),
            clouds: None,
            format,
            shader,
            layout,
            map_layout,
            sky,
            star,
            stars,
            whole,
            redraw: Redraw::default(),
            buffer,
            next_buffer,
            bgl,
            sampler,
            blank,
            now: None,
            eye: 0.0,
        }
    }

    /// What the next frame's sky holds; `None` draws nothing. It goes down to
    /// where the land ends ([`reaches`]) for an eye at a height of `eye` blocks.
    pub(crate) fn set(&mut self, eye: f32, fog_end: f32, now: Option<Heavens>) {
        self.eye = eye;
        self.now = now.map(|h| (reaches(eye, fog_end), h));
    }

    /// The fog of the next frame ends here instead, and the land with it.
    pub(crate) fn set_fog_end(&mut self, fog_end: f32) {
        if let Some((under, _)) = &mut self.now {
            *under = reaches(self.eye, fog_end);
        }
    }

    /// The clouds of the frame ([`SkyPass::set`]), their maps made if there
    /// are none yet.
    fn clouds(&mut self, device: &wgpu::Device) -> Option<&mut CloudMaps> {
        let clouds = self.now.and_then(|(.., h)| h.clouds.filter(|_| h.gradient));
        let Some(clouds) = clouds else {
            if self.clouds.take().is_some() {
                self.bind(device);
            }
            return None;
        };
        let (maps, _) = self.clouds.get_or_insert_with(|| {
            (
                CloudMaps::new(device, clouds, MAP),
                Pipelines::new(
                    device,
                    self.format,
                    &self.shader,
                    [&self.layout, &self.map_layout],
                    true,
                ),
            )
        });
        if maps.look(clouds) {
            // The finished sky is of the time before the jump, also where that
            // was the same hour of another day.
            self.redraw = Redraw::default();
        }
        Some(maps)
    }

    /// Bind the maps that show.
    fn bind(&mut self, device: &wgpu::Device) {
        let clouds = self.clouds.as_ref().and_then(|(maps, _)| maps.shown());
        let (from, to) = clouds.unwrap_or((None, &self.blank));
        let from = from.unwrap_or(&self.blank);
        let group =
            |buffer, whole| bind(device, &self.bgl, buffer, [from, to, whole], &self.sampler);
        // The one being drawn is not to be read.
        self.next_group = group(&self.next_buffer, &self.blank);
        self.bind_group = group(&self.buffer, &self.whole[0].view);
    }

    /// Before the scene's pass: hand the frame's sky over, and draw what is due
    /// of the clouds' next map and, `seen` (by an eye that is not in water), of
    /// the finished sky's. How many tiles and strips that took. The first pass
    /// it begins takes `begin`: the frame's time on the card is from there on.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        camera: &wgpu::BindGroup,
        seen: bool,
        begin: &mut Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) -> (u32, u32) {
        let mut tiles = 0;
        let turned = self
            .clouds(device)
            .is_some_and(|maps| maps.draw(queue, encoder, &mut tiles, begin));
        if turned {
            self.bind(device);
        }
        let Some((under, h)) = self.now else {
            return (tiles, 0);
        };
        let maps = self.clouds.as_ref().map(|(maps, _)| maps);
        let mut uniform = SkyUniform::new(under, &h, maps);
        let of = Shown {
            gradient: h.gradient,
            clouds: maps.and_then(CloudMaps::pair),
        };
        // Until a map of the clouds shows there is nothing the wind could carry.
        let way = of.clouds.and(h.clouds).map(Clouds::way);
        let strips = if seen {
            self.redraw.step(h.hour, of)
        } else {
            0..0
        };
        let whole = strips.end == STRIPS;
        if !strips.is_empty() {
            let next = &mut self.whole[1];
            if strips.start == 0 {
                (next.uniform, next.way) = (uniform, way);
            }
            next.uniform.drawn[1] = (strips.start * STRIP) as f32;
            queue.write_buffer(&self.next_buffer, 0, bytemuck::bytes_of(&next.uniform));
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("whole-sky"),
                timestamp_writes: begin.take(),
            });
            pass.set_bind_group(0, camera, &[]);
            pass.set_bind_group(1, &self.next_group, &[]);
            pass.set_bind_group(2, &self.whole[1].target, &[]);
            if h.gradient {
                pass.set_pipeline(&self.pipelines().whole);
                pass.dispatch_workgroups(MAP / 8, strips.len() as u32 * STRIP / 8, 1);
            }
            if whole {
                pass.set_pipeline(&self.pipelines().stars);
                pass.dispatch_workgroups(STARS.div_ceil(64), 1, 1);
            }
        }
        if whole {
            self.whole.swap(0, 1);
            self.bind(device);
        }
        // The wind goes on between two maps that have clouds in them.
        let since = way.zip(self.whole[0].way).map(|(now, then)| now - then);
        let since = since.unwrap_or_default().as_vec2();
        uniform.drawn[2..].copy_from_slice(&since.to_array());
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&uniform));
        let drawn = if h.gradient { strips.len() } else { 0 };
        (tiles, drawn as u32)
    }

    /// Show the map that shows for `hour` too: nothing is due of another.
    #[cfg(test)]
    pub(crate) fn hold(&mut self, hour: f32) {
        self.redraw.shows = Some(hour);
        self.redraw.since = hour;
    }

    /// The pipelines for what there is before the sky.
    fn pipelines(&self) -> &Pipelines {
        match &self.clouds {
            Some((maps, clouded)) if maps.shown().is_some() => clouded,
            _ => &self.clear,
        }
    }

    /// Draw the clouds of the frame at once, at exactly its moment
    /// ([`CloudMaps::finish`]), and all of the finished sky with it.
    pub(crate) fn finish(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if let Some(maps) = self.clouds(device) {
            maps.finish(device, queue);
            self.bind(device);
        }
        self.redraw = Redraw::default();
    }

    /// Draw it into the scene's pass; how many draws that took. The camera's
    /// bind group is bound here, as every block of the pass does its own.
    pub(crate) fn encode(&self, pass: &mut wgpu::RenderPass<'_>, camera: &wgpu::BindGroup) -> u32 {
        let Some((.., h)) = &self.now else {
            return 0;
        };
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &self.bind_group, &[]);
        let mut draws = 1;
        if h.gradient {
            pass.set_pipeline(&self.sky);
            pass.draw(0..36, 0..1);
            draws += 1;
        }
        // The stars first, so that the moon covers those behind it; by day
        // there are none.
        if h.stars > 0.0 {
            pass.set_pipeline(&self.star);
            pass.set_vertex_buffer(0, self.stars.slice(..));
            pass.draw(0..4, 0..STARS);
            draws += 1;
        }
        pass.set_pipeline(&self.pipelines().discs);
        pass.draw(0..4, 0..2);
        draws
    }
}

fn bind(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
    maps: [&wgpu::TextureView; 3],
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sky-bind-group"),
        layout: bgl,
        entries: &[
            entry(0, buffer.as_entire_binding()),
            entry(1, wgpu::BindingResource::TextureView(maps[0])),
            entry(2, wgpu::BindingResource::TextureView(maps[1])),
            entry(3, wgpu::BindingResource::Sampler(sampler)),
            entry(4, wgpu::BindingResource::TextureView(maps[2])),
        ],
    })
}

/// `sky.wgsl`'s constants: whether there are clouds.
fn with_clouds(clouds: bool) -> [(&'static str, f64); 1] {
    [("CLOUDS", f64::from(u8::from(clouds)))]
}

/// What is drawn at the far plane, and how.
struct Stage<'a> {
    label: &'a str,
    /// `sky.wgsl`'s vertex and fragment stage.
    stages: [&'a str; 2],
    topology: wgpu::PrimitiveTopology,
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    blend: Option<wgpu::BlendState>,
    clouds: bool,
}

impl Stage<'_> {
    fn pipeline(
        self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
    ) -> wgpu::RenderPipeline {
        let constants = with_clouds(self.clouds);
        let options = || wgpu::PipelineCompilationOptions {
            constants: &constants,
            ..Default::default()
        };
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(self.label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(self.stages[0]),
                buffers: self.buffers,
                compilation_options: options(),
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(self.stages[1]),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: self.blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: options(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: self.topology,
                ..Default::default()
            },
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
    }
}

impl Pipelines {
    fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        shader: &wgpu::ShaderModule,
        [layout, map_layout]: [&wgpu::PipelineLayout; 2],
        clouds: bool,
    ) -> Self {
        let compute = |label, stage| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(map_layout),
                module: shader,
                entry_point: Some(stage),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &with_clouds(clouds),
                    ..Default::default()
                },
                cache: None,
            })
        };
        let discs = Stage {
            label: "sun-and-moon-pipeline",
            stages: ["vs_disc", "fs_disc"],
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            buffers: &[],
            blend: None,
            clouds,
        };
        Self {
            discs: discs.pipeline(device, format, shader, layout),
            whole: compute("whole-sky-pipeline", "cs_sky"),
            stars: compute("next-stars-pipeline", "cs_stars"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(clouds: Option<Pair>) -> Shown {
        Shown {
            gradient: true,
            clouds,
        }
    }

    /// Two maps of the same clouds.
    const TWO: Pair = Pair {
        from: Some(0.5),
        to: 0.6,
        others: false,
    };

    /// **The sky is drawn down to where the land ends**, however high the eye and
    /// however near the fog, and no further than it needs to at a far one.
    #[test]
    fn no_gap_is_left_between_the_sky_and_the_lands_end() {
        for eye in [-300.0, 2.0, 70.0, 984.0, 3_000.0] {
            for fog_end in [150.0, 700.0, 4_000.0, 262_000.0] {
                let slope = reaches(eye, fog_end);
                let end = eye - slope * fog_end;
                assert!(end <= -DEEPEST + 1.0, "{eye} up, fog to {fog_end}: {end}");
            }
        }
        assert!(reaches(984.0, 262_000.0) < 0.04, "over a wide view");
        assert_eq!(reaches(70.0, 0.0), 1e3, "without fog");
    }

    /// **The finished sky is drawn by the clock** (§7.4): all of it at first, a
    /// quarter at a time after that, at most as often as [`SHOWS`] says, or
    /// [`TO_OTHERS`] while other clouds take over, and nothing while the clock
    /// stands still.
    #[test]
    fn the_finished_sky_is_drawn_in_step_with_the_clock() {
        // Frames of 1/60 s of the game's day: 18 to a map, or 5.
        let frame = 1.0 / 60.0 / 3000.0;
        for (others, maps) in [(false, 9..=10), (true, 35..=40)] {
            let clouds = with(Some(Pair { others, ..TWO }));
            let mut plan = Redraw::default();
            let mut hour = 0.5;
            assert_eq!(plan.step(hour, clouds), 0..STRIPS, "the first of all");
            for _ in 0..5 {
                assert_eq!(
                    plan.step(hour, clouds).len(),
                    0,
                    "a clock that stands still"
                );
            }
            let (mut next, mut whole, mut busy) = (0, 0, 0);
            for _ in 0..180 {
                hour += frame;
                let strips = plan.step(hour, clouds);
                if strips.is_empty() {
                    continue;
                }
                assert_eq!(strips.start, next, "a strip left out or drawn twice");
                assert!(strips.len() <= 1, "{strips:?} in one frame");
                busy += 1;
                next = strips.end % STRIPS;
                whole += u32::from(next == 0);
                let of = plan.shows.unwrap();
                assert!(hour - of < 2.0 * SHOWS, "a map of {of} at {hour}");
            }
            assert!(maps.contains(&whole), "{whole} maps in 3 s, {others}");
            assert!(busy <= 4 * maps.end(), "{busy} of 180 frames drew some");
            // A frame rate far below the maps' own: every frame has a new one.
            for _ in 0..4 {
                hour += 1.5 * SHOWS;
                plan.step(hour, clouds);
                let of = plan.shows.unwrap();
                assert!(hour - of < 2.0 * SHOWS, "a map of {of} at {hour}");
            }
        }
    }

    /// **A map that is of no use is replaced at once**, by one of the frame's own
    /// moment: after a jump of the clock, and when clouds come or go or are drawn
    /// anew. Strips of what was before do not get into it.
    #[test]
    fn a_jump_of_the_clock_shows_no_old_sky() {
        let clouds = with(Some(TWO));
        let alone = Pair {
            from: Some(0.6),
            ..TWO
        };
        let flat = Shown {
            gradient: false,
            clouds: None,
        };
        let quarter = SHOWS / STRIPS as f32;
        for (later, others) in [
            (0.3, clouds),
            (-0.2, clouds),
            (0.0, with(None)),
            (0.0, with(Some(alone))),
            (0.0, flat),
        ] {
            let mut plan = Redraw::default();
            plan.step(0.5, clouds);
            assert_eq!(plan.step(0.5 + 2.4 * quarter, clouds), 0..2);
            let hour = 0.5 + 2.5 * quarter + later;
            assert_eq!(plan.step(hour, others), 0..STRIPS, "{later} on, {others:?}");
            assert_eq!(plan.shows, Some(hour));
        }
        // The next two maps of the clouds, in the ordinary way: what is there of
        // the finished one is drawn from those before, and drawn again.
        let mut plan = Redraw::default();
        plan.step(0.5, clouds);
        plan.step(0.5 + 2.4 * quarter, clouds);
        let next = with(Some(Pair {
            from: Some(0.6),
            to: 0.7,
            others: false,
        }));
        assert_eq!(plan.step(0.5 + 2.5 * quarter, next), 0..2);
        assert_eq!(plan.step(0.5 + 3.4 * quarter, next), 2..3);
    }
}
