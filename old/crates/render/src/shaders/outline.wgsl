// A thin wireframe box around one targeted voxel (issue #52), or around the
// torch in it. Local geometry is a static unit-cube edge list, uploaded once
// (see OUTLINE_CUBE_EDGES in render.rs); only the box's place and size change
// per frame, via a tiny uniform -- no per-block state on the mesh vertices, no second draw of
// the chunk (both would cost far more than this).

struct Camera {
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;

struct Outline {
    // .xyz is the box's min corner relative to the render anchor (issue #379),
    // like every position the GPU sees; .w is unused, padding for WGSL's
    // 16-byte uniform alignment on a vec3.
    origin: vec4<f32>,
    // .xyz is how large it is: 1 on every side for a whole voxel.
    size: vec4<f32>,
    // .rgb the line's colour (`sky.rs`'s `outline_colour`): black by day.
    color: vec4<f32>,
};

@group(1) @binding(0) var<uniform> outline: Outline;

@vertex
fn vs_main(@location(0) local_pos: vec3<f32>) -> @builtin(position) vec4<f32> {
    let world_pos = local_pos * outline.size.xyz + outline.origin.xyz;
    return camera.view_proj * vec4<f32>(world_pos, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(outline.color.rgb, 1.0);
}
