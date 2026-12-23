// selftest: the ambient read by its colour letters.
fn shade(n: vec3<f32>) -> f32 {
    return mix(frame.ambient.r, 1.0, n.y);
}
