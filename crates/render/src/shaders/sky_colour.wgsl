// The sky's colour in a direction, and so the haze's: far land fades to what
// the sky shows just behind it, at every height and on every side of a low
// sun. `sky.wgsl` paints the sky with it and every scene shader hazes with
// it, so the two cannot differ. The CPU's form is `sky.rs`'s
// `Lighting::sky_in`, line for line.
//
// Without a gradient (`fog_color.w` 0: no hour, `--sky-gradient off`, an eye
// in water) it is `fog_color`, to the bit.
fn sky_colour(dir: vec3<f32>) -> vec3<f32> {
    let up = max(dir.y, 0.0);
    let left = 1.0 - up;
    let level = frame.fog_color.rgb;
    let base = level + (frame.zenith.rgb - level) * ((1.0 - left * left) * frame.fog_color.w);
    let toward = max(dot(dir, frame.sky_sun.xyz), 0.0);
    let glow = frame.sky_sun.w * frame.fog_color.w * toward * toward * toward * (1.0 - smoothstep(0.10, 0.70, up));
    return base + (frame.glow.rgb - base) * glow;
}

// The haze over `p` as `eye` sees it.
fn haze_colour(eye: vec3<f32>, p: vec3<f32>) -> vec3<f32> {
    let way = p - eye;
    return sky_colour(way / max(length(way), 1e-3));
}
