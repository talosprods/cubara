// Which pixels show a node of a detail swap that dissolves (issue #492;
// `crates/render/src/dissolve.rs`, whose twin this is). Prepended to
// `dissolve.wgsl` and `tree_dissolve.wgsl`.

// Per node, by the slot `node_origins` is read by: x how far it is in (0 to
// 1), y how far it is out (0 to 1). (1, 0) is a node drawn everywhere.
@group(3) @binding(0) var<storage, read> node_covers: array<vec2<f32>>;

// The 8 x 8 Bayer matrix: `dissolve::bayer`.
fn bayer(x: u32, y: u32) -> u32 {
    let q = x ^ y;
    return ((q & 1u) << 5u) | ((y & 1u) << 4u) | ((q & 2u) << 2u) | ((y & 2u) << 1u) | ((q & 4u) >> 1u) | ((y & 4u) >> 2u);
}

// Whether the pixel at `at` (the framebuffer's) shows a node with `cover`.
fn picks(cover: vec2<f32>, at: vec2<f32>) -> bool {
    let px = vec2<u32>(at);
    let threshold = (f32(bayer(px.x & 7u, px.y & 7u)) + 0.5) / 64.0;
    return cover.y <= threshold && threshold < cover.x;
}
