// selftest: a shader that takes a block's light by a number of its own, and not
// through `block_light` or `water_light`.
fn lit(face: u32) -> vec3<f32> {
    return frame.faces[face].rgb;
}
