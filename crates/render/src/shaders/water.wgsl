// The voxel water (issue #341): every node's water faces, in one translucent
// draw after everything opaque. The packed vertex is the opaque mesh's
// (`vertex_decode.wgsl`, prepended with `haze.wgsl` and `face.wgsl` by
// `haze.rs`), so is the light of a face and the haze over it; what differs is
// what a water vertex carries in word 2 -- its drop -- and what leaves the
// fragment stage: a colour with an alpha.
//
// The fragment stage reads no uniform, as `mesh.wgsl`'s does not (the
// occupancy cliff on Apple's tile-based GPU, BENCHMARKS.md's package-4
// footnote): the lighting is the same `override` constants, and what changes
// every frame -- the haze, the edge fog while it moves, how far the far
// terrain's join is -- is read in the vertex stage and handed on.

// `FrameUniform`, whole: the vertex stage reads `eye`, `haze`, `fog`,
// `anchor` as `mesh.wgsl`'s does, and `water`, which only this shader reads.
struct Frame {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient: vec4<f32>,
    fog_color: vec4<f32>,
    fog: vec4<f32>,
    haze: vec4<f32>,
    anchor: vec4<f32>,
    morph_band: array<vec4<f32>, 2>,
    morph_eye: array<vec4<f32>, 4>,
    // x, y: the distances from the eye, in blocks, between which the water
    // goes from `water_alpha` to opaque -- half the far terrain's join
    // distance, and the join distance (decision 4). y <= x: there is no join
    // to meet, and the water is `water_alpha` at any distance.
    water: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;

// `mesh.wgsl`'s lighting, fog and viewport constants, by the same names and
// from the same list (`render.rs`'s `mesh_pipeline_constants`), less the one
// water has no use for: it has no ambient occlusion, so no `ao_floor`.
override ambient_low: f32 = 0.28;
override ambient_high: f32 = 0.42;
override diffuse_weight: f32 = 0.75;
override sun_dir_x: f32 = 0.37115407;
override sun_dir_y: f32 = 0.92788516;
override sun_dir_z: f32 = 0.27836555;
override sun_color_r: f32 = 1.0;
override sun_color_g: f32 = 1.0;
override sun_color_b: f32 = 1.0;
override fog_color_r: f32 = 0.45;
override fog_color_g: f32 = 0.62;
override fog_color_b: f32 = 0.80;
override fog_start: f32 = 0.0;
override fog_end: f32 = 0.0;
override depth_a: f32 = 0.1000050002500125;
override depth_b: f32 = 5.000250012500625e-05;
override viewport_width: f32 = 1920.0;
override viewport_height: f32 = 1080.0;
override aspect: f32 = 1.7777777777777777;
// The water block's layer of the block texture array. A constant of the
// pipeline, not a field of the vertex: a water vertex's own layer field is
// left for the ice of #371 (`docs/PHASE3_ARCHITECTURE.md` §5).
override water_layer: u32 = 0u;
// How much of what is behind it near water hides (`water.rs`'s
// `WATER_ALPHA`).
override water_alpha: f32 = 0.65;
// How far the view runs through water before it is whole (`water.rs`'s
// `UNDER_WATER_SIGHT`, `path_alpha`).
override water_sight: f32 = 48.0;
// The haze of the eye in water per fragment, as `mesh.wgsl`'s.
override uw_haze: f32 = 0.0;
// tan(30 deg), as in `mesh.wgsl`: half the fixed 60 deg vertical field of view.
const TAN_HALF_FOV: f32 = 0.5773502691896257;

// The water arena's own origins (`water.rs`): a node's water is placed by
// the node's corner, like its blocks, but through this arena's slots -- a
// node of nothing but water has no slot in the other, and a node sliding
// into place (issue #380) lowers its blocks, not the sea.
@group(1) @binding(0) var<storage, read> node_origins: array<vec4<f32>>;

@group(2) @binding(0) var block_textures: texture_2d_array<f32>;
@group(2) @binding(1) var block_sampler: sampler;

// The scene's depth, as the opaque pass left it: the water pass attaches it
// read-only, so it can be bound here too. What is behind a water fragment is
// what the way through the water is measured to (`water.rs`'s `view_path`).
@group(3) @binding(0) var scene_depth: texture_depth_2d;

struct WaterOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) @interpolate(flat) normal: vec3<f32>,
    // x: the haze over this vertex (0..1), y: its alpha.
    @location(1) haze_alpha: vec2<f32>,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_main(in: VsIn) -> WaterOut {
    let face = vertex_face(in);
    let origin = node_origins[vertex_node_index(in)];
    // word 2, bits 20-23: how far below its lattice point this vertex is
    // drawn, in sixteenths of a block (`Vertex::with_drop`) -- the surface
    // sits under the top of its cell, and so does the upper edge of the
    // sides below it. In blocks whatever the node's cell is: a coarse node's
    // sea is where the fine one's is.
    let drop = f32((in.packed2 >> 20u) & 0xFu) / 16.0;
    let on_lattice = origin.xyz + vertex_local_pos(in) * origin.w;
    // No crack seal (`face.wgsl`'s `CRACK_SEAL`): a sealed quad overlaps the
    // ones beside it, and where two translucent quads overlap the water is
    // drawn twice -- a darker line along every seam. A pixel a T-junction
    // loses here shows the bed through one pixel of clear water, not the sky.
    let world_pos = on_lattice - vec3<f32>(0.0, drop, 0.0);

    let d = distance(world_pos, frame.eye.xyz);
    // The edge fog while it moves and the haze, per vertex, as `mesh.wgsl`
    // carries them (issue #491).
    let moving_fog = select(
        0.0,
        smoothstep(frame.fog.x, frame.fog.y, d),
        frame.fog.w > 0.5 && frame.fog.y > frame.fog.x,
    );
    let haze = haze_amount(frame.eye.xyz, world_pos, frame.haze, frame.anchor.y);
    // Opaque by the join: the far terrain's water beyond it is (#342), and
    // the two then meet in one colour.
    let toward_join = select(
        0.0,
        clamp((d - frame.water.x) / (frame.water.y - frame.water.x), 0.0, 1.0),
        frame.water.y > frame.water.x,
    );

    var out: WaterOut;
    out.clip_pos = frame.view_proj * vec4<f32>(world_pos, 1.0);
    out.normal = FACE_NORMALS[face];
    let haze_or_depth = select(max(haze, moving_fog), uw_depth_amount(frame.haze.z), uw_haze > 0.0);
    out.haze_alpha = vec2<f32>(haze_or_depth, mix(water_alpha, 1.0, toward_join));
    out.uv = vertex_tile(in);
    return out;
}

