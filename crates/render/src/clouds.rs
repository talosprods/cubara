//! The clouds (light design §7.4): low heaps, flat under and round above, and
//! thin veils high over them.
//!
//! **What they are follows from the world's seed and its clock** ([`Clouds`]):
//! how much of the sky they take, where the wind has carried them, how they
//! have grown. Nothing of it is saved or sent, and every player of a world
//! sees the same ones.
//!
//! **What they cost a frame does not grow with how fine they are.** They are
//! drawn by compute shaders into a map of the sky's whole dome
//! (`cloud_map.wgsl`), a few small tiles at a time, over the seconds in which
//! hardly anything of them changes; the sky's pixels read two finished maps,
//! one going over into the next ([`Plan`]). The maps hold how much light and
//! shade shows where, not colours: those glide with the hour in every frame,
//! and so does the wind.

use glam::{DVec2, Vec3};

use crate::air::{between, clock};
use crate::sky::{on_screen_lerp, Heavens, Sky};

/// Whose clouds, and when.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clouds {
    /// The world's.
    pub seed: u64,
    /// The world's clock in days, all of them: 2.5 is noon of the third day.
    pub days: f64,
}

/// How far the wind carries the heaps in a day, in heights of their base:
/// straight up they pass at 0.17 degrees a second, a day being 3,000 s. The
/// veils, `VEILS_AT` times as high, pass slower.
const WIND: f64 = 9.0;
const VEIL_WIND: f64 = 0.6 * VEILS_AT * WIND;
const VEILS_AT: f64 = 3.6;

/// What one length of the noise is, in the same measure, for the heaps and for
/// the veils. `cloud_map.wgsl` has these and `VEILS_AT` too.
const PERIOD: f64 = 2.4;
const VEIL_PERIOD: f64 = 10.0;

/// The wind's way starts again after this many lengths of the noise, where
/// every part of it (`cloud_map.wgsl`) has come round. The numbers the shader
/// gets stay small on any day.
const ROUND: f64 = 32.0;

/// How fast a cloud becomes another one: how far a day moves the block of
/// noise up through the heaps, and up through the groups, in its own lengths.
const GROWTH: f64 = 5.0;
const REGROUPING: f64 = 0.4;

/// The weather's turns: how many times a day another amount of cloud is what
/// the sky is on its way to.
const TURNS: f64 = 3.0;

/// What the clouds are like at a moment.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Weather {
    /// How much of the sky the heaps and the veils take, 0..1.
    heaps: f32,
    veils: f32,
    /// How far the wind has carried the heaps, in heights of their base.
    way: DVec2,
    growth: f64,
    regrouping: f64,
}

