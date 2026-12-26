//! Confirms `SceneFrame::gpu_timestamps` produces a real GPU-side reading
//! through the actual single render path (`SceneRenderer::encode_scene`,
//! `ARCHITECTURE.md` Rule 5) -- not a hand-rolled render pass, which
//! `scripts/check-single-render-path.sh` would (rightly) refuse anyway.
//!
//! This exists because the encoder-level write this used at first
//! (`CommandEncoder::write_timestamp` outside the pass) passed every test
//! and every CI job while being silently wrong on Metal: both its begin and
//! end timestamps sample the same "stage boundary" there and come back
//! identical, so `GPU/frame` read a permanent, plausible-looking 0ms. Only
//! running it on real hardware (the M3, in the cross-session review this is
//! part of) caught it. The fix -- writing via the pass's own
//! `timestamp_writes` -- needs pinning against a real device precisely
//! because it's the kind of thing that looks fine everywhere except the one
//! backend that renders it differently.

/// Serialises instance/device creation and teardown across this binary's
/// test threads (issues #265 and #412; see the module's own doc comment).
#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;

use cubara_render::{
    gpu_driven_features, ChunkArena, Encoded, GpuTimestamps, Lighting, SceneFrame, SceneRenderer,
    Sky, TimestampRing, WaterArena, WaterFrame, WaterView,
};

/// Why [`test_device`] couldn't produce a device -- kept distinct from a
/// plain `None` (audit #5, PR #376): "no adapter at all" and "adapter
/// present but missing `TIMESTAMP_QUERY`" take different skip paths under
/// `CUBARA_REQUIRE_GPU` (see `cubara_render::headless::skip_or_require_gpu`
/// vs `skip_missing_feature`'s doc comments). Collapsing both to `None` is
/// exactly what made `CUBARA_REQUIRE_GPU=1` panic on the macOS runner, which
/// has a Metal adapter without `TIMESTAMP_QUERY`.
enum TestDevice {
    Device(wgpu::Device, wgpu::Queue),
    NoAdapter,
    MissingFeature(&'static str),
}

/// A device with the timestamp-query features this test needs, or the
/// reason it couldn't be made -- see [`TestDevice`]. The same skip-loudly
/// convention `mesh_arena_integration.rs`'s `test_device()` uses, split by
/// reason.
fn test_device() -> TestDevice {
    let instance = cubara_render::new_instance();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    })) else {
        return TestDevice::NoAdapter;
    };
    let (features, _) = gpu_driven_features(&adapter);
    if !features.contains(wgpu::Features::TIMESTAMP_QUERY) {
        return TestDevice::MissingFeature("TIMESTAMP_QUERY");
    }
    match pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("cubara-test-gpu-timestamps-device"),
        required_features: features,
        required_limits: wgpu::Limits::default(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    })) {
        Ok((device, queue)) => TestDevice::Device(device, queue),
        Err(_) => TestDevice::NoAdapter,
    }
}

/// What the card measured of a frame, in its own ticks, and what was in it.
struct Timed {
    encoded: Encoded,
    begin: u64,
    end: u64,
}

impl Timed {
    fn took(&self) -> u64 {
        self.end.saturating_sub(self.begin)
    }
}

