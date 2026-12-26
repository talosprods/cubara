// The sky's colour in a direction, and so the haze's: far land fades to what
// the sky shows just behind it, at every height and on every side of a low
// sun. `sky.wgsl` paints the sky with it and every scene shader hazes with
// it, so the two cannot differ. The CPU's form is `air.rs`'s `Air::colour`; the
// hour's colours come from there too. Every corner of the land takes it: at an
// eye over a wide view each sum in it costs the frame a tenth of a microsecond.
//
// Without a gradient (`fog_color.w` 0: no hour, `--sky flat`, an eye
// in water) it is `fog_color`, to the bit.

// How fast the horizon's colour goes over into the middle's, and the middle's
// into the zenith's. Neither ends anywhere, so no line shows where one does.
const SKY_LOW: f32 = 8.5;
const SKY_MIDDLE: f32 = 2.8;

fn sky_colour(dir: vec3<f32>) -> vec3<f32> {
    if frame.fog_color.w == 0.0 {
        return frame.fog_color.rgb;
    }
    // 1 on the sun's side of the sky, 0 on the other, and one half overhead: a
    // smoothstep from the one to the other, written out.
    let way = dot(dir.xz, vec2(frame.sky_low[0].w, frame.sky_low[1].w));
    let side = 0.5 + way * (0.75 - 0.25 * way * way);
    var base = mix(frame.sky_low[1].rgb, frame.sky_low[0].rgb, side);
    // On the horizon and under it that is all there is, and most land is.
    if dir.y > 0.0 {
        let middle = mix(frame.sky_middle[1].rgb, frame.sky_middle[0].rgb, side);
        base = frame.zenith.rgb
            + (middle - frame.zenith.rgb) * exp(-dir.y * SKY_MIDDLE)
            + (base - middle) * exp(-dir.y * SKY_LOW);
    }
    // The glow round the sun. Where it is left out it is less than a tenth of
    // a step on the screen.
    let near = dot(dir, frame.sky_sun.xyz);
    if near > 0.4 {
        let near2 = near * near;
        let near4 = near2 * near2;
        base = mix(base, frame.glow.rgb, frame.sky_sun.w * near4 * near4);
    }
    return base;
}

// The haze over `p` as `eye` sees it.
fn haze_colour(eye: vec3<f32>, p: vec3<f32>) -> vec3<f32> {
    let way = p - eye;
    return sky_colour(way / max(length(way), 1e-3));
}