@fragment
fn fs_main(in: WaterOut) -> @location(0) vec4<f32> {
    // Lit as a block's face is (`face.wgsl`), by the same constants.
    let sun_dir = vec3<f32>(sun_dir_x, sun_dir_y, sun_dir_z);
    let brightness = face_brightness(in.normal, sun_dir, ambient_low, ambient_high, diffuse_weight);
    let tex = textureSample(block_textures, block_sampler, in.uv, water_layer);
    let sun_color = vec3<f32>(sun_color_r, sun_color_g, sun_color_b);
    let lit = tex.rgb * sun_color * brightness;

    // The radial edge fog, as `mesh.wgsl` works it out (the derivation is
    // there): from the depth and the pixel, never `clip_pos.w`.
    let view_depth = depth_a / (in.clip_pos.z + depth_b);
    let ndc_x = (in.clip_pos.x / viewport_width) * 2.0 - 1.0;
    let ndc_y = 1.0 - (in.clip_pos.y / viewport_height) * 2.0;
    let off_axis_x = ndc_x * TAN_HALF_FOV * aspect;
    let off_axis_y = ndc_y * TAN_HALF_FOV;
    let radial = view_depth * sqrt(1.0 + off_axis_x * off_axis_x + off_axis_y * off_axis_y);
    let edge = select(0.0, smoothstep(fog_start, fog_end, radial), fog_end > fog_start);
    let fog_color = vec3<f32>(fog_color_r, fog_color_g, fog_color_b);
    let uw = 1.0 - exp(-uw_haze * radial);
    let fog_amount = select(max(edge, in.haze_alpha.x), max(edge, uw), uw_haze > 0.0);
    let haze_color = select(fog_color, mix(UW_SURFACE_COLOUR, UW_DEEP_COLOUR, in.haze_alpha.x), uw_haze > 0.0);
    let color = mix(lit, haze_color, fog_amount);

    // The way the view runs through the water: from this fragment to what
    // the scene's depth holds behind it, along the ray. Nothing behind (the
    // sky, depth 0) is the far plane and so a whole way. Seen from under
    // water what is behind the surface is air and says nothing: the vertex's
    // alpha stays (`water.rs`'s `alpha_through`).
    let behind = textureLoad(scene_depth, vec2<i32>(in.clip_pos.xy), 0);
    let behind_depth = depth_a / (behind + depth_b);
    let ray_scale = sqrt(1.0 + off_axis_x * off_axis_x + off_axis_y * off_axis_y);
    let path = max(behind_depth - view_depth, 0.0) * ray_scale;
    let deep = mix(water_alpha, 1.0, clamp(path / water_sight, 0.0, 1.0));
    let alpha = select(max(in.haze_alpha.y, deep), in.haze_alpha.y, uw_haze > 0.0);
    return vec4<f32>(color, alpha);
}
