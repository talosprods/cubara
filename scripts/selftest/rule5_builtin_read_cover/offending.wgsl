// ARCHITECTURE.md Rule 5: the cover pass (cover.wgsl, issue #423) is drawn
// indirectly from arena.rs like the terrain, so it must not read
// vertex_index/instance_index either -- wrong on D3D12 without indirect
// validation, and its first, instanced version drew nothing for one node on
// macOS CI's virtualized Metal adapter. Trips check-architecture.sh's grep
// on cover.wgsl for `@builtin(vertex_index|instance_index)`.
fn vs_cover(@builtin(instance_index) part: u32) -> vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}
