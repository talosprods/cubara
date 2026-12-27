// Light by the block (`docs/LIGHT.md` §6.3): what is seen of the light the hour
// lays on a face, from the daylight that reaches it. One definition, prepended
// to every shader that draws a face of the world's blocks.
//
// A face carries a whole level of daylight at each corner, 0 to 15
// (`cubara_voxel::Vertex::sky`), worked out where the mesh is made. Here it
// becomes a share of the hour's light (`face.wgsl`), and what that share leaves
// over is the dark's. In the vertex stage, so the pixel does nothing new: it
// multiplies by one light, and this is in it.

// How much of the daylight a level lets through: 0.8 of the brightness on
// screen for each level under 15, which is 0.8^2.2 in the linear light the
// shaders work in. Exactly 1 at 15, so that a face under the open sky is
// drawn in the light the hour lays on it and in nothing else.
fn sky_curve(level: f32) -> f32 {
    return select(exp2(-0.70823 * (15.0 - level)), 1.0, level >= 15.0);
}

// What is seen of a face on which the hour lays `hour` (`face.wgsl`) and which
// `sky` of the daylight reaches (`sky_curve`): that share of the hour's light,
// and never less than the dark.
//
// **The dark is one colour whichever way a face looks** (`sky.rs`'s `dark`), and
// no share of the hour's light on it: under a low sun a wall that looks to the
// west is gold and one that looks away is blue, and a share of that is a sunset
// shining into a cave through the whole mountain.
//
// **By night the share is nearer its square root** (`ambient.w`, 0 by day and 1
// at night): a night's light is so little that the share under leaves left a
// wood as black as a cave. The dark itself does not move, so a cave stays one,
// and 1 stays 1, so nothing changes under the open sky.
//
// **And no face is lighter in the dark than it is in the open**, hence the
// `min`: by night the underside of a ledge has less light than the dark. So a
// face only ever gets darker on the way into a cave, and under the open sky it
// has the hour's light and nothing else.
fn seen_light(sky: f32, hour: vec3<f32>) -> vec3<f32> {
    let share = mix(sky, sqrt(sky), frame.ambient.w);
    return max(hour * share, min(hour, frame.dark.rgb));
}
