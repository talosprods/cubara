//! FROZEN: this file never changes again. It is the caves of the picture tests' land
//! (`test_land.rs`): the tunnels of a noise that the game had before its caves grew along
//! the cracks in the rock (`docs/CAVES.md` §9), kept behind the `test-land` feature so that
//! the golden pictures guard the *drawing* and not the caves. They open a round pit in one
//! column of twenty, and that is what the drawing of a hole in the ground is tested on.
//! Never built into the game (`scripts/check-architecture.sh`).

use crate::noise::value3;

const FREQ: f32 = 0.045;
const THRESHOLD: f32 = 0.6;
const SEED_MIX: u64 = 0xD6E8_FEB8_6659_FD93;

/// Whether a block of the old land is cave.
pub(crate) fn is_cave(seed: u64, block: [i32; 3]) -> bool {
    let [x, y, z] = block.map(|v| v as f32 * FREQ);
    value3(seed ^ SEED_MIX, x, y, z) > THRESHOLD
}
