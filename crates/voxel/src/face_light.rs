//! The light a face shows (`docs/LIGHT.md` §6.1): from the cells in front of
//! it to its four corners.
//!
//! A cell has whole levels ([`crate::light`]). A face shows, at each corner,
//! the mean of the cells that touch that corner on its open side, so light
//! falls off smoothly along a floor instead of in steps a block wide. Only
//! cells light passes through are counted: a wall beside a face takes nothing
//! off its light, since that is what the shade (ambient occlusion) is for, and
//! counted twice a cave's corners would be black.
//!
//! The mesher asks for the light of a cell and knows nothing of where it comes
//! from: a solve for level 0 and a formula for the coarse levels
//! (`cubara_world::node_light`).

use crate::light::MAX_LIGHT;

/// The light of one cell, as a face beside it shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellLight {
    /// Daylight, 0 to [`MAX_LIGHT`].
    pub sky: u8,
    /// The daylight the level above shows at this place: what `sky` turns
    /// into as the node morphs toward that level, so a swap changes no light.
    pub parent_sky: u8,
    /// Light from lamps.
    pub block: u8,
}

impl CellLight {
    /// Under the open sky with no lamp near. What every face showed before
    /// there was light, and shows with the light switched off.
    pub const FULL: Self = Self {
        sky: MAX_LIGHT,
        parent_sky: MAX_LIGHT,
        block: 0,
    };

    /// No light at all.
    pub const DARK: Self = Self {
        sky: 0,
        parent_sky: 0,
        block: 0,
    };
}

/// The light a lattice is meshed in.
#[derive(Clone, Copy)]
pub enum MeshLight<'a> {
    /// Every cell that light passes through has this much, so no cell is
    /// asked: a node in the open air, one deep in the rock, or the light
    /// switched off ([`CellLight::FULL`]).
    Uniform(CellLight),
    /// Asked cell by cell.
    Cells {
        /// The light of the cell `(x, y, z)` of the lattice, or of one a step
        /// outside it on any axis. `None` where no light passes (rock).
        cell: &'a dyn Fn(i32, i32, i32) -> Option<CellLight>,
        /// The light a face is drawn in whose front cell `(x, y, z)` lets
        /// none through. There is such a face on a node's border only: the
        /// neighbour of its own level covers it, and it is drawn for the one
        /// of another level of detail that leaves it open
        /// (`cubara_world::mesh`). So it is seen at a change of level and
        /// where the land is still loading, and what it shows there has to
        /// be the land's light, not black.
        covered: &'a dyn Fn(i32, i32, i32) -> CellLight,
    },
}

impl MeshLight<'_> {
    /// The light switched off: every face as bright as the open sky makes it.
    pub const FULL: Self = Self::Uniform(CellLight::FULL);

    /// The light of the cell `p` of the lattice, or of one a step outside it;
    /// `None` where no light passes.
    pub(crate) fn at(&self, [x, y, z]: [i32; 3]) -> Option<CellLight> {
        match self {
            Self::Uniform(all) => Some(*all),
            Self::Cells { cell, .. } => cell(x, y, z),
        }
    }
}

/// The light at a face's four corners, in the mesher's corner order: (0, 0),
/// (1, 0), (1, 1), (0, 1) along the face's two axes.
///
/// Part of what two faces must have alike to be merged into one quad, as
/// their shade is: a quad has four corners and can show one straight slope of
/// light, no more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CornerLight {
    pub sky: [u8; 4],
    pub parent_sky: [u8; 4],
    pub block: [u8; 4],
}

impl CornerLight {
    /// For a cell with no face.
    pub const NONE: Self = Self::flat(CellLight::DARK);

    /// The same light at all four.
    pub const fn flat(light: CellLight) -> Self {
        Self {
            sky: [light.sky; 4],
            parent_sky: [light.parent_sky; 4],
            block: [light.block; 4],
        }
    }

    /// The light at corner `k`.
    pub fn at(&self, k: usize) -> CellLight {
        CellLight {
            sky: self.sky[k],
            parent_sky: self.parent_sky[k],
            block: self.block[k],
        }
    }