/// A number from 0 to under 1 that belongs to this world, this question and
/// this turn (SplitMix64's mixer).
fn chance(seed: u64, question: u64, turn: i64) -> f64 {
    let mut v = seed
        ^ question.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (turn as u64).wrapping_mul(0xD1B5_4A32_D192_ED03);
    v = (v ^ (v >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    v = (v ^ (v >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    v ^= v >> 31;
    (v >> 11) as f64 / (1u64 << 53) as f64
}

impl Clouds {
    /// How far the wind has carried them by now, in heights of their base.
    pub(crate) fn way(self) -> DVec2 {
        self.weather().way
    }

    fn weather(self) -> Weather {
        let turn = (self.days * TURNS).floor();
        let k = self.days * TURNS - turn;
        let k = k * k * (3.0 - 2.0 * k);
        let over_the_turns = |question| {
            let at = |turn| chance(self.seed, question, turn);
            let (a, b) = (at(turn as i64), at(turn as i64 + 1));
            a + (b - a) * k
        };
        let c = over_the_turns(1);
        let from = std::f64::consts::TAU * chance(self.seed, 3, 0);
        Weather {
            // Mostly some heaps with much sky between them; nearly none as
            // often as half of it, and now and then heavy.
            heaps: (0.12 + 0.36 * c + 0.18 * c.powi(8)) as f32,
            veils: (0.22 + 0.45 * over_the_turns(2)) as f32,
            way: DVec2::new(from.cos(), from.sin()) * WIND * self.days,
            growth: self.days * GROWTH,
            regrouping: self.days * REGROUPING,
        }
    }
}

/// The clouds' colours at one hour, linear.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Colours {
    /// Of the light on the heaps: round what lights them, and far from it.
    pub(crate) light: [Vec3; 2],
    pub(crate) shade: Vec3,
    /// Of the veils, in the same two places.
    pub(crate) veil: [Vec3; 2],
    /// How strongly the heaps shine, and the veils: on every side, close round
    /// what lights them, and wide round it.
    pub(crate) shine: [Vec3; 2],
}

impl Colours {
    pub(crate) fn at(t: f32) -> Self {
        let (a, b, k) = between(&COLOURS, t.min(1.0 - t));
        let mix = |a, b| on_screen_lerp(a, b, k);
        let both = |a: [Vec3; 2], b: [Vec3; 2]| [mix(a[0], b[0]), mix(a[1], b[1])];
        Self {
            light: both(a.light, b.light),
            shade: mix(a.shade, b.shade),
            veil: both(a.veil, b.veil),
            shine: [0, 1].map(|i| a.shine[i].lerp(b.shine[i], k)),
        }
    }
}

/// The moon lights the clouds before this share of the day and after its
/// mirror, the sun between: also a while from under the horizon.
const BY_SUN: f32 = clock(2, 40);

const fn colours(
    light: [[f32; 3]; 2],
    shade: [f32; 3],
    veil: [[f32; 3]; 2],
    shine: [[f32; 3]; 2],
) -> Colours {
    Colours {
        light: [Vec3::from_array(light[0]), Vec3::from_array(light[1])],
        shade: Vec3::from_array(shade),
        veil: [Vec3::from_array(veil[0]), Vec3::from_array(veil[1])],
        shine: [Vec3::from_array(shine[0]), Vec3::from_array(shine[1])],
    }
}

/// By the moon the clouds near it have a bright edge and the others are dark
/// shapes before the stars; by the sun they are lit on every side.
const BY_MOON: [[f32; 3]; 2] = [[0.46, 0.075, 0.26], [0.50, 0.060, 0.0]];
const BY_DAY: [[f32; 3]; 2] = [[0.91, 0.054, 0.18], [0.80, 0.024, 0.09]];

/// From midnight to noon, as the air's (`air.rs`); provisional too. The veils
/// stand higher and keep the sun's light longer. **At [`BY_SUN`] nothing has a
/// side**: what lights them changes places there, and nothing may show of it.
const COLOURS: [(f32, Colours); 10] = [
    (
        clock(0, 0),
        colours(
            [[0.150, 0.200, 0.300], [0.036, 0.056, 0.110]],
            [0.0026, 0.0050, 0.0145],
            [[0.030, 0.050, 0.110], [0.007, 0.014, 0.046]],
            BY_MOON,
        ),
    ),
    // 02:15 and 21:45
    (
        clock(2, 15),
        colours(
            [[0.120, 0.157, 0.235], [0.034, 0.053, 0.104]],
            [0.0030, 0.0058, 0.017],
            [[0.032, 0.052, 0.112], [0.008, 0.016, 0.050]],
            BY_MOON,
        ),
    ),
    // 02:40 and 21:20: the sun's last light is gone and the moon's not there
    // yet.
    (
        BY_SUN,
        colours(
            [[0.010, 0.010, 0.014]; 2],
            [0.0055, 0.0090, 0.0290],
            [[0.026, 0.026, 0.064]; 2],
            [[0.70, 0.0, 0.0], [0.65, 0.0, 0.0]],
        ),
    ),
    // 03:00 and 21:00
    (
        clock(3, 0),
        colours(
            [[0.052, 0.019, 0.028], [0.014, 0.013, 0.030]],
            [0.010, 0.015, 0.044],
            [[0.170, 0.058, 0.076], [0.036, 0.030, 0.078]],
            BY_DAY,
        ),
    ),
    // 03:15 and 20:45
    (
        clock(3, 15),
        colours(
            [[0.205, 0.050, 0.040], [0.044, 0.028, 0.056]],
            [0.022, 0.029, 0.080],
            [[0.420, 0.100, 0.095], [0.095, 0.050, 0.110]],
            BY_DAY,
        ),
    ),
    // 03:45 and 20:15
    (
        clock(3, 45),
        colours(
            [[0.900, 0.260, 0.085], [0.300, 0.130, 0.170]],
            [0.080, 0.085, 0.190],
            [[1.000, 0.350, 0.170], [0.420, 0.200, 0.270]],
            BY_DAY,
        ),
    ),
    // 04:30 and 19:30
    (
        clock(4, 30),
        colours(
            [[1.400, 0.640, 0.200], [0.740, 0.400, 0.330]],
            [0.190, 0.195, 0.400],
            [[1.100, 0.640, 0.330], [0.700, 0.460, 0.480]],
            BY_DAY,
        ),
    ),
    // 05:15 and 18:45
    (
        clock(5, 15),
        colours(
            [[1.250, 0.850, 0.460], [0.950, 0.720, 0.520]],
            [0.310, 0.355, 0.540],
            [[0.960, 0.820, 0.620], [0.800, 0.740, 0.720]],
            BY_DAY,
        ),
    ),
    // 06:30 and 17:30
    (
        clock(6, 30),
        colours(
            [[1.050, 0.940, 0.780], [0.980, 0.920, 0.820]],
            [0.420, 0.485, 0.620],
            [[0.900, 0.880, 0.840], [0.860, 0.880, 0.900]],
            BY_DAY,
        ),
    ),
    (
        clock(12, 0),
        colours(
            [[1.000, 0.985, 0.960]; 2],
            [0.480, 0.565, 0.700],
            [[0.900, 0.930, 0.970]; 2],
            BY_DAY,
        ),
    ),
];

/// How far under a sun on the horizon the light on the clouds seems to come
/// from: 8 degrees. From the sun itself their dark undersides would be all the
/// land sees of them at dusk; from much lower they are lit all over, and lose
/// their shape. Chosen by pictures of 4, 8 and 14 degrees.
const LOWERED: f32 = 0.14;

/// Toward what lights the clouds, and toward where the light on them comes
/// from, which is under a low sun ([`LOWERED`]).
pub(crate) fn lit_by(sky: &Heavens) -> (Vec3, Vec3) {
    if !(BY_SUN..=1.0 - BY_SUN).contains(&sky.hour) {
        return (sky.moon, sky.moon);
    }
    let mut light = sky.sun;
    let k = (sky.sun.y / 0.35).clamp(0.0, 1.0);
    light.y = if sky.sun.y > 0.0 {
        sky.sun.y - LOWERED * (1.0 - k * k * (3.0 - 2.0 * k))
    } else {
        0.3 * sky.sun.y - LOWERED
    };
    (sky.sun, light.normalize())
}

/// How long the sky goes over from one map into the next, in days: 4 s of the
/// game's 3,000. In that time the sun goes a third of a degree and a cloud
/// changes by less than one step of the noise.
const EVERY: f64 = 1.0 / 750.0;

/// The map's side and a tile's, in texels (`cloud_map.wgsl`'s `TILE`): 0.14
/// degrees of sky to a texel.
pub(crate) const MAP: u32 = 1024;
const TILE: u32 = 32;

const fn tiles_of(side: u32) -> u32 {
    (side / TILE) * (side / TILE)
}

/// The most tiles a frame draws, and the fewest: they are saved up until there
/// are as many, for a compute pass costs a fast machine more than a tile in it.
/// The first map takes 64 frames; after that, one of 60 frames a second in four
/// draws some, and one of 1,000 in sixty.
const MOST: u32 = 16;

/// Two maps that show, the second taking over from the first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pair {
    /// Their moments. There is no first one where clouds come up out of a clear
    /// sky, and one moment twice is one map alone.
    pub(crate) from: Option<f64>,
    pub(crate) to: f64,
    /// The second has other clouds, not the same ones a while on: where they
    /// come up, and after a jump of the clock.
    pub(crate) others: bool,
}

/// Which moments the maps show, and what of the next one is drawn. While the
/// second map takes over from the first, a third is drawn, of the moment at
/// which it will have taken over in its turn.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Plan {
    /// How many a map has.
    tiles: u32,
    /// The maps that show, once there are any, and when the second one began
    /// to take over.
    shown: Option<Pair>,
    since: f64,
    /// How long that takes. More than [`EVERY`] when the clock runs too fast
    /// for this machine to draw a map in that.
    every: f64,
    /// The moment of the map being drawn, how many of its tiles are, and how
    /// many frames there have been since the last one was whole.
    next: f64,
    done: u32,
    frames: u32,
    /// The clock has jumped since then.
    jumped: bool,
    /// The clock at the last look.
    seen: f64,
}

/// More than this between two frames is a jump of the clock, in days: a quarter
/// of an hour on it. A running one goes on by less, however fast a day is made
/// to pass for a look at it.
const JUMP: f64 = 1.0 / 96.0;

/// What a frame draws: tiles of the next map, from this one on, so many.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Step {
    first: u32,
    count: u32,
}

