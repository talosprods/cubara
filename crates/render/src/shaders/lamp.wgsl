// The light of lamps on a face of the world's blocks (`docs/LIGHT.md` §6.4).
// The land's: appended to `mesh.wgsl` with the lamp's light added to what a
// corner hands to the pixel (`crates/render/src/haze.rs`'s `lamp_wgsl`), and
// only the nodes a lamp lights are drawn by that pipeline
// (`ChunkArena::encode_lamps`); `mesh.wgsl`'s own, which every other node is
// drawn by, is byte for byte what it was. And the water's (`water.wgsl`).

// Fire: every lamp in the game is one. What it lights is half as bright again as
// noon on level ground: one torch makes a piece of a cave readable, and a few
// blocks on the rest stays dark.
const LAMP_COLOUR: vec3<f32> = vec3<f32>(2.32, 1.55, 0.80);

// A face that gives the light itself, a torch's flame or a furnace's mouth, is as
// bright as noon and no more. In the light it gives, a flame's red would be at its
// top with only the green going on: its orange burns out to a lemon yellow.
const FLAME_COLOUR: vec3<f32> = vec3<f32>(1.45, 1.04, 0.61);

// The light of lamps on a corner of a block, or of a thing that lies or stands
// somewhere: `lamp_light` in the colour of what it is.
fn lamp_colour(packed1: u32, hour: vec3<f32>, sky: f32, shade: f32, turned: f32) -> vec3<f32> {
    let glow = ((packed1 >> 22u) & 1u) == 1u;
    return select(LAMP_COLOUR, FLAME_COLOUR, glow) * lamp_light(packed1, hour, sky, shade, turned);
}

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
