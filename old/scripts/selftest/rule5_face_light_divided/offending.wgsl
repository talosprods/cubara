// selftest: a read of the sun behind a division on the same line.
fn shade(n: vec3<f32>) -> f32 {
    return n.y / 2.0 * frame.sun_dir.y;
}