    /// The corners in the order a face that looks down its axis lays them:
    /// the same four, wound the other way (as its shade is turned).
    pub fn turned(self) -> Self {
        let turn = |c: [u8; 4]| [c[0], c[3], c[2], c[1]];
        Self {
            sky: turn(self.sky),
            parent_sky: turn(self.parent_sky),
            block: turn(self.block),
        }
    }
}

/// The mean of `cells`, rounded half up to a whole level; `None` of none.
pub(crate) fn mean(cells: impl IntoIterator<Item = CellLight>) -> Option<CellLight> {
    let (mut sum, mut n) = ([0u32; 3], 0);
    for cell in cells {
        for (sum, level) in sum.iter_mut().zip([cell.sky, cell.parent_sky, cell.block]) {
            *sum += u32::from(level);
        }
        n += 1;
    }
    (n > 0).then(|| {
        let [sky, parent_sky, block] = sum.map(|sum| ((2 * sum + n) / (2 * n)) as u8);
        CellLight {
            sky,
            parent_sky,
            block,
        }
    })
}

/// The light at the four corners of a face (`docs/LIGHT.md` §6.1). `cell` is
/// the light of the cell so many steps along the face's two axes from the one
/// in front of it, in the layer on its open side, and `None` where no light
/// passes.
///
/// ```text
/// use the front cell always; the two beside it if light passes them;
/// the diagonal one if light passes it and at least one of those two
/// corner = the mean of those used, rounded half up to a whole level
/// ```
///
/// The diagonal cell is left out behind two walls because light cannot get
/// from there to the corner: counted, a lamp in the next room would shine
/// through the crack between two blocks.
///
/// `covered` is the light of a face whose front cell lets none through
/// ([`MeshLight::Cells`]), asked only for such a face: it stands in for the
/// front cell, and the cells beside it count as for any other.
pub(crate) fn corner_light(
    cell: impl Fn(i32, i32) -> Option<CellLight>,
    covered: impl FnOnce() -> CellLight,
) -> CornerLight {
    let front = cell(0, 0).unwrap_or_else(covered);
    // The nine cells that touch the face's corners, each asked once:
    // `round[dv + 1][du + 1]`.
    let round: [[Option<CellLight>; 3]; 3] = std::array::from_fn(|j| {
        std::array::from_fn(|i| {
            if (i, j) == (1, 1) {
                Some(front)
            } else {
                cell(i as i32 - 1, j as i32 - 1)
            }
        })
    });
    // Open ground under the sky, the floor of a hall: most faces by far.
    if round.iter().flatten().all(|c| *c == Some(front)) {
        return CornerLight::flat(front);
    }
    let mut out = CornerLight::flat(front);
    for (k, (cu, cv)) in [(0, 0), (1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
        let (a, b) = (round[1][2 * cu], round[2 * cv][1]);
        let c = round[2 * cv][2 * cu].filter(|_| a.is_some() || b.is_some());
        let used = [Some(front), a, b, c];
        let lit = mean(used.into_iter().flatten()).unwrap_or(front);
        out.sky[k] = lit.sky;
        out.parent_sky[k] = lit.parent_sky;
        out.block[k] = lit.block;
    }
    out
}

/// How bright a corner is seen, for choosing the diagonal a quad is cut
/// along: its shade times its light. A quad is two triangles, and the corner
/// that differs from the other three has to lie *on* the cut or it bleeds
/// over half the quad; by the shade alone a round pool of light under a hole
/// comes out as a pinwheel.
///
/// Whole numbers, so the cut is the same on every machine. With one light at
/// all four corners the choice is the shade's, as it was before light.
pub(crate) fn seen(ao: u8, light: CellLight) -> u32 {
    (2 + ao as u32) * CURVE[light.sky.max(light.block) as usize]
}

/// 0.8 of the brightness a level, the curve the shader draws (`light.wgsl`),
/// times 1024.
const CURVE: [u32; MAX_LIGHT as usize + 1] = [
    36, 45, 56, 70, 88, 110, 137, 172, 215, 268, 336, 419, 524, 655, 819, 1024,
];

/// The light of a level as the shader adds it up (`light.wgsl`'s
/// `sky_curve`, 0.8^2.2 a level), times 65536: [`CURVE`] is what that looks
/// like on screen.
const LINEAR: [u32; MAX_LIGHT as usize + 1] = [
    42, 68, 111, 181, 296, 484, 790, 1291, 2109, 3446, 5630, 9198, 15027, 24552, 40113, 65536,
];

/// The level a vertex put `t` of the way along an edge carries, from a
/// corner of level `from` to one of level `to` (`docs/LIGHT.md` §6.2): the
/// one whose light is nearest to what is drawn there. Between two corners
/// the light is a straight line, not the level: half way from 15 to 11 the
/// mean level, 13, is a third too dark, and 14 is 7% too bright. From a
/// table and not a power, so it is the same level on every machine.
pub(crate) fn level_between(from: u32, to: u32, t: f32) -> u32 {
    let light = |level: u32| LINEAR[level as usize] as f32;
    let drawn = light(from) + (light(to) - light(from)) * t;
    let off = |level: &u32| (light(*level) - drawn).abs();
    (0..=u32::from(MAX_LIGHT))
        .min_by(|a, b| off(a).total_cmp(&off(b)))
        .unwrap_or(from)
}

/// The share of the daylight a level lets through, in linear light: `light.wgsl`'s
/// `sky_curve`.
pub fn sky_share(level: u8) -> f32 {
    LINEAR[usize::from(level.min(MAX_LIGHT))] as f32 / 65536.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sky(sky: u8) -> Option<CellLight> {
        Some(CellLight {
            sky,
            parent_sky: sky,
            block: 0,
        })
    }

    /// A face's cells as a picture: three rows of three, `#` a cell no light
    /// passes, a digit or letter the daylight of an open one (`f` is 15).
    fn cells(rows: [&str; 3]) -> impl Fn(i32, i32) -> Option<CellLight> {
        let rows = rows.map(|row| row.as_bytes().to_vec());
        move |du, dv| {
            let cell = rows[(dv + 1) as usize][(du + 1) as usize] as char;
            cell.to_digit(16).and_then(|level| sky(level as u8))
        }
    }

    /// What an open front cell never asks for.
    fn dark() -> CellLight {
        CellLight::DARK
    }

    /// A face whose front cell is rock is one a neighbour at another level
    /// of detail lays open. It shows the light it is given for that, with
    /// the open cells beside it counted as for any face: never black for
    /// having no cell of its own.
    #[test]
    fn a_covered_face_shows_the_light_it_is_given() {
        let given = || CellLight {
            sky: 12,
            parent_sky: 13,
            block: 2,
        };
        let buried = corner_light(cells(["###", "###", "###"]), given);
        assert_eq!(buried.sky, [12; 4]);
        assert_eq!(buried.parent_sky, [13; 4]);
        assert_eq!(buried.block, [2; 4]);
        // The cell over it is open sky: 12 and 15 make 13.5, so 14, at the
        // two corners that touch it.
        let under_the_sky = corner_light(cells(["###", "###", "#f#"]), given);
        assert_eq!(under_the_sky.sky, [12, 12, 14, 14]);
        // An open front cell is its own light, and nothing is asked.
        let open = corner_light(cells(["###", "#7#", "###"]), || {
            panic!("the front cell is open")
        });
        assert_eq!(open.sky, [7; 4]);
    }

    #[test]
    fn a_face_in_one_light_shows_that_light() {
        assert_eq!(
            corner_light(|_, _| sky(9), dark).sky,
            [9; 4],
            "nothing to take a mean of"
        );
        // And walls round it take nothing off: that is the shade's to do.
        let walled = corner_light(cells(["###", "#9#", "###"]), dark);
        assert_eq!(walled.sky, [9; 4]);
    }

    #[test]
    fn a_corner_is_the_mean_of_the_open_cells_that_touch_it() {
        // Corner 0 touches the cells at -1: 4, 8, 2 and the front's 6 make 5.
        // Corner 2 touches those at +1: 6, 7, 9, f make 9.25, so 9.
        let light = corner_light(cells(["428", "867", "19f"]), dark);
        assert_eq!(light.sky[0], 5);
        assert_eq!(light.sky[2], 9);
        // Corner 1 is +1 along the first axis, -1 along the second: 6, 7, 2
        // and 8 make 5.75, which is nearer 6.
        assert_eq!(light.sky[1], 6);
        // Corner 3: 6, 8, 9, 1 make 6.
        assert_eq!(light.sky[3], 6);
    }

    #[test]
    fn a_half_rounds_up() {
        // 6 and 7 with the two others walls: 6.5.
        let light = corner_light(cells(["###", "#67", "###"]), dark);
        assert_eq!(light.sky[1], 7);
        assert_eq!(light.sky[2], 7);
        assert_eq!(light.sky[0], 6, "only the front cell touches it");
    }

    #[test]
    fn no_light_comes_round_two_walls() {
        // The diagonal cell is bright and both cells beside it are walls: a
        // lamp in the next room. The corner keeps the front cell's light.
        let light = corner_light(cells(["###", "#2#", "##f"]), dark);
        assert_eq!(light.sky, [2; 4]);
        // One of the two open, and it is a way round: 2, 2 and 15 make 6.33.
        let light = corner_light(cells(["###", "#22", "##f"]), dark);
        assert_eq!(light.sky[2], 6);
    }

    #[test]
    fn each_light_has_its_own_mean() {
        let cell = |du: i32, _: i32| {
            Some(CellLight {
                sky: 10,
                parent_sky: if du > 0 { 4 } else { 8 },
                block: if du < 0 { 12 } else { 0 },
            })
        };
        let light = corner_light(cell, dark);
        assert_eq!(light.sky, [10; 4]);
        assert_eq!(light.parent_sky, [8, 6, 6, 8]);
        assert_eq!(light.block, [6, 0, 0, 6]);
    }

    #[test]
    fn turned_is_the_same_four_the_other_way_round() {
        let light = CornerLight {
            sky: [1, 2, 3, 4],
            parent_sky: [5, 6, 7, 8],
            block: [9, 10, 11, 12],
        };
        let turned = light.turned();
        assert_eq!(turned.sky, [1, 4, 3, 2]);
        assert_eq!(turned.parent_sky, [5, 8, 7, 6]);
        assert_eq!(turned.block, [9, 12, 11, 10]);
        assert_eq!(turned.turned(), light);
    }

    #[test]
    fn the_cut_follows_shade_times_light() {
        let lit = |sky| CellLight {
            sky,
            ..CellLight::FULL
        };
        // In one light the brighter shade is the brighter corner, at every
        // level: the cut is the one the shade alone chose.
        for level in 0..=MAX_LIGHT {
            for ao in 0..3 {
                assert!(seen(ao + 1, lit(level)) > seen(ao, lit(level)));
            }
        }
        // And in one shade the brighter light is.
        for level in 0..MAX_LIGHT {
            assert!(seen(3, lit(level)) < seen(3, lit(level + 1)));
        }
        // A lamp counts where the sky does not reach.
        let lamp = CellLight {
            sky: 0,
            parent_sky: 0,
            block: 12,
        };
        assert_eq!(seen(3, lamp), seen(3, lit(12)));
    }

    /// A vertex on an edge has the level whose brightness is nearest the
    /// line's there: the corner's own at either end and between two alike,
    /// and half way from 15 to 11 not the mean, 13, but 14.
    #[test]
    fn a_point_on_an_edge_has_the_level_nearest_what_is_drawn() {
        for level in 0..=15 {
            assert_eq!(level_between(level, level, 0.3), level);
            assert_eq!(level_between(level, 4, 0.0), level);
            assert_eq!(level_between(4, level, 1.0), level);
        }
        assert_eq!(level_between(15, 11, 0.5), 14);
        assert_eq!(level_between(11, 15, 0.5), 14);
        assert_eq!(level_between(15, 0, 0.5), 14);
        assert_eq!(level_between(0, 15, 0.25), 12);
        // The table is the shader's curve: `exp2(-0.70823)` of the light a
        // level, which is this factor, from all of it at 15 down.
        let mut curve = 65536.0f64;
        for level in (0..15).rev() {
            curve *= 0.6120706097674897;
            let light = f64::from(LINEAR[level]);
            assert!((light - curve).abs() <= 0.5, "level {level}");
        }
        assert_eq!(LINEAR[15], 65536);
    }
}