/// Frames in a row of a scene with nothing in it, each under its light and seen
/// by an eye that is in water or not. `None`, and said out loud, without a card
/// that can time them. The caller holds `gpu_lifecycle::lock`.
///
/// Each has its own two queries, and nothing waits for one before the last is
/// handed in: a card that waits goes to sleep, and an Apple chip then takes
/// 0.4 ms over a frame with nothing in it.
fn timed_frames(test_name: &str, frames: &[(Lighting, bool)]) -> Option<Vec<Timed>> {
    let (device, queue) = match test_device() {
        TestDevice::Device(device, queue) => (device, queue),
        TestDevice::NoAdapter => {
            cubara_render::headless::skip_or_require_gpu(test_name);
            return None;
        }
        TestDevice::MissingFeature(feature) => {
            cubara_render::headless::skip_missing_feature(test_name, feature);
            return None;
        }
    };

    let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
        label: Some("test-query-set"),
        ty: wgpu::QueryType::Timestamp,
        count: 2 * frames.len() as u32,
    });
    let size = 16 * frames.len() as u64;
    let resolve_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test-resolve"),
        size,
        usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test-read"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    // An arena with nothing in it: this test is about whether the query
    // mechanism itself works, not about scene content -- that's the golden
    // tests' job. `load_mesh_assets` is still needed for a valid texture
    // array to bind (`materials::bind_group_layout` expects `D2Array`, which
    // a plain render-target texture isn't) -- the same real
    // `assets/`-backed array every other entry point binds.
    let anchor = cubara_render::anchor::ORIGIN;
    let arena = ChunkArena::new(&device, false, anchor, cubara_render::ArenaCapacity::FLOOR);
    let water = WaterArena::with_capacity(&device, anchor, 4, [6, 0]);
    let (mesh_assets, tex_view, tex_sampler) = cubara_render::load_mesh_assets(&device, &queue);
    let tree_models = cubara_render::load_tree_models(&device, &queue, &mesh_assets);
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test-color"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
    let mut scene = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        4,
        4,
        &tex_view,
        &tex_sampler,
        tree_models,
        mesh_assets.water_paint(cubara_voxel::WaterLook::GAME),
    );
    let mut frame = |k: u32, lighting: Lighting, under_water: bool| {
        scene.set_camera(
            &device,
            &queue,
            glam::Mat4::IDENTITY,
            glam::Vec3::ZERO,
            anchor,
            lighting,
            None,
        );
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("test-encoder"),
        });
        let encoded = scene.encode_scene(
            &device,
            &queue,
            &mut encoder,
            &color_view,
            SceneFrame {
                arena: &arena,
                draw_count: 0,
                anchor,
                selected_block: None,
                cracking: None,
                players: &[],
                far: None,
                far_trees: None,
                trees: None,
                overlay: None,
                hotbar: None,
                panel: None,
                health: None,
                breath: None,
                water: Some(WaterFrame {
                    arena: &water,
                    view: WaterView {
                        under_water,
                        ..WaterView::default()
                    },
                }),
                crosshair: false,
                gpu_timestamps: Some(GpuTimestamps {
                    query_set: &query_set,
                    begin: 2 * k,
                    end: 2 * k + 1,
                }),
            },
        );
        queue.submit(std::iter::once(encoder.finish()));
        encoded
    };
    let encoded: Vec<_> = (0..)
        .zip(frames)
        .map(|(k, &(light, wet))| frame(k, light, wet))
        .collect();

    // Metal does not wait for the passes before it resolves what they write: in
    // a frame's own encoder it read the frame before, or nothing.
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the frames are drawn");
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("test-resolve-encoder"),
    });
    encoder.resolve_query_set(&query_set, 0..2 * frames.len() as u32, &resolve_buffer, 0);
    encoder.copy_buffer_to_buffer(&resolve_buffer, 0, &read_buffer, 0, size);
    queue.submit(std::iter::once(encoder.finish()));

    // One write, one read: `TimestampRing`'s own unit tests (`gpu_timer.rs`)
    // already pin the multi-slot bookkeeping; this drives its single-slot
    // can_write/begin_mapping/mark_ready/take_ready protocol against a real
    // `map_async` this time, via a flag the callback sets (the same shape
    // `bench.rs`'s `GpuTimer::begin_read` uses with `Arc<Mutex<TimestampRing>>`,
    // simplified to one slot here since this test is about the timestamps,
    // not the ring).
    let mut ring = TimestampRing::new(1);
    ring.begin_mapping(0);
    let mapped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mapped_writer = std::sync::Arc::clone(&mapped);
    read_buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |r| {
            r.expect("map readback");
            mapped_writer.store(true, std::sync::atomic::Ordering::Release);
        });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !mapped.load(std::sync::atomic::Ordering::Acquire) {
        assert!(
            std::time::Instant::now() < deadline,
            "GPU map did not complete within 10s -- likely hung"
        );
        let _ = device.poll(wgpu::PollType::Poll);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    ring.mark_ready(0);
    assert!(ring.take_ready(0));

    let data = read_buffer
        .slice(..)
        .get_mapped_range()
        .expect("read back mapped range");
    let times: &[[u64; 2]] = bytemuck::cast_slice(&data);
    let timed = encoded.into_iter().zip(times);
    Some(
        timed
            .map(|(encoded, &[begin, end])| Timed {
                encoded,
                begin,
                end,
            })
            .collect(),
    )
}

