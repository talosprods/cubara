
// A detail swap dissolves (issue #492; `crates/render/src/dissolve.rs`, whose
// twin this is). Appended to `mesh.wgsl` with its two entry points made
// plain functions (`mesh_vertex`, `mesh_colour`) and `cover` added to
// `VsOut` (`haze.rs`'s `dissolve_wgsl`): the nodes of a swap are drawn by
// this pipeline for the fade -- and behind it by the backstop -- and by
// `mesh.wgsl`'s own before and after, so a frame in which nothing dissolves
// runs none of this.

// Per node, by the slot `node_origins` is read by: x how far it is in (0 to
// 1), y how far it is out (0 to 1). (1, 0) is a node drawn everywhere.
@group(3) @binding(0) var<storage, read> node_covers: array<vec2<f32>>;

// The 8 x 8 Bayer matrix: `dissolve::bayer`.
fn bayer(x: u32, y: u32) -> u32 {
    let q = x ^ y;
    return ((q & 1u) << 5u) | ((y & 1u) << 4u) | ((q & 2u) << 2u) | ((y & 2u) << 1u) | ((q & 4u) >> 1u) | ((y & 4u) >> 2u);
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out = mesh_vertex(in);
    out.cover = node_covers[in.packed2 & 0xFFFFu];
    return out;
}

// The node's own colour, at its own depth, where the pixel's threshold
// picks this node, and nothing where it does not. Nothing *here*: every
// node this draws is drawn once more behind everything, whole, by
// `mesh.wgsl` itself (the backstop, `scene.rs`), so a pixel shows the sky
// only where no node of the swap has land (the owner's rule: no see-through
// pixel at any loading speed). Two draws rather than one that writes the
// pushed-back depth itself (`frag_depth`): the depth stays the rasteriser's,
// so a fragment behind what is drawn already can be dropped before it is
// shaded, in this draw and in the backstop's.
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let px = vec2<u32>(in.clip_pos.xy);
    let threshold = (f32(bayer(px.x & 7u, px.y & 7u)) + 0.5) / 64.0;
    let picked = in.cover.y <= threshold && threshold < in.cover.x;
    // The colour first: its texture samples want uniform control flow.
    let color = mesh_colour(in);
    if (!picked) {
        discard;
    }
    return color;
}
