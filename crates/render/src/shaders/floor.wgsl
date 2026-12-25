// What lies on the floor (`floor.rs`): small cubes, flat pictures and torches,
// one instance per copy, turned and sized as its instance says and placed
// relative to the render anchor. And the torches that stand in the land and the
// one in the hand, which are the same model (`torch.rs`). Fogged and hazed as a
// player's figure is (`figure.wgsl`), and in the light of the block it is in,
// the day's (`light.wgsl`, `docs/LIGHT.md` §9.5) and the lamps' (`lamp.wgsl`),
// so a thing on the floor is as dim as the ground under it, in a cave too.

@group(1) @binding(0) var tiles: texture_2d_array<f32>;
@group(1) @binding(1) var tile_sampler: sampler;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) normal: vec3<f32>,
    // Which of the six layers; and `SHINES`.
    @location(3) face: u32,
    // Per instance: where and how large, how turned (a quaternion), and the six
    // faces' layers, two to a word.
    @location(4) at: vec4<f32>,
    @location(5) turn: vec4<f32>,
    @location(6) layers: vec3<u32>,
    // The light where it is: the day's in the low four bits, the lamps' where a
    // block's vertex has it.
    @location(7) light: u32,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
    @location(2) world_pos: vec3<f32>,
    // The light on this face, the same all over it.
    @location(3) @interpolate(flat) light: vec3<f32>,
    // How much of the daylight reaches it (`sky_curve`): 1 under the open sky.
    @location(4) @interpolate(flat) sky: f32,
};

// Set on what gives light itself, a torch's flame; and a lamp's light at its
// source, as `lamp_light` reads it from a vertex: all of level 15, and glowing.
const SHINES: u32 = 8u;
const ITS_OWN_LIGHT: u32 = (15u << 18u) | (1u << 22u);

fn turn(v: vec3<f32>, by: vec4<f32>) -> vec3<f32> {
    return v + 2.0 * cross(by.xyz, cross(by.xyz, v) + by.w * v);
}

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    // What stands in the land fades out with the light it gives, over level 0's
    // band (`docs/LIGHT.md` §9.4): the level beyond draws no torch. It gets
    // smaller, since nothing here is drawn half through. All else is far nearer
    // than that.
    let turned = light_turned(morph_metric(in.at.xyz, in.at.y, 0u));
    let world = in.at.xyz + turn(in.pos, in.turn) * in.at.w * (1.0 - turned);
    out.clip_pos = frame.view_proj * vec4<f32>(world, 1.0);
    out.uv = in.uv;
    let face = in.face & 7u;
    out.layer = (in.layers[face / 2u] >> (16u * (face % 2u))) & 0xffffu;
    out.world_pos = world;
    out.sky = sky_curve(f32(in.light & 0xFu));
    // As a block's face in that light is (`mesh.wgsl`): never less than the
    // dark, and under the open sky the hour's light and nothing else.
    let hour = face_light(turn(in.normal, in.turn));
    let lamp = select(in.light, ITS_OWN_LIGHT, (in.face & SHINES) != 0u);
    out.light = seen_light(out.sky, hour)
        + LAMP_COLOUR * lamp_light(lamp, hour, out.sky, 1.0, turned);
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let lit = textureSample(tiles, tile_sampler, in.uv, in.layer).rgb * in.light;
    let dist = distance(in.world_pos, frame.eye.xyz);
    let edge = select(0.0, smoothstep(frame.fog.x, frame.fog.y, dist), frame.fog.y > frame.fog.x);
    // The haze is daylight scattered on the way to the eye: none in the dark.
    let haze = haze_amount(frame.eye.xyz, in.world_pos, frame.haze, frame.anchor.y) * in.sky;
    let fog_amount = max(edge, haze);
    let color = mix(lit, haze_colour(frame.eye.xyz, in.world_pos), fog_amount);
    return vec4<f32>(color, 1.0);
}
