// selftest: a shader that hazes with the horizon's colour, whatever the sky
// shows behind it.
fn haze_over(lit: vec3<f32>, amount: f32) -> vec3<f32> {
    return mix(lit, frame.fog_color.rgb, amount);
}
