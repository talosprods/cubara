//! **`morph.wgsl` against its CPU twin** (issue #475, decision 1).
//!
//! The distance morph lives twice: in `cubara_world::morph` (`morph_factor`
//! over `morph_metric`, its vertical part `slab_gap`), which the CPU tests
//! pin, and in `crates/render/src/shaders/morph.wgsl`, which the game runs.
//! Until this test nothing in CI read the shader's own arithmetic: the
//! review of 2026-12-01 put #462's slab rule back to the per-vertex rule in
//! the shader alone, and every test that draws with the morph stayed green
//! -- every such test looks from where the metric's horizontal part rules,
//! and the vertical part rules only from high over nearby ground (#460's
//! see-through line).
//!
//! So this runs the shader's functions -- the file the game compiles,
//! included here, not a copy of it -- in a compute pass over seeded inputs
//! and holds every output to the twin's: [`morph_factor`] with the bands
//! set so that the factor is the metric itself, scaled by an exact power of
//! two; with the game's own bands; `node_floor` against
//! [`cubara_render::node_floor`]; and `node_at_rest` -- where `mesh.wgsl`
//! seals toward the rest corner (#469) -- against [`node_at_rest`].

use cubara_world::morph::{
    morph_bands, morph_factor, morph_metric, node_at_rest, vertical_shift_blocks, MorphBand,
};

/// Serialises instance/device creation and teardown across this binary's
/// test threads (issues #265 and #412; see the module's own doc comment).
#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;

/// The file the game compiles into its terrain and tree shaders (`haze.rs`).
const MORPH_WGSL: &str = include_str!("../src/shaders/morph.wgsl");

/// What runs `morph.wgsl`'s functions: `frame` holding only the morph's two
/// fields (the shader reads no other, and WGSL resolves the name wherever it
/// is declared), the inputs, and one output per function.
const HARNESS_WGSL: &str = r#"
struct Frame {
    morph_band: array<vec4<f32>, 2>,
    morph_eye: array<vec4<f32>, 4>,
}
@group(0) @binding(0) var<uniform> frame: Frame;
// `at` in .xyz, `row` in .w.
@group(0) @binding(1) var<storage, read> points: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> levels: array<u32>;
@group(0) @binding(3) var<storage, read> lifted: array<f32>;
@group(0) @binding(4) var<storage, read_write> factors: array<f32>;
@group(0) @binding(5) var<storage, read_write> floors: array<f32>;
// Per point, whether the node whose origin is (x, row, z) is at rest.
@group(0) @binding(6) var<storage, read_write> rests: array<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i < arrayLength(&points)) {
        let p = points[i];
        factors[i] = morph_factor(p.xyz, p.w, levels[i]);
        rests[i] = select(0u, 1u, node_at_rest(vec3<f32>(p.x, p.w, p.z), levels[i]));
    }
    if (i < arrayLength(&lifted)) {
        floors[i] = node_floor(lifted[i]);
    }
}
"#;

/// How many inputs each case evaluates.
const SAMPLES: usize = 4096;

/// The width of [`Case::metric`]'s bands: a power of two, so that the factor
/// is the metric less the band's start, scaled exactly, on both sides.
const WIDE: f32 = 1_048_576.0;

/// How far apart, in units in the last place, the shader's metric and the
/// twin's may be -- and its factor, over and above the metric's spread over
/// the band. **Chosen, not derived**: the horizontal part is WGSL's `length`
/// (a square root of a dot product, which WGSL allows a few ulp) against the
/// twin's `hypot`, and a GPU may divide a few ulp off; the vertical part is
/// the same exact operations on both sides. Each of the shader faults this
/// test exists for moves the metric by whole blocks: hundreds of thousands
/// of ulp of the metric at these distances.
const ULPS: u32 = 8;

/// The game's vertical squash (the app's `VERTICAL_LOD_SQUASH`, which this
/// crate cannot see); the cases also run at 1 and 3.
const GAME_SQUASH: i32 = 2;

