// **Trees while a swap dissolves** (issue #492): appended to `trees.wgsl`,
// whose resting pipeline draws every frame in which nothing dissolves and is
// not changed by this. A tree is drawn at the pixels that pick its node, so
// it dissolves with the ground it stands on.

struct DissolveOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) light: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) layer: i32,
    @location(3) haze: vec3<f32>,
    @location(4) @interpolate(flat) cover: vec2<f32>,
};

@vertex
fn vs_dissolve(in: VsIn) -> DissolveOut {
    let s = stands(in);
    let c = facing(in, s);
    let v = placed(c, s.foot + vec3<f32>(0.0, s.lift, 0.0) + c.position);
    return DissolveOut(v.clip_pos, v.light, v.uv, v.layer, v.haze, node_covers[s.node_index]);
}

@fragment
fn fs_dissolve(in: DissolveOut) -> @location(0) vec4<f32> {
    // The colour first: its texture samples want uniform control flow.
    let color = tree_colour(VsOut(in.clip_pos, in.light, in.uv, in.layer, in.haze));
    if (!picks(in.cover, in.clip_pos.xy)) {
        discard;
    }
    return color;
}
