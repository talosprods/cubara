// The tint laid over the whole frame while the eye is in water (issue #341,
// decision 5): one triangle that covers the screen, blended over everything
// the main pass drew, last. Drawn only while under water; nothing is bound.
//
// The colour is a constant of the pipeline (`water.rs`'s `UNDER_WATER_TINT`),
// not a uniform: it does not change, and a fragment stage that reads no
// uniform is what every pipeline of the main pass is held to on Apple's
// tile-based GPU (BENCHMARKS.md's package-4 footnote).
override tint_r: f32 = 0.0;
override tint_g: f32 = 0.0;
override tint_b: f32 = 0.0;
override tint_a: f32 = 0.0;

// A direct draw of three vertices: `vertex_index` is 0, 1, 2 on every
// backend (the D3D12 rule in `check-architecture.sh` is about indirect draws).
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // (-1, -1), (3, -1), (-1, 3): the screen is the part of it inside the
    // clip square. z is 0.5: this pipeline tests no depth and writes none.
    let x = f32((index << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(index & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.5, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(tint_r, tint_g, tint_b, tint_a);
}