impl Plan {
    fn new(now: f64, tiles: u32) -> Self {
        Self {
            tiles,
            shown: None,
            since: now,
            every: EVERY,
            next: now,
            done: 0,
            frames: 0,
            jumped: false,
            seen: now,
        }
    }

    /// How far the second map has taken over from the first, 0..1.
    fn share(&self, now: f64) -> f32 {
        ((now - self.since) / self.every).clamp(0.0, 1.0) as f32
    }

    /// Look at the clock; whether it has jumped. After a night slept through, or
    /// a window that stood still, the maps that show are kept as if that time
    /// had not been: no wind of it blows all at once. The next one is begun
    /// again, of the new time, and takes over from them in its turn.
    fn look(&mut self, now: f64) -> bool {
        let by = now - self.seen;
        let jumped = by.abs() > JUMP;
        if jumped {
            if let Some(pair) = &mut self.shown {
                pair.from = pair.from.map(|from| from + by);
                pair.to += by;
            }
            self.since += by;
            self.next += by;
            (self.jumped, self.done) = (true, 0);
        }
        self.seen = now;
        self.frames += 1;
        jumped
    }

    /// What this frame draws: of the first map as much as goes.
    fn step(&self, now: f64) -> Step {
        let due = if self.shown.is_none() {
            self.tiles
        } else {
            (f64::from(self.share(now)) * f64::from(self.tiles)) as u32
        };
        let left = due.saturating_sub(self.done);
        Step {
            first: self.done,
            count: if left < MOST && due < self.tiles {
                0
            } else {
                left.min(MOST)
            },
        }
    }

