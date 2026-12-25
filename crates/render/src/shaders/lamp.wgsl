// The light of lamps on a face of the world's blocks (`docs/LIGHT.md` §6.4).
// The land's: appended to `mesh.wgsl` with the lamp's light added to what a
// corner hands to the pixel (`crates/render/src/haze.rs`'s `lamp_wgsl`), and
// only the nodes a lamp lights are drawn by that pipeline
// (`ChunkArena::encode_lamps`); `mesh.wgsl`'s own, which every other node is
// drawn by, is byte for byte what it was. And the water's (`water.wgsl`).

// Fire: every lamp in the game is one. As bright as noon on level ground, so a
// level of lamp light is worth a level of daylight.
const LAMP_COLOUR: vec3<f32> = vec3<f32>(1.45, 1.04, 0.61);

// How much lamp light a corner shows, 0 to 1. `packed1` is the vertex's word
// 1 (`cubara_voxel::Vertex::with_block_light`: the level in bits 18-21, the
// glow bit 22), `hour` the light of the hour on its face, `sky` how much of
// the daylight reaches it, `shade` its shade (0 to 1), `turned` how far its
// daylight has turned into the level above's (`morph.wgsl`'s `light_turned`).
fn lamp_light(packed1: u32, hour: vec3<f32>, sky: f32, shade: f32, turned: f32) -> f32 {
    let block = f32((packed1 >> 18u) & 0xFu);
    let glow = ((packed1 >> 22u) & 1u) == 1u;
    // A lamp adds what daylight leaves room for: nothing at noon in the
    // open, all of it at night and in a cave. Or a torch would bleach the
    // grass it stands on by day.
    let seen = seen_light(sky, hour);
    let room = 1.0 - clamp(max(seen.r, max(seen.g, seen.b)), 0.0, 1.0);
    // The curve daylight falls by, a level a block from the lamp; and none
    // at all where no lamp reaches, which the curve alone would not give.
    let level = sky_curve(block) * select(0.0, 1.0, block > 0.0);
    // What a lamp lights is shaded as in daylight, and fades out as the
    // daylight turns into the level above's: that level draws no lamp (§9.4).
    // A face that gives the light itself does neither: it is as bright as its
    // fire at every distance.
    return room * select(level * shade * (1.0 - turned), level, glow);
}
