// Other players, as blocky figures (block 2.12b's goal: see the person on the
// other laptop).
//
// The vertices arrive already placed (relative to the render anchor, issue
// #379, like everything the GPU sees) and already coloured -- a figure is six
// boxes and there are a handful of players, so building the triangles on the
// CPU costs nothing and buys a pure function that can be tested with no GPU
// (see `figure.rs`). That is why there is no model uniform here: nothing to
// bind, nothing to keep in step with the vertex buffer.
//
// A figure is lit as a block's face is (`face.wgsl`'s `face_light`): the same
// sun and the same ambient, so a player at dusk or at night is as dim as the
// ground under them. It has no neighbours to be occluded by, so no ambient
// occlusion.

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) world_pos: vec3<f32>,
};

@vertex
fn vs_main(
    @location(0) world_pos: vec3<f32>,
    @location(1) color: vec3<f32>,
) -> VertexOut {
    var out: VertexOut;
    out.clip_pos = frame.view_proj * vec4<f32>(world_pos, 1.0);
    out.color = color;
    out.world_pos = world_pos;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    // A face normal from screen-space derivatives, so the shading needs no
    // per-vertex normal and cannot disagree with the geometry it is shading.
    let cross_ = cross(dpdx(in.world_pos), dpdy(in.world_pos));
    // Turned toward the eye: which way the derivatives' cross points is the
    // screen's convention, and only a face that looks at the eye is drawn.
    let toward = select(-1.0, 1.0, dot(cross_, frame.eye.xyz - in.world_pos) >= 0.0);
    let normal = normalize(cross_) * toward;
    let lit = in.color * face_light(normal);

    // Same fog as the terrain (`mesh.wgsl`): a player at the render-distance
    // ring fades the way the ground under them does, rather than staying a
    // crisp silhouette against faded terrain.
    let dist = distance(in.world_pos, frame.eye.xyz);
    let edge = select(0.0, smoothstep(frame.fog.x, frame.fog.y, dist), frame.fog.y > frame.fog.x);
    let fog_amount = max(edge, haze_amount(frame.eye.xyz, in.world_pos, frame.haze, frame.anchor.y));
    let color = mix(lit, haze_colour(frame.eye.xyz, in.world_pos), fog_amount);
    return vec4<f32>(color, 1.0);
}
