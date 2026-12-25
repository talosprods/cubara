// **Trees while a swap dissolves** (issue #492): appended to `trees.wgsl`,
// whose resting pipeline draws every frame in which nothing dissolves and is
// not changed by this. A tree is drawn at the pixels that pick its node, so
// it dissolves with the ground it stands on.

struct DissolveOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) @interpolate(flat) light: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) layer: i32,
    @location(3) @interpolate(flat) color: vec3<f32>,
    @location(4) world_pos: vec3<f32>,
    @location(5) shade: f32,
    @location(6) @interpolate(flat) cover: vec2<f32>,
};

@vertex
fn vs_dissolve(vertex: VsIn) -> DissolveOut {
    let in = as_it_looks(vertex);
    let s = stands(in);
    let v = placed(in, s.foot + vec3<f32>(0.0, s.lift, 0.0) + in.position);
    return DissolveOut(v.clip_pos, v.light, v.uv, v.layer, v.color, v.world_pos, v.shade, node_covers[s.node_index]);
}

@fragment
fn fs_dissolve(in: DissolveOut) -> @location(0) vec4<f32> {
    // The colour first: its texture samples want uniform control flow.
    let color = tree_colour(VsOut(in.clip_pos, in.light, in.uv, in.layer, in.color, in.world_pos, in.shade));
    if (!picks(in.cover, in.clip_pos.xy)) {
        discard;
    }
    return color;
}
