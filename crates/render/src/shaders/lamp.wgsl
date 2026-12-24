// The light of lamps on a block's face (`docs/LIGHT.md` §6.4;
// `crates/render/src/haze.rs`'s `lamp_wgsl`). Appended to `mesh.wgsl` with
// one value more handed from the vertex stage to the pixel: only the nodes a
// lamp lights are drawn by this pipeline (`ChunkArena::encode_lamps`), and
// `mesh.wgsl`'s own, which every other node is drawn by, is byte for byte
// what it was.

// Fire: every lamp in the game is one.
const LAMP_COLOUR: vec3<f32> = vec3<f32>(1.0, 0.72, 0.42);

// How much lamp light a corner shows, 0 to 1. `packed1` is the vertex's word
// 1 (`cubara_voxel::Vertex::with_block_light`: the level in bits 18-21, the
// glow bit 22), `face` the light of the hour on its face, `sky` how much of
// the daylight reaches it, `shade` its shade (0 to 1), `morph` how far its
// node is on the way to the level above.
fn lamp_light(packed1: u32, face: vec3<f32>, sky: f32, shade: f32, morph: f32) -> f32 {
    let block = f32((packed1 >> 18u) & 0xFu);
    let glow = ((packed1 >> 22u) & 1u) == 1u;
    // A lamp adds what daylight leaves room for: nothing at noon in the
    // open, all of it at night and in a cave. Or a torch would bleach the
    // grass it stands on by day.
    let hour = max(face.r, max(face.g, face.b));
    let room = 1.0 - clamp(hour * seen_light(sky, face), 0.0, 1.0);
    // The curve daylight falls by, a level a block from the lamp; and none
    // at all where no lamp reaches, which the curve alone would not give.
    let level = sky_curve(block) * select(0.0, 1.0, block > 0.0);
    // What a lamp lights is shaded as in daylight, and fades out over its
    // node's morph band: the level above draws no lamp (§9.4). A face that
    // gives the light itself does neither: it is as bright as its fire at
    // every distance.
    return room * select(level * shade * (1.0 - morph), level, glow);
}
