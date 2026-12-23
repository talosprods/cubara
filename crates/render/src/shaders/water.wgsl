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

// `mesh.wgsl`'s fog and viewport constants, by the same names and from the
// same list (`render.rs`'s `mesh_pipeline_constants`), less the one water has
// no use for: it has no ambient occlusion, so no `ao_floor`.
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
    // The face's light and the haze's colour, six half floats, as
    // `mesh.wgsl` packs them.
    @location(0) @interpolate(flat) light_haze: vec3<u32>,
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
    let light = face_light(FACE_NORMALS[face]);
    let hz = frame.fog_color.rgb;
    out.light_haze = vec3<u32>(
        pack2x16float(light.rg),
        pack2x16float(vec2<f32>(light.b, hz.r)),
        pack2x16float(hz.gb),
    );
    let haze_or_depth = select(max(haze, moving_fog), uw_depth_amount(frame.haze.z), uw_haze > 0.0);
    out.haze_alpha = vec2<f32>(haze_or_depth, mix(water_alpha, 1.0, toward_join));
    out.uv = vertex_tile(in);
    return out;
}

@fragment
fn fs_main(in: WaterOut) -> @location(0) vec4<f32> {
    // Lit as a block's face is (`face.wgsl`), in `vs_main`.
    let light_rg = unpack2x16float(in.light_haze.x);
    let light_b_hz_r = unpack2x16float(in.light_haze.y);
    let hz_gb = unpack2x16float(in.light_haze.z);
    let tex = textureSample(block_textures, block_sampler, in.uv, water_layer);
    let lit = tex.rgb * vec3<f32>(light_rg, light_b_hz_r.x);

    // The radial edge fog, as `mesh.wgsl` works it out (the derivation is
    // there): from the depth and the pixel, never `clip_pos.w`.
    let view_depth = depth_a / (in.clip_pos.z + depth_b);
    let ndc_x = (in.clip_pos.x / viewport_width) * 2.0 - 1.0;
    let ndc_y = 1.0 - (in.clip_pos.y / viewport_height) * 2.0;
    let off_axis_x = ndc_x * TAN_HALF_FOV * aspect;
    let off_axis_y = ndc_y * TAN_HALF_FOV;
    let radial = view_depth * sqrt(1.0 + off_axis_x * off_axis_x + off_axis_y * off_axis_y);
    let edge = select(0.0, smoothstep(fog_start, fog_end, radial), fog_end > fog_start);
    let uw = 1.0 - exp(-uw_haze * radial);
    let fog_amount = select(max(edge, in.haze_alpha.x), max(edge, uw), uw_haze > 0.0);
    let haze_color = vec3<f32>(light_b_hz_r.y, hz_gb);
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
