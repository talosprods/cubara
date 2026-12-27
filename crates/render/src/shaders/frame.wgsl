// The frame's uniform (`render.rs`'s `FrameUniform`), declared once and put in
// front of every scene shader (`haze.rs`): one camera, one sun, one haze, one
// hour. `set_camera` writes it whole every frame, so what the hour moves
// reaches every shader with no pipeline built. `mesh.wgsl` and `water.wgsl`
// read it in the vertex stage only.
struct Frame {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // Toward the sun, or the moon at night.
    sun_dir: vec4<f32>,
    // .rgb its colour, .w diffuse_weight.
    sun_color: vec4<f32>,
    // .xy the level direction toward the sun, x and z, for `shade`'s walls;
    // .z ao_floor; .w how much of the night it is, 0 by day (`light.wgsl`).
    ambient: vec4<f32>,
    // .rgb the haze's colour at the horizon, and the sky's; under water, the
    // water's. .w 1 while the sky has a gradient (`sky_colour.wgsl`).
    fog_color: vec4<f32>,
    // .x fog_start, .y fog_end; .w 1 while the edge fog moves.
    fog: vec4<f32>,
    haze: vec4<f32>,
    // The render anchor (issue #379): every position the shaders read, `eye`
    // included, is relative to it; only the height haze wants it back.
    anchor: vec4<f32>,
    // The distance morph (issue #380's study; CDLOD geomorphing,
    // `cubara_world::morph`): per level, the band of the morph metric over
    // which that level's vertices move to their parent's height -- (start,
    // end) of levels 0 and 1 in [0], of 2 and 3 in [1]; a level that does
    // not morph has a band no metric reaches -- and the eye each level's
    // metric is measured from (the camera's but in a measurement), relative
    // to the anchor. morph_eye[0].w is the metric's vertical squash, [1].w
    // its shift; [2].w and [3].w are where the daylight's own band starts and
    // ends (`light_turned`).
    morph_band: array<vec4<f32>, 2>,
    morph_eye: array<vec4<f32>, 4>,
    // Where the voxels' water turns opaque toward the far terrain: x, y the
    // distances from the eye, in blocks, between which it goes from
    // `water_alpha` to opaque -- half the far terrain's join distance, and
    // the join distance (issue #341, decision 4). y <= x: there is no join to
    // meet, and the water is `water_alpha` at any distance. .z the clock of
    // the water that runs, in seconds, 0 to 256 (`water.rs`'s
    // `frame_uniform`).
    water: vec4<f32>,
    // .rgb the light of the sky alone (`render.rs`'s `Shade`): on a face that
    // looks up, down, to the sun's side of the sky and to the other.
    shade: array<vec4<f32>, 4>,
    // .rgb the whole light on each of a block's six faces (`face.wgsl`'s
    // `block_light`), and then on each of water's (`water_light`).
    faces: array<vec4<f32>, 12>,
    // .rgb the sky straight up.
    zenith: vec4<f32>,
    // .xyz toward the sun, also while the moon lights the land; .w how strong
    // the glow round it is.
    sky_sun: vec4<f32>,
    // .rgb the glow's colour.
    glow: vec4<f32>,
    // .rgb the sky at the horizon and some way up (`air.rs`), each on the
    // sun's side in [0] and on the other in [1]. sky_low's two .w are the x and
    // the z of the way over the ground to the sun, one long.
    sky_low: array<vec4<f32>, 2>,
    sky_middle: array<vec4<f32>, 2>,
    // .rgb what is seen of a face that no daylight reaches (`light.wgsl`).
    dark: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
