// Light by the block (`docs/LIGHT.md` §6.3): how much of a face's light is
// seen, from the daylight that reaches it. One definition, prepended to every
// shader that draws a face of the world's blocks.
//
// A face carries a whole level of daylight at each corner, 0 to 15
// (`cubara_voxel::Vertex::sky`), worked out where the mesh is made. Here it
// becomes a factor on what the face would show under the open sky, in the
// vertex stage and with nothing new handed to the pixel: the pixel already
// multiplies by a face's shade, and this goes into the same number.

// The darkest a face is drawn, as a share of the brightest light of the day.
// A cave with no way to the sky is not black: until there is a lamp to carry,
// a player digs by the colour of the rock, and has to tell one layer from the
// next. `docs/LIGHT.md` §6.3 has the numbers; it drops to 0.005 with the torch.
const CAVE_FLOOR: f32 = 0.08;

// How much of the daylight a level lets through: 0.8 of the brightness on
// screen for each level under 15, which is 0.8^2.2 in the linear light the
// shaders work in. Exactly 1 at 15, so that a face under the open sky is
// drawn bit for bit as it was before there was light.
fn sky_curve(level: f32) -> f32 {
    return select(exp2(-0.70823 * (15.0 - level)), 1.0, level >= 15.0);
}

// What is seen of a face that `sky` of the daylight reaches (`sky_curve`),
// `face` being the light of the hour on it (`face_light`). Never less than
// the floor; and the floor is divided by the hour's light, which the pixel
// multiplies by again, so the darkest cave is as bright at midnight as at
// noon and does not go black when the sun sets over it. As bright in the
// brightest of its three colours: this is one number, so the dark keeps the
// colour of the hour's light, the moon's blue by night. And it lifts
// nothing over the light a face has: under a light fainter than the floor
// a face keeps that light, in the open and in a cave alike.
fn seen_light(sky: f32, face: vec3<f32>) -> f32 {
    let hour = max(face.r, max(face.g, face.b));
    return max(sky, min(CAVE_FLOOR / max(hour, 0.01), 1.0));
}
