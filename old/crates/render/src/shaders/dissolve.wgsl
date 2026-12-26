
// A detail swap dissolves (issue #492; `crates/render/src/dissolve.rs`, whose
// twin this is). Appended to `mesh.wgsl` with its two entry points made
// plain functions (`mesh_vertex`, `mesh_colour`) and `cover` added to
// `VsOut` (`haze.rs`'s `dissolve_wgsl`): the nodes of a swap are drawn by
// this pipeline for the fade and by `mesh.wgsl`'s own before and after, so a
// frame in which nothing dissolves runs none of this.

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out = mesh_vertex(in);
    out.cover = node_covers[in.packed2 & 0xFFFFu];
    return out;
}

// The node's own colour, at its own depth, where the pixel's threshold
// picks this node, and nothing where it does not: there the other side of
// the swap is picked, which covers the same ground.
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // The colour first: its texture samples want uniform control flow.
    let color = mesh_colour(in);
    if (!picks(in.cover, in.clip_pos.xy)) {
        discard;
    }
    return color;
}
