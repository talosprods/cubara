// selftest: a shader with a sun term of its own.
fn shade(n: vec3<f32>) -> f32 {
    return max(dot(n, frame.sun_dir.xyz), 0.0);
}