/// A small seeded generator (SplitMix64): the inputs are the same on every
/// run and every machine.
struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[lo, hi)`.
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * ((self.next() >> 40) as f32 / (1u64 << 24) as f32)
    }

    fn below(&mut self, n: u32) -> u32 {
        (self.next() % n as u64) as u32
    }
}

/// One uniform's worth of the morph and the inputs drawn under it.
struct Case {
    name: String,
    /// Per level: the eye its metric is measured from, relative to the
    /// anchor, and its band (`None`: the level does not morph).
    eyes: [[f32; 3]; 4],
    bands: [Option<MorphBand>; 4],
    squash: i32,
    /// `at` (relative to the anchor), `row`, level.
    inputs: Vec<([f32; 3], f32, u32)>,
}

/// A morph band no metric reaches, as the renderer writes it for a level
/// that does not morph (`render.rs`'s `MORPH_NEVER`).
const NEVER: f32 = 1.0e30;

impl Case {
    /// Inputs round each level's eye: a vertex out to `reach` blocks across
    /// the ground, on a row from 512 blocks under the anchor to 1,024 over
    /// it -- half of them a node's floor, half a tree's row -- standing
    /// within its node's height above that row.
    fn draw(&mut self, seed: u64, reach: f32) {
        let mut rng = Seeded(seed);
        self.inputs = (0..SAMPLES)
            .map(|_| {
                let level = rng.below(4);
                let eye = self.eyes[level as usize];
                let node = 16.0 * (1u32 << level) as f32;
                let mut row = rng.range(-512.0, 1024.0).floor();
                if rng.below(2) == 0 {
                    row = (row / node).floor() * node;
                }
                let (r, turn) = (rng.range(0.0, reach), rng.range(0.0, std::f32::consts::TAU));
                let at = [
                    eye[0] + r * turn.cos(),
                    row + rng.range(0.0, node),
                    eye[2] + r * turn.sin(),
                ];
                (at, row, level)
            })
            .collect();
    }

    /// Bands whose factor is the metric itself, less the level's number,
    /// over [`WIDE`] -- each level's start apart, so that a factor taken
    /// from another level's band shows -- with each level's eye a little
    /// apart from the others' for the same reason.
    fn metric(eye: [f32; 3], squash: i32, seed: u64) -> Self {
        let mut eyes = [eye; 4];
        for (l, e) in eyes.iter_mut().enumerate() {
            *e = [
                e[0] + 7.0 * l as f32,
                e[1] + 3.0 * l as f32,
                e[2] - 5.0 * l as f32,
            ];
        }
        let mut case = Self {
            name: format!("the metric itself, eye {eye:?}, squash {squash}"),
            eyes,
            bands: std::array::from_fn(|l| {
                Some(MorphBand {
                    start: l as f32,
                    end: l as f32 + WIDE,
                })
            }),
            squash,
            inputs: Vec::new(),
        };
        case.draw(seed, 600.0);
        case
    }

    /// The game's bands (`morph_bands` over the default ring schedule) and
    /// one eye for every level, as the game draws.
    fn game(eye: [f32; 3], seed: u64) -> Self {
        let mut case = Self {
            name: format!("the game's bands, eye {eye:?}"),
            eyes: [eye; 4],
            bands: morph_bands(cubara_world::node::DEFAULT_RING_SCHEDULE, GAME_SQUASH),
            squash: GAME_SQUASH,
            inputs: Vec::new(),
        };
        case.draw(seed, 1200.0);
        case
    }

    /// The game's bands with each level's eye 90 to 270 blocks apart from
    /// the others', as a measurement sets them (`Renderer::set_morph_eyes`):
    /// so that a node's farthest corner taken from another level's eye
    /// shows.
    fn game_apart(eye: [f32; 3], seed: u64) -> Self {
        let mut case = Self::game(eye, seed);
        case.name = format!("the game's bands, each level's eye apart, eye {eye:?}");
        for (l, e) in case.eyes.iter_mut().enumerate() {
            *e = [e[0] + 90.0 * l as f32, e[1], e[2] - 70.0 * l as f32];
        }
        case.draw(seed, 1200.0);
        case
    }

    /// The uniform the shader reads: `render.rs`'s `MorphParams::band_uniform`
    /// and `FrameUniform::with_morph`, laid out as `frame`'s two fields.
    fn uniform(&self) -> [[f32; 4]; 6] {
        let b = |l: usize| self.bands[l].map_or((NEVER, NEVER), |b| (b.start, b.end));
        let mut u = [[0.0; 4]; 6];
        u[0] = [b(0).0, b(0).1, b(1).0, b(1).1];
        u[1] = [b(2).0, b(2).1, b(3).0, b(3).1];
        for (l, e) in self.eyes.iter().enumerate() {
            u[2 + l] = [e[0], e[1], e[2], 0.0];
        }
        u[2][3] = self.squash as f32;
        u[3][3] = vertical_shift_blocks(self.squash);
        u
    }

    /// The twin's factor for input `k`, and its metric.
    fn twin(&self, k: usize) -> (f32, f32) {
        let (at, row, level) = self.inputs[k];
        let metric = morph_metric(at, row, level, self.eyes[level as usize], self.squash);
        let band = self.bands[level as usize].unwrap_or(MorphBand {
            start: NEVER,
            end: NEVER,
        });
        (morph_factor(metric, band), metric)
    }
}

/// How many representable `f32`s lie between `a` and `b` (both finite).
fn ulps_apart(a: f32, b: f32) -> u32 {
    let key = |x: f32| {
        let bits = x.to_bits() as i32;
        if bits < 0 {
            i32::MIN - bits
        } else {
            bits
        }
    };
    key(a).abs_diff(key(b))
}

fn test_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = cubara_render::new_instance();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("cubara-test-morph-parity-device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    }))
    .ok()
}

/// Run the harness once: `case`'s inputs through `morph_factor` and, each
/// as the origin of a node, `node_at_rest`, and `lifted` through
/// `node_floor`. The three outputs, in input order.
fn run(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &wgpu::ComputePipeline,
    case: &Case,
    lifted: &[f32],
) -> (Vec<f32>, Vec<f32>, Vec<u32>) {
    use wgpu::util::DeviceExt;
    let storage = |label: &str, contents: &[u8]| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents,
            usage: wgpu::BufferUsages::STORAGE,
        })
    };
    let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("morph-parity-frame"),
        contents: bytemuck::cast_slice(&case.uniform()),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let points: Vec<[f32; 4]> = case
        .inputs
        .iter()
        .map(|&(at, row, _)| [at[0], at[1], at[2], row])
        .collect();
    let levels: Vec<u32> = case.inputs.iter().map(|&(_, _, l)| l).collect();
    let points = storage("morph-parity-points", bytemuck::cast_slice(&points));
    let levels = storage("morph-parity-levels", bytemuck::cast_slice(&levels));
    let lifted_buf = storage("morph-parity-lifted", bytemuck::cast_slice(lifted));
    let output = |label: &str, n: usize| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (n * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    };
    let factors = output("morph-parity-factors", case.inputs.len());
    let floors = output("morph-parity-floors", lifted.len());
    let rests = output("morph-parity-rests", case.inputs.len());
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("morph-parity-bind"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            (0, &uniform),
            (1, &points),
            (2, &levels),
            (3, &lifted_buf),
            (4, &factors),
            (5, &floors),
            (6, &rests),
        ]
        .map(|(binding, buffer)| wgpu::BindGroupEntry {
            binding,
            resource: buffer.as_entire_binding(),
        }),
    });
    let readback = |n: usize| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("morph-parity-readback"),
            size: (n * 4) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let (factors_back, floors_back) = (readback(case.inputs.len()), readback(lifted.len()));
    let rests_back = readback(case.inputs.len());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("morph-parity-encoder"),
    });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("morph-parity-pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        let n = case.inputs.len().max(lifted.len()) as u32;
        pass.dispatch_workgroups(n.div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&factors, 0, &factors_back, 0, factors.size());
    encoder.copy_buffer_to_buffer(&floors, 0, &floors_back, 0, floors.size());
    encoder.copy_buffer_to_buffer(&rests, 0, &rests_back, 0, rests.size());
    queue.submit(std::iter::once(encoder.finish()));
    let read = |buffer: &wgpu::Buffer| -> Vec<f32> {
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map readback"));
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range().expect("read back mapped range");
        let out = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        drop(data);
        buffer.unmap();
        out
    };
    let rests = read(&rests_back).iter().map(|r| r.to_bits()).collect();
    (read(&factors_back), read(&floors_back), rests)
}

/// What [`parity`] found: how many outputs differ (and the first few, said
/// out), how many factors were held, in how many of them the vertical part
/// ruled the metric, and how close the rest came.
struct Parity {
    wrong: usize,
    shown: Vec<String>,
    total: usize,
    vertical: usize,
    worst_ulps: u32,
    worst_share: f32,
    cases: usize,
    floors: usize,
    /// Of the game's bands' inputs, each the origin of a node: how many
    /// nodes were at rest and how many not, as the twin has it.
    still: usize,
    not_still: usize,
}

/// `morph_wgsl`'s `morph_factor` and `node_floor`, run on `device`, against
/// the CPU twin: at four eyes -- the down flight's at 12.33 s over the pit
/// floor (#460), the gate's ground eye's height, high over the ground, and
/// under the anchor's floor -- each at squash 1, the game's 2 and 3 with the
/// bands set so that the factor is the metric itself, and once with the
/// game's own bands; `node_floor` over lifted node origins (a node's floor
/// lowered by a lift under `MAX_LIFT`). A factor counts as the twin's within
/// [`ULPS`] of the metric spread over its band, and [`ULPS`] of itself; a
/// floor only exactly.
fn parity(device: &wgpu::Device, queue: &wgpu::Queue, morph_wgsl: &str) -> Parity {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("morph-parity"),
        source: wgpu::ShaderSource::Wgsl(format!("{morph_wgsl}\n{HARNESS_WGSL}").into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("morph-parity"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });

    let eyes = [
        [137.11, 191.78, 72.55],
        [8.0, 40.0, 8.0],
        [-300.5, 450.0, 220.25],
        [40.0, -96.5, -3000.0],
    ];
    let mut cases = Vec::new();
    for (k, &eye) in eyes.iter().enumerate() {
        for squash in [1, GAME_SQUASH, 3] {
            cases.push(Case::metric(
                eye,
                squash,
                0x5EED + k as u64 * 16 + squash as u64,
            ));
        }
        cases.push(Case::game(eye, 0xBA4D + k as u64));
        cases.push(Case::game_apart(eye, 0xA9A7 + k as u64));
    }
    let mut rng = Seeded(0xF1003);
    let lifted: Vec<f32> = (0..SAMPLES)
        .map(|_| {
            let floor = (rng.range(-4096.0, 4096.0) / 16.0).floor() * 16.0;
            floor - rng.range(0.0, cubara_render::MAX_LIFT)
        })
        .collect();

    let mut out = Parity {
        wrong: 0,
        shown: Vec::new(),
        total: 0,
        vertical: 0,
        worst_ulps: 0,
        worst_share: 0.0,
        cases: cases.len(),
        floors: lifted.len() * cases.len(),
        still: 0,
        not_still: 0,
    };
    for case in &cases {
        let (factors, floors, rests) = run(device, queue, &pipeline, case, &lifted);
        for (k, &gpu) in rests.iter().enumerate() {
            let (at, row, level) = case.inputs[k];
            let (eye, band) = (case.eyes[level as usize], case.bands[level as usize]);
            let origin = [at[0], cubara_render::node_floor(row), at[2]];
            let cpu = node_at_rest(origin, level, eye, case.squash, band);
            if case.name.starts_with("the game's") {
                *(if cpu {
                    &mut out.still
                } else {
                    &mut out.not_still
                }) += 1;
            }
            if (gpu == 1) == cpu {
                continue;
            }
            // Where the node's largest metric is the band's start to within
            // ULPS, either answer is the twin's.
            let size = 16.0 * (1u32 << level) as f32;
            let far = |lo: f32, e: f32| {
                if (lo + size - e).abs() > (lo - e).abs() {
                    lo + size
                } else {
                    lo
                }
            };
            let corner = [far(origin[0], eye[0]), origin[1], far(origin[2], eye[2])];
            let metric = morph_metric(corner, origin[1], level, eye, case.squash);
            if band.is_some_and(|b| ulps_apart(metric, b.start) <= ULPS) {
                continue;
            }
            out.wrong += 1;
            if out.shown.len() < 12 {
                out.shown.push(format!(
                    "{}: node_at_rest of a level-{level} node at {origin:?}: shader {}, twin {cpu} \
                     (its largest metric {metric}, band {band:?})",
                    case.name,
                    gpu == 1
                ));
            }
        }
        for (k, &gpu) in factors.iter().enumerate() {
            let (cpu, metric) = case.twin(k);
            let (at, row, level) = case.inputs[k];
            let eye = case.eyes[level as usize];
            out.total += 1;
            if metric > (at[0] - eye[0]).hypot(at[2] - eye[2]) {
                out.vertical += 1;
            }
            let width = case.bands[level as usize].map_or(1.0, |b| b.end - b.start);
            let tolerance = ULPS as f32 * f32::EPSILON * (metric.abs() / width + cpu.abs());
            let off = (gpu - cpu).abs();
            if off <= tolerance {
                if off > 0.0 {
                    out.worst_share = out.worst_share.max(off / tolerance);
                }
                out.worst_ulps = out.worst_ulps.max(ulps_apart(gpu, cpu));
                continue;
            }
            out.wrong += 1;
            if out.shown.len() < 12 {
                out.shown.push(format!(
                    "{}: level {level} at {at:?} row {row}: shader {gpu}, twin {cpu} ({} ulp; metric {metric})",
                    case.name,
                    ulps_apart(gpu, cpu)
                ));
            }
        }
        for (k, &gpu) in floors.iter().enumerate() {
            let cpu = cubara_render::node_floor(lifted[k]);
            if gpu.to_bits() != cpu.to_bits() {
                out.wrong += 1;
                if out.shown.len() < 12 {
                    out.shown.push(format!(
                        "node_floor({}): shader {gpu}, twin {cpu}",
                        lifted[k]
                    ));
                }
            }
        }
    }
    out
}

/// **The game's morph, as the GPU runs it, is its CPU twin's** (issue
/// #475): every output of [`parity`] over `morph.wgsl` as the game compiles
/// it. And the inputs reach the vertical part: in a third or more of them it
/// rules the metric, or #460's slab rule would hardly be tested; and with
/// the game's bands some of the nodes are at rest and some not, or
/// `node_at_rest` (#469) would hardly be.
///
/// Red, each by thousands of inputs, with the shader's slab rule put back to
/// the vertex's own height (#462's fix undone), with `16u << level` for the
/// slab, with `ceil` for its `floor`, with the squash, the band's pick or
/// each level's own eye dropped, and with `node_floor`'s `round` turned to
/// `floor` ([`parity`] takes the shader's text, so a throwaway test can run
/// such a mutant through the same harness). One edit no input can show:
/// dropping the slab gap's `max(.., 0.0)`. Without it the gap is negative
/// only with the eye inside the slab; then the squashed height is too (a
/// squash of at least 1, a shift of at least 0), and the metric is the
/// horizontal distance, as it is with the gap at 0. (The twin's `slab_gap`
/// is a distance, never negative, and its own unit test pins the 0.)
#[test]
fn the_shaders_morph_is_its_cpu_twin() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    let Some((device, queue)) = test_device() else {
        cubara_render::headless::skip_or_require_gpu("the_shaders_morph_is_its_cpu_twin");
        return;
    };
    let p = parity(&device, &queue, MORPH_WGSL);
    println!(
        "morph parity: {} factors in {} cases, the vertical part ruling {}; \
         worst {} ulp apart, {:.3} of the tolerance; {} node floors; \
         with the game's bands {} nodes at rest, {} not",
        p.total, p.cases, p.vertical, p.worst_ulps, p.worst_share, p.floors, p.still, p.not_still
    );
    assert!(
        p.wrong == 0,
        "morph.wgsl and its CPU twin differ at {} inputs:\n{}",
        p.wrong,
        p.shown.join("\n")
    );
    assert!(
        p.vertical * 3 >= p.total,
        "the inputs hardly reach the vertical part: {} of {}",
        p.vertical,
        p.total
    );
    assert!(
        p.still > 0 && p.not_still > 0,
        "nodes at rest {}, not {}: node_at_rest is hardly tested",
        p.still,
        p.not_still
    );
}