#[test]
fn gpu_timestamps_through_encode_scene_produce_a_real_reading() {
    // First, so it drops last -- after the device and queue it protects.
    let _gpu = gpu_lifecycle::lock();
    const TEST_NAME: &str = "gpu_timestamps_through_encode_scene_produce_a_real_reading";
    let Some(frames) = timed_frames(TEST_NAME, &[(Lighting::default(), false)]) else {
        return;
    };
    let Timed { begin, end, .. } = frames[0];
    // On Metal, the bug this test exists to catch made `end == begin`
    // always -- a silent, permanent 0ms. `end > begin` here means the
    // pass-scoped write actually measured something, on whatever backend
    // this ran on.
    assert!(
        end > begin,
        "pass-scoped GPU timestamps did not advance (begin={begin}, end={end}) -- \
         this is exactly the bug that made GPU/frame silently read 0ms on Metal"
    );
}

/// **A frame's time has what is drawn of the sky's maps in it** (`LIGHT.md`
/// §7.4): both are drawn before the main pass, and a time that began there would
/// say that they cost nothing. A frame that draws some of either is held against
/// those that draw none, which is the same main pass.
#[test]
fn a_frames_time_has_the_skys_own_passes_in_it() {
    let _gpu = gpu_lifecycle::lock();
    // A clear sky under a clock that stands still, and jumps by an hour now and
    // then: the first frame of each hour draws the finished sky, the next one
    // nothing. Many of them, for a graphics chip that draws for another program
    // too stretches some.
    let hour = |hour: u8| Sky::at(f32::from(hour) / 24.0);
    let mut frames: Vec<_> = [10, 10, 11, 11, 12, 12, 13, 13]
        .repeat(5)
        .into_iter()
        .map(|h| (hour(h), false))
        .collect();
    // Then clouds, to an eye in water, which sees no sky: their noise for 24
    // frames, and tiles of their first map. In those the water has the last pass,
    // so the main one has neither end of the time.
    let clouds = hour(13).with_clouds(Some(cubara_render::Clouds { seed: 7, days: 0.5 }));
    frames.extend([(clouds, true); 24 + 4]);
    let Some(frames) = timed_frames("a_frames_time_has_the_skys_own_passes_in_it", &frames) else {
        return;
    };
    // Not of the first two: what a driver has to make ready is in their time.
    let least = |drawn: fn(&Encoded) -> bool| -> u64 {
        let such = frames[2..].iter().filter(|f| drawn(&f.encoded));
        such.map(Timed::took).min().expect("such a frame")
    };
    let nothing = least(|e| (e.cloud_tiles, e.sky_strips, e.tint) == (0, 0, false));
    let strips = least(|e| e.sky_strips > 0);
    let tiles = least(|e| e.cloud_tiles > 0);
    eprintln!("{nothing} ticks without, {strips} with the finished sky, {tiles} with tiles");
    assert!(strips > 4 * nothing, "{strips} against {nothing}");
    assert!(tiles > 4 * nothing, "{tiles} against {nothing}");
}
