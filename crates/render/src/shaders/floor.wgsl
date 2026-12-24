// What lies on the floor (`floor.rs`): small cubes and flat pictures, one
// instance per copy, turned about its own upright axis and placed relative to
// the render anchor. Lit, fogged and hazed as a player's figure is
// (`figure.wgsl`), and in the daylight of the block it lies in (`light.wgsl`,
// `docs/LIGHT.md` §9.5), so a thing on the floor is as dim as the ground
// under it, in a cave too.

@group(1) @binding(0) var tiles: texture_2d_array<f32>;
@group(1) @binding(1) var tile_sampler: sampler;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) face: u32,
    // Per instance: where, how far turned, and the six faces' layers, two
    // to a word.
    @location(4) at: vec3<f32>,
    @location(5) angle: f32,
    @location(6) layers: vec3<u32>,
    // The daylight where it lies, 0 to 15.
    @location(7) sky: u32,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) normal: vec3<f32>,
    @location(2) @interpolate(flat) layer: u32,
    @location(3) world_pos: vec3<f32>,
    // How much of the daylight reaches it (`sky_curve`): 1 under the open sky.
    @location(4) @interpolate(flat) sky: f32,
};

fn turn(v: vec3<f32>, angle: f32) -> vec3<f32> {
    let s = sin(angle);
    let c = cos(angle);
    return vec3<f32>(v.x * c - v.z * s, v.y, v.x * s + v.z * c);
}

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    let world = in.at + turn(in.pos, in.angle);
    out.clip_pos = frame.view_proj * vec4<f32>(world, 1.0);
    out.uv = in.uv;
    out.normal = turn(in.normal, in.angle);
    out.layer = (in.layers[in.face / 2u] >> (16u * (in.face % 2u))) & 0xffffu;
    out.world_pos = world;
    out.sky = sky_curve(f32(in.sky));
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let tex = textureSample(tiles, tile_sampler, in.uv, in.layer);
    // As a block's face in that light is (`mesh.wgsl`): never under the
    // cave's floor, and exactly as before under the open sky, where both
    // factors are 1.
    let light = face_light(in.normal);
    let lit = tex.rgb * light * seen_light(in.sky, light);
    let dist = distance(in.world_pos, frame.eye.xyz);
    let edge = select(0.0, smoothstep(frame.fog.x, frame.fog.y, dist), frame.fog.y > frame.fog.x);
    // The haze is daylight scattered on the way to the eye: none in the dark.
    let haze = haze_amount(frame.eye.xyz, in.world_pos, frame.haze, frame.anchor.y) * in.sky;
    let fog_amount = max(edge, haze);
    let color = mix(lit, haze_colour(frame.eye.xyz, in.world_pos), fog_amount);
    return vec4<f32>(color, 1.0);
}
