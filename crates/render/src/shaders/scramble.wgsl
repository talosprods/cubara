// Chance from whole numbers only: the same on every graphics card.

// One step of PCG.
fn scramble(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// 0 to under 1.
fn share(v: u32) -> f32 {
    return f32(v >> 8u) / 16777216.0;
}
