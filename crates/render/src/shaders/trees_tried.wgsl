// The trees with their haze worked out at every pixel in place of every corner
// (#365): appended to `trees.wgsl` for `--bench gate`, which holds the two
// beside each other (`trees.rs`'s `TreesDrawn`). The game never draws it.

struct PixelOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) @interpolate(flat) light: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) layer: i32,
    @location(3) @interpolate(flat) color: vec3<f32>,
    @location(4) world_pos: vec3<f32>,
    // The corner's share of the light its AO leaves.
    @location(5) shade: f32,
};

@vertex
fn vs_pixel(in: VsIn) -> PixelOut {
    let s = stands(in);
    let c = facing(in, s);
    let world_pos = s.foot + vec3<f32>(0.0, s.lift, 0.0) + c.position;
    return PixelOut(
        frame.view_proj * vec4<f32>(world_pos, 1.0),
        face_light(c.normal),
        c.uv,
        i32(c.layer),
        c.color,
        world_pos,
        mix(frame.ambient.z, 1.0, c.open),
    );
}

@fragment
fn fs_pixel(in: PixelOut) -> @location(0) vec4<f32> {
    let safe_layer = u32(max(in.layer, 0));
    let sampled = textureSample(tree_textures, tree_sampler, in.uv, safe_layer).rgb;
    let base = select(in.color, sampled * in.color.y, in.layer >= 0);
    let lit = base * in.light * in.shade;
    let color = mix(lit, haze_colour(frame.eye.xyz, in.world_pos), hidden_at(in.world_pos));
    return vec4<f32>(color, 1.0);
}
