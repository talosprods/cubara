// selftest: a shader that mixes the sky's light on a face for itself.
fn lit(n: vec3<f32>) -> vec3<f32> {
    return mix(frame.shade[1].rgb, frame.shade[0].rgb, n.y * 0.5 + 0.5);
}
