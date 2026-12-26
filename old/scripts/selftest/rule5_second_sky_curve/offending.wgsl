// selftest: a curve of this shader's own from a level of light to brightness.
fn sky_curve(level: f32) -> f32 {
    return level / 15.0;
}
