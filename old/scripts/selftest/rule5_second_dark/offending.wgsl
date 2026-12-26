// selftest: a shader that lets the dark in by a rule of its own, and not through
// `seen_light`.
fn in_the_dark(hour: vec3<f32>, sky: f32) -> vec3<f32> {
    return mix(frame.dark.rgb, hour, sky);
}