    /// The step was drawn; whether the next map is complete with it. It shows
    /// from now on: the third map is the second, the second the first.
    fn drawn(&mut self, step: Step, now: f64) -> bool {
        self.done += step.count;
        if self.done < self.tiles {
            return false;
        }
        let (from, others) = match self.shown {
            Some(pair) => (Some(pair.to), self.jumped),
            // Under a clock that stands still they would never come up.
            None if now == self.since => (Some(self.next), false),
            None => (None, true),
        };
        let to = self.next;
        self.shown = Some(Pair { from, to, others });
        // What the clock goes on in the fewest frames a map takes, and some.
        let a_frame = (now - self.since) / f64::from(self.frames);
        self.every = (1.25 * a_frame * f64::from(self.tiles / MOST)).max(EVERY);
        self.since = now;
        self.next = now + 2.0 * self.every;
        (self.done, self.frames, self.jumped) = (0, 0, false);
        true
    }

    /// How far the second map has taken over, and how far the wind has carried
    /// the clouds since the moment of each.
    fn drift(&self, clouds: Clouds) -> (f32, [f32; 4]) {
        let since = |days| (clouds.way() - Clouds { days, ..clouds }.way()).as_vec2();
        let to = self.shown.map_or(clouds.days, |pair| pair.to);
        let from = self.shown.and_then(|pair| pair.from).unwrap_or(to);
        let (from, to) = (since(from), since(to));
        (self.share(clouds.days), [from.x, from.y, to.x, to.y])
    }
}

/// `cloud_map.wgsl`'s `Weather`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct WeatherUniform {
    heaps: [f32; 4],
    veils: [f32; 4],
    light: [f32; 4],
    toward: [f32; 4],
    tiles: [u32; 4],
}

impl WeatherUniform {
    fn new(clouds: Clouds, first: u32) -> Self {
        let w = clouds.weather();
        let sky = Sky::at(clouds.days.rem_euclid(1.0) as f32).heavens;
        let (toward, light) = lit_by(&sky.expect("an hour has a sky"));
        let round = |v: f64| v.rem_euclid(ROUND) as f32;
        let heaps = w.way / PERIOD;
        let veils = w.way * (VEIL_WIND / WIND / VEIL_PERIOD);
        Self {
            heaps: [
                round(heaps.x),
                round(heaps.y),
                w.growth.rem_euclid(1.0) as f32,
                w.heaps,
            ],
            veils: [
                round(veils.x),
                round(veils.y),
                w.regrouping.rem_euclid(1.0) as f32,
                w.veils,
            ],
            light: light.extend(0.0).to_array(),
            toward: toward.extend(0.0).to_array(),
            tiles: [first, 0, 0, 0],
        }
    }
}

/// The block of noise the clouds are cut from, in texels a side, and how many
/// of its layers a frame draws until all are there.
const NOISE: u32 = 96;
const LAYERS: u32 = 4;

const NOISE_WGSL: &str = concat!(
    include_str!("shaders/scramble.wgsl"),
    include_str!("shaders/cloud_noise.wgsl")
);
const MAP_WGSL: &str = concat!(
    include_str!("shaders/scramble.wgsl"),
    include_str!("shaders/dome.wgsl"),
    include_str!("shaders/cloud_map.wgsl")
);

/// The maps, what draws them, and how far they are.
pub(crate) struct CloudMaps {
    clouds: Clouds,
    plan: Plan,
    layers: u32,
    layer: wgpu::Buffer,
    noise: (wgpu::ComputePipeline, wgpu::BindGroup),
    weather: wgpu::Buffer,
    draw: wgpu::ComputePipeline,
    /// The three: the first that shows, the second, the one being drawn.
    maps: [(wgpu::TextureView, wgpu::BindGroup); 3],
}

pub(crate) fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

