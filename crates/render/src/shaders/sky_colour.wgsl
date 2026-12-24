// The sky's colour in a direction, and so the haze's: far land fades to what
// the sky shows just behind it, at every height and on every side of a low
// sun. `sky.wgsl` paints the sky with it and every scene shader hazes with
// it, so the two cannot differ. The CPU's form is `air.rs`'s `Air::colour`,
// line for line; the hour's colours come from there too.
//
// Without a gradient (`fog_color.w` 0: no hour, `--sky-gradient off`, an eye
// in water) it is `fog_color`, to the bit.

// How fast the horizon's colour goes over into the middle's, and the middle's
// into the zenith's. Neither ends anywhere, so no line shows where one does.
const SKY_LOW: f32 = 8.5;
const SKY_MIDDLE: f32 = 2.8;

fn sky_colour(dir: vec3<f32>) -> vec3<f32> {
    if frame.fog_color.w == 0.0 {
        return frame.fog_color.rgb;
    }
    let up = max(dir.y, 0.0);
    // 1 on the sun's side of the sky, 0 on the other, and one half overhead.
    let sun = frame.sky_sun.xz;
    let way = 0.5 + 0.5 * dot(dir.xz, sun / max(length(sun), 1e-4));
    let side = way * way * (3.0 - 2.0 * way);
    let low = mix(frame.sky_low[1].rgb, frame.sky_low[0].rgb, side);
    let middle = mix(frame.sky_middle[1].rgb, frame.sky_middle[0].rgb, side);
    let base = frame.zenith.rgb
        + (middle - frame.zenith.rgb) * exp(-up * SKY_MIDDLE)
        + (low - middle) * exp(-up * SKY_LOW);
    let near = max(dot(dir, frame.sky_sun.xyz), 0.0);
    let near2 = near * near;
    let near4 = near2 * near2;
    return mix(base, frame.glow.rgb, frame.sky_sun.w * near4 * near4);
}

// The haze over `p` as `eye` sees it.
fn haze_colour(eye: vec3<f32>, p: vec3<f32>) -> vec3<f32> {
    let way = p - eye;
    return sky_colour(way / max(length(way), 1e-3));
}
