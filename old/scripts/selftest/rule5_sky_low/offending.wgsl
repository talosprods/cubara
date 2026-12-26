// selftest: a shader that hazes with the sky's low colour, whichever way it
// looks.
fn haze_over(lit: vec3<f32>, amount: f32) -> vec3<f32> {
    return mix(lit, frame.sky_low[0].rgb, amount);
}