/// A texture of whole bytes that a compute shader writes and a shader reads.
fn drawn_texture(
    device: &wgpu::Device,
    label: &str,
    size: wgpu::Extent3d,
    dimension: wgpu::TextureDimension,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension,
            format: wgpu::TextureFormat::Rgba8Unorm,
            // Copied from by the tests alone, which look at what was drawn.
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

impl CloudMaps {
    /// `side`: how many texels wide a map is, [`MAP`] in the game.
    pub(crate) fn new(device: &wgpu::Device, clouds: Clouds, side: u32) -> Self {
        let uniform = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let pipeline = |label, source: &'static str, entry| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let layer = uniform("cloud-noise-layer", 16);
        let weather = uniform(
            "cloud-weather",
            std::mem::size_of::<WeatherUniform>() as u64,
        );
        let noise = drawn_texture(
            device,
            "cloud-noise",
            wgpu::Extent3d {
                width: NOISE,
                height: NOISE,
                depth_or_array_layers: NOISE,
            },
            wgpu::TextureDimension::D3,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud-noise-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let noise_pipeline = pipeline("cloud-noise-pipeline", NOISE_WGSL, "cs_noise");
        let noise_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud-noise-group"),
            layout: &noise_pipeline.get_bind_group_layout(0),
            entries: &[
                entry(0, wgpu::BindingResource::TextureView(&noise)),
                entry(1, layer.as_entire_binding()),
            ],
        });
        let draw = pipeline("cloud-map-pipeline", MAP_WGSL, "cs_map");
        let maps = [0, 1, 2].map(|_| {
            let map = drawn_texture(
                device,
                "cloud-map",
                wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
                wgpu::TextureDimension::D2,
            );
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud-map-group"),
                layout: &draw.get_bind_group_layout(0),
                entries: &[
                    entry(0, weather.as_entire_binding()),
                    entry(1, wgpu::BindingResource::TextureView(&noise)),
                    entry(2, wgpu::BindingResource::Sampler(&sampler)),
                    entry(3, wgpu::BindingResource::TextureView(&map)),
                ],
            });
            (map, group)
        });
        Self {
            clouds,
            plan: Plan::new(clouds.days, tiles_of(side)),
            layers: 0,
            layer,
            noise: (noise_pipeline, noise_group),
            weather,
            draw,
            maps,
        }
    }

    /// The clouds of the next frame, and whether the clock has jumped to them.
    /// Another world's have nothing of these.
    pub(crate) fn look(&mut self, clouds: Clouds) -> bool {
        if clouds.seed != self.clouds.seed {
            self.plan = Plan::new(clouds.days, self.plan.tiles);
        }
        self.clouds = clouds;
        self.plan.look(clouds.days)
    }

    /// Draw what is due of the next map; whether another two show from now
    /// on. How many tiles that took goes to `tiles`, and the pass begins the
    /// frame's time if nothing before it has (`begin`).
    pub(crate) fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        tiles: &mut u32,
        begin: &mut Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) -> bool {
        let (pipeline, group, size);
        let mut step = None;
        if self.layers < NOISE {
            queue.write_buffer(&self.layer, 0, bytemuck::bytes_of(&[self.layers, 0, 0, 0]));
            (pipeline, group) = (&self.noise.0, &self.noise.1);
            size = [NOISE / 8, NOISE / 8, LAYERS];
            self.layers += LAYERS;
        } else {
            let now = self.plan.step(self.clouds.days);
            if now.count == 0 {
                return false;
            }
            let of = Clouds {
                days: self.plan.next,
                ..self.clouds
            };
            let uniform = WeatherUniform::new(of, now.first);
            queue.write_buffer(&self.weather, 0, bytemuck::bytes_of(&uniform));
            (pipeline, group) = (&self.draw, &self.maps[2].1);
            size = [TILE / 8, TILE / 8, now.count];
            *tiles += now.count;
            step = Some(now);
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("clouds"),
            timestamp_writes: begin.take(),
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(size[0], size[1], size[2]);
        drop(pass);
        let complete = step.is_some_and(|step| self.plan.drawn(step, self.clouds.days));
        if complete {
            self.maps.rotate_left(1);
        }
        complete
    }

    /// The two maps that show, once there are any, without a first one as
    /// [`Pair`] says.
    pub(crate) fn shown(&self) -> Option<(Option<&wgpu::TextureView>, &wgpu::TextureView)> {
        let Pair { from, to, .. } = self.plan.shown?;
        let from = from.map(|from| &self.maps[usize::from(from == to)].0);
        Some((from, &self.maps[1].0))
    }

    /// Of what moments those are.
    pub(crate) fn pair(&self) -> Option<Pair> {
        self.plan.shown
    }

    /// How far the second has taken over, and how far the wind has carried
    /// the clouds since the moment of each.
    pub(crate) fn drift(&self) -> (f32, [f32; 4]) {
        self.plan.drift(self.clouds)
    }

    /// Draw the whole map of exactly this moment: a single picture has no next
    /// frame to wait for.
    pub(crate) fn finish(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let now = self.clouds.days;
        let exact = |pair: Pair| (pair.from, pair.to) == (Some(now), now);
        // After a jump an old map goes by the time of now, and is not of it.
        if !self.plan.jumped && self.plan.shown.is_some_and(exact) {
            return;
        }
        self.plan = Plan::new(now, self.plan.tiles);
        loop {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("clouds-at-once"),
            });
            let complete = self.draw(queue, &mut encoder, &mut 0, &mut None);
            queue.submit([encoder.finish()]);
            if complete {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TILES: u32 = tiles_of(MAP);

    /// A plan seen through frames of `dt` seconds, a day taking `day` of them.
    struct Run {
        plan: Plan,
        now: f64,
        a_frame: f64,
    }

    /// One frame of it.
    struct Seen {
        tiles: u32,
        share: f32,
        turned: bool,
    }

    impl Run {
        fn new(fps: f64, day: f64) -> Self {
            let now = 100.3;
            Self {
                plan: Plan::new(now, TILES),
                now,
                a_frame: 1.0 / fps / day,
            }
        }

        fn frame(&mut self) -> Seen {
            self.now += self.a_frame;
            self.plan.look(self.now);
            let step = self.plan.step(self.now);
            let turned = step.count > 0 && self.plan.drawn(step, self.now);
            Seen {
                tiles: step.count,
                share: self.plan.share(self.now),
                turned,
            }
        }
    }

    /// **The clouds cost a frame a bounded piece of work, and most frames none,
    /// and nothing shows of the maps changing places**: at a turn the second map
    /// was all there was to see, and then it is the first and still all.
    #[test]
    fn a_map_is_drawn_evenly_and_turns_unseen() {
        for fps in [1000.0, 240.0, 60.0, 30.0] {
            let mut run = Run::new(fps, 3000.0);
            let first = (1..).find(|_| run.frame().turned).unwrap();
            assert_eq!(first, TILES / MOST, "frames until the first map");
            // It comes up out of a clear sky, from nothing.
            let first = run.plan.shown.unwrap();
            assert_eq!((first.from, run.plan.share(run.now)), (None, 0.0));
            assert!(first.others);
            let frames = (120.0 * fps) as usize;
            let (mut tiles, mut busy, mut turns, mut share) = (0, 0, 0, 0.0);
            for _ in 0..frames {
                let to = run.plan.shown.unwrap().to;
                let seen = run.frame();
                assert!(seen.tiles <= MOST, "{fps}: {} tiles", seen.tiles);
                tiles += seen.tiles;
                busy += u32::from(seen.tiles > 0);
                let step = (run.a_frame / EVERY) as f32 * 1.01;
                if seen.turned {
                    turns += 1;
                    assert!(share + step >= 1.0, "{fps}: turned at {share}");
                    assert!(seen.share <= step, "{fps}: began at {}", seen.share);
                    let next = run.plan.shown.unwrap();
                    assert_eq!((next.from, next.others), (Some(to), false));
                } else {
                    assert!((seen.share - share).abs() <= step, "{fps}: a jump");
                }
                share = seen.share;
            }
            // 120 s, 4 s to a map.
            assert!((29..=30).contains(&turns), "{fps}: {turns} maps");
            assert!((29 * TILES..=30 * TILES).contains(&tiles), "{fps}: {tiles}");
            assert!(busy <= 30 * TILES / MOST, "{fps}: {busy} frames drew some");
        }
    }

    /// A stopped clock (`--time`) has one map drawn, of exactly its moment,
    /// and no work after it. That one is there at once: by the clock it comes
    /// up it never would.
    #[test]
    fn a_clock_that_stands_still_draws_one_map() {
        let mut run = Run::new(60.0, 3000.0);
        run.a_frame = 0.0;
        let tiles: u32 = (0..1000).map(|_| run.frame().tiles).sum();
        assert_eq!(tiles, TILES);
        let map = run.plan.shown.unwrap();
        assert_eq!((map.from, map.to), (Some(run.now), run.now));
        assert!(!map.others, "nothing goes over into it");
    }

    /// **After a jump of the clock the old clouds stay where they are, and go
    /// over into the new time's** as one map does into the next: forward or back,
    /// by hours or by years, and also while the first ones still come up. In no
    /// frame do they change by more than in any other, nor does the wind of the
    /// time in between carry them.
    #[test]
    fn after_a_jump_of_the_clock_the_old_clouds_go_over_into_the_new() {
        for (frames, jump) in [(150, 0.4), (1000, 0.4), (1100, -0.4), (1000, 900.0)] {
            let mut run = Run::new(60.0, 3000.0);
            for _ in 0..frames {
                run.frame();
            }
            let drift = |run: &Run| {
                let days = run.now;
                run.plan.drift(Clouds { seed: 7, days })
            };
            let old = run.plan.shown.unwrap().to;
            let (mut share, mut way) = drift(&run);
            run.now += jump;
            let landed = run.now;
            let step = (run.a_frame / EVERY) as f32 * 1.01;
            let mut tiles = 0;
            let wait = (1..).find(|_| {
                let seen = run.frame();
                assert!(seen.tiles <= MOST, "{jump}: {} tiles", seen.tiles);
                tiles += seen.tiles;
                if !seen.turned {
                    assert!((seen.share - share).abs() <= step, "{jump}: a leap");
                    let (_, now) = drift(&run);
                    let gust = now.iter().zip(way).map(|(a, b)| (a - b).abs());
                    assert!(gust.fold(0.0, f32::max) < 1e-4, "{jump}: {way:?}, {now:?}");
                    (share, way) = (seen.share, now);
                }
                seen.turned
            });
            assert!(share + step >= 1.0, "{jump}: turned at {share}");
            assert_eq!(tiles, TILES, "{jump}: a map with tiles of the old time");
            // 4 s, and the 64 frames that a map takes at least.
            assert!(wait.unwrap() <= 4 * 60 + TILES / MOST, "{jump}: {wait:?}");
            let pair = run.plan.shown.unwrap();
            assert!((pair.from.unwrap() - old - jump).abs() < EVERY / 100.0);
            let ahead = (pair.to - landed) / EVERY;
            assert!((0.0..=2.0).contains(&ahead), "{jump}: a map {ahead} on");
            assert!(pair.others, "{jump}: taken for the same clouds");
        }
        // Before there is any map, the first one is the new time's.
        let mut run = Run::new(60.0, 3000.0);
        for _ in 0..30 {
            run.frame();
        }
        run.now += 0.4;
        let landed = run.now;
        let wait = (1..).find(|_| run.frame().turned);
        assert_eq!(wait, Some(TILES / MOST));
        let first = run.plan.shown.unwrap();
        let off = (first.to - landed).abs();
        assert!(first.from.is_none() && off < EVERY, "{off} days off");
    }

    /// A day in two minutes at 60 frames a second is more than a map in
    /// [`EVERY`]: each then takes longer to come up, and none jumps in.
    #[test]
    fn a_fast_clock_gives_every_map_longer() {
        let mut run = Run::new(60.0, 120.0);
        let mut share = 1.0;
        let mut turns = 0;
        for _ in 0..3000 {
            let seen = run.frame();
            assert!(seen.tiles <= MOST);
            if seen.turned {
                turns += 1;
                if turns > 2 {
                    assert!(share > 0.95, "turned at {share}");
                    assert_eq!(seen.share, 0.0);
                }
            }
            share = seen.share;
        }
        assert!(turns > 25, "{turns} maps in 50 s");
    }

    /// **The shader measures as this file does**: a tile, and the clouds, whose
    /// wind is worked out here in lengths that `cloud_map.wgsl` has for itself.
    /// With one of those changed on one side the clouds would glide at another
    /// pace than they are drawn at, and step back at every new map.
    #[test]
    fn the_shader_has_the_same_lengths() {
        for line in [
            format!("const TILE: u32 = {TILE}u;"),
            format!("const PERIOD: f32 = {PERIOD:?};"),
            format!("const VEILS_AT: f32 = {VEILS_AT:?};"),
            format!("const VEIL_PERIOD: f32 = {VEIL_PERIOD:?};"),
        ] {
            assert!(MAP_WGSL.contains(&line), "cloud_map.wgsl has no: {line}");
        }
    }

    /// The same world at the same time has the same clouds, to the bit; with
    /// another seed or another day they are others.
    #[test]
    fn the_clouds_follow_from_the_seed_and_the_clock() {
        let of = |seed, days| {
            let uniform = WeatherUniform::new(Clouds { seed, days }, 0);
            bytemuck::bytes_of(&uniform).to_vec()
        };
        assert_eq!(of(7, 12.4), of(7, 12.4));
        assert_ne!(of(7, 12.4), of(8, 12.4));
        assert_ne!(of(7, 12.4), of(7, 13.4));
    }

    /// **Some days clear, some half covered, now and then heavy, and never
    /// shut**, over many worlds and days; and it changes over hours, not at
    /// once.
    #[test]
    fn some_days_are_clear_and_few_are_heavy() {
        let mut heaps = Vec::new();
        for seed in 0..40 {
            for quarter in 0..200 {
                let days = f64::from(quarter) / 4.0;
                let now = Clouds { seed, days }.weather();
                heaps.push(now.heaps);
                let days = days + 1.0 / 24.0 / 60.0;
                let next = Clouds { seed, days }.weather();
                assert!((next.heaps - now.heaps).abs() < 0.01);
                assert!((next.veils - now.veils).abs() < 0.01);
            }
        }
        let share = |of: &dyn Fn(f32) -> bool| {
            heaps.iter().filter(|h| of(**h)).count() as f32 / heaps.len() as f32
        };
        let clear = share(&|h| h < 0.22);
        let half = share(&|h| (0.30..0.45).contains(&h));
        let heavy = share(&|h| h > 0.50);
        assert!((0.15..0.35).contains(&clear), "clear: {clear}");
        assert!((0.25..0.60).contains(&half), "half covered: {half}");
        assert!((0.02..0.12).contains(&heavy), "heavy: {heavy}");
        assert!(heaps.iter().all(|h| *h < 0.67));
    }

    /// The whole map of each of `moments`, drawn one after another on one
    /// device; `None` without one.
    fn maps_of(moments: &[Clouds]) -> Option<Vec<Vec<u8>>> {
        const SIDE: u32 = 256;
        let pose = crate::CameraPose {
            eye: glam::DVec3::ZERO,
            look_dir: Vec3::X,
        };
        let (r, _assets) = crate::Renderer::offscreen(16, 16, pose, crate::ArenaCapacity::FLOOR)?;
        let mut maps = CloudMaps::new(r.device(), moments[0], SIDE);
        let draw = |&clouds: &Clouds| {
            maps.look(clouds);
            maps.finish(r.device(), r.queue());
            let map = maps.shown().expect("a finished map").1.texture();
            let all = wgpu::TextureAspect::All;
            crate::headless::read_texels(r.device(), r.queue(), map, all, SIDE, SIDE)
        };
        Some(moments.iter().map(draw).collect())
    }

    /// The share of the texels that differ by more than 8 of 255.
    fn differ(a: &[u8], b: &[u8]) -> f64 {
        crate::headless::compare(a, b, 8).differing_fraction
    }

    /// **Every player sees the same clouds**: a map of them follows from the
    /// world's seed and its clock, to the bit, whatever was drawn before it and
    /// on another device too. Another world's are others, and so are the next
    /// day's.
    #[test]
    fn the_same_world_and_clock_have_the_same_clouds() {
        let _gpu = crate::gpu_lifecycle::lock();
        let of = |seed, days| Clouds { seed, days };
        let now = of(7, 4.5);
        let all = [now, of(8, 4.5), of(7, 5.5), now];
        let Some(maps) = maps_of(&all) else {
            crate::headless::skip_or_require_gpu("the_same_world_and_clock_have_the_same_clouds");
            return;
        };
        assert!(maps[0] == maps[3], "what was drawn before shows");
        assert!(maps[..1] == maps_of(&[now]).expect("a GPU"), "a device's");
        let (world, day) = (differ(&maps[0], &maps[1]), differ(&maps[0], &maps[2]));
        eprintln!("{world:.2} differs from another world's, {day:.2} from another day's");
        assert!(world > 0.2 && day > 0.2);
    }

    /// **Nothing shows of the wind's way starting again**: the moment before a
    /// map's numbers go round and the moment after have the same map. A part of
    /// the noise that has not come round then would put all its clouds
    /// somewhere else at once.
    #[test]
    fn the_winds_way_starts_again_unseen() {
        type Part = fn(&WeatherUniform) -> f32;
        let parts: [(&str, Part); 6] = [
            ("heaps, x", |w| w.heaps[0]),
            ("heaps, z", |w| w.heaps[1]),
            ("growth", |w| w.heaps[2]),
            ("veils, x", |w| w.veils[0]),
            ("veils, z", |w| w.veils[1]),
            ("groups", |w| w.veils[2]),
        ];
        // For each the moment before it goes round for the first time and the
        // moment after, found by halves.
        let moments = parts.map(|(_, part)| {
            let at = |days| part(&WeatherUniform::new(Clouds { seed: 7, days }, 0));
            let round = |a: f64, b: f64| (at(a) - at(b)).abs() > 0.4;
            let mut day = 1.0;
            while !round(day, day + 0.01) {
                day += 0.01;
            }
            let (mut before, mut after) = (day, day + 0.01);
            for _ in 0..24 {
                let middle = 0.5 * (before + after);
                if round(before, middle) {
                    after = middle;
                } else {
                    before = middle;
                }
            }
            [before, after].map(|days| Clouds { seed: 7, days })
        });
        let _gpu = crate::gpu_lifecycle::lock();
        let Some(maps) = maps_of(moments.as_flattened()) else {
            crate::headless::skip_or_require_gpu("the_winds_way_starts_again_unseen");
            return;
        };
        for ((name, _), pair) in parts.iter().zip(maps.as_chunks::<2>().0) {
            let off = differ(&pair[0], &pair[1]);
            eprintln!("{name}: {off:.4} of the map differs");
            assert!(off < 0.01, "{name}: {off:.4} of the map jumps");
        }
    }

    /// The light on the clouds goes from the sun's side to the moon's while
    /// there is next to none of it, and no colour of theirs has a side.
    #[test]
    fn the_light_changes_sides_in_the_dark() {
        for t in [BY_SUN, 1.0 - BY_SUN] {
            let now = Colours::at(t);
            let same = |[near, far]: [Vec3; 2]| (near - far).length() < 1e-3;
            assert!(same(now.light) && same(now.veil), "{t}: {now:?}");
            for shine in now.shine {
                assert!(
                    shine.truncate().y + shine.z < 1e-3,
                    "{t}: {shine} has a side"
                );
            }
            assert!(now.light[0].max_element() < 0.5 * now.shade.max_element());
            let side = |t: f32| lit_by(&Sky::at(t).heavens.unwrap()).1;
            let (night, day) = (if t < 0.5 { -1e-3 } else { 1e-3 }, 0.0);
            assert!(side(t + night).dot(side(t + day)) < 0.0, "{t}: one side");
        }
    }

    /// No colour of the clouds jumps: as the sky's own, by at most 2 of 255 in
    /// a second of the game's day.
    #[test]
    fn the_colours_change_smoothly() {
        let screen = |c: Vec3| c.to_array().map(|v| crate::sky::encode(v.min(1.0)) * 255.0);
        let at = |i: u32| {
            let c = Colours::at(i as f32 / 3000.0);
            [c.light[0], c.light[1], c.shade, c.veil[0], c.veil[1]].map(screen)
        };
        for i in 0..3000 {
            for (a, b) in at(i).iter().flatten().zip(at(i + 1).iter().flatten()) {
                assert!((a - b).abs() <= 2.0, "{i} s: from {a} to {b}");
            }
        }
    }
}
