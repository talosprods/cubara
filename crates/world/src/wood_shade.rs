//! **The shade under a wood** (`docs/BIOMES.md` §8.3): by day the ground under the crowns
//! is dim, with patches where the sun comes through.
//!
//! The solve of `docs/LIGHT.md` §5 knows leaves only as a level less a block, and light
//! comes in under a crown from every side: a wood's floor would be hardly darker than the
//! field beside it, and black round the trunk of a large tree. So **what stands under a
//! roof of leaves has the light of [`UNDER_LEAVES`](cubara_voxel::UNDER_LEAVES)**, all of
//! it ([`under_a_roof`](cubara_voxel::under_a_roof)): under three of them
//! ([`ROOF`](cubara_voxel::ROOF)), so that a stray bunch is no roof and the rim of a crown
//! lets the sun through.
//! It is a rule of the picture alone, in a world of woods alone: what grows, burns or
//! hides goes by the solve.
//!
//! A coarse level draws the trees as models and the ground in cells: a cell is as dim as
//! its columns are in the mean ([`mean_level`]), so that the shade neither ends nor jumps
//! where a level does.

use cubara_voxel::MAX_LIGHT;

/// The level of the ground with `under` of its `of` columns under a roof: the one whose
/// light is nearest to what they have in the mean.
pub(crate) fn mean_level(under: u32, of: u32) -> u8 {
    /// The sixty-fourths of the ground under leaves past which it is one, two and three
    /// levels less: where the mean light is half way between two levels of the shader's
    /// curve. A cell has 4, 16 or 64 columns.
    const PAST: [u32; 3] = [16, 42, 57];
    let share = 64 * under / of;
    MAX_LIGHT - PAST.iter().filter(|&&past| share > past).count() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_voxel::{sky_share, UNDER_LEAVES};

    /// The steps are those of the shader's curve and of the depth of the shade they are made
    /// for, at every share a cell can have.
    #[test]
    fn a_cell_is_as_dim_as_its_columns_in_the_mean() {
        for of in [4u8, 16, 64] {
            for under in 0..=of {
                let share = f32::from(under) / f32::from(of);
                let mean = 1.0 - share * (1.0 - sky_share(UNDER_LEAVES));
                let off = |level: &u8| (sky_share(*level) - mean).abs();
                let nearest = (0..=MAX_LIGHT).min_by(|a, b| off(a).total_cmp(&off(b)));
                let got = mean_level(u32::from(under), u32::from(of));
                assert_eq!(Some(got), nearest, "{under} of {of}");
            }
        }
        assert_eq!(
            [mean_level(0, 4), mean_level(4, 4)],
            [MAX_LIGHT, UNDER_LEAVES]
        );
    }
}
