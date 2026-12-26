//! The light a node is meshed in (`docs/LIGHT.md` §5 and §6): for each cell of
//! its lattice and one round it, how much daylight and lamp light is there,
//! and what the level above shows at that place.
//!
//! Level 0 has a solve ([`chunk_light`]), the coarse levels a formula over the
//! tops they draw ([`coarse_sky`]). Both are functions of the snapshot, so a
//! node's light is the same whoever meshes it and in whatever order, and two
//! nodes say the same of a cell they both read: no seam where they meet.
//!
//! **What the level above shows** (`parent_sky`) is what a face's light turns
//! into over its level's band in the ring schedule, so that the swap past the
//! end of the band changes no light -- also a swap that dissolves, where no
//! height moves over that band. It is one question with a short answer:
//!
//! - Over the bare land -- its ground, or its water -- the level above shows
//!   daylight. That is where the two levels differ: level 0 has the shade of
//!   its trees and of what somebody built on the ground, and the coarse levels
//!   draw neither. So the shade under a wood fades over the band, where
//!   without this it would be gone at once along a line 128 blocks from the
//!   eye.
//! - At or under the bare land's top -- in a cave, under an overhang, in the
//!   water -- the level above shows what this level shows, as near as its
//!   formula comes to a solve (§5.4), and the light stays as it is.
//!
//! Between two coarse levels there is no such difference over the ground, so
//! a coarse node's parent light is its own.
//!
//! **Under a wood** (`wood_shade`) the ground is dim at every level: each block of it at
//! level 0, each cell in the mean of its columns at the levels that draw trees over it, and
//! there the level above shows its own cell's mean.

use std::cell::{Cell, OnceCell};
use std::sync::Arc;

use cubara_voxel::{
    under_a_roof, BlockRegistry, CellLight, Channel, Chunk, ChunkLight, LightPass, NodeChunk,
    MAX_LIGHT, UNDER_LEAVES,
};

use crate::coarse_light::{coarse_sky, CellTop};
use crate::light::{chunk_light, FactsCache, LandTops, LightRoom};
use crate::mesh::NeighbourBlocks;
use crate::node::NodeKey;
use crate::wood_shade::mean_level;
use crate::world::WorldSnapshot;

const SIZE: i32 = Chunk::SIZE as i32;

/// The light of a node's cells.
pub(crate) enum NodeLight<'a> {
    /// Every cell that light passes through has this much: a node in the open
    /// air, or one deep in the rock.
    Uniform(CellLight),
    /// A chunk, from its solve.
    Fine(Fine<'a>),
    /// A coarse node, from the formula.
    Coarse(Coarse<'a>),
}

impl NodeLight<'_> {
    /// The light of the lattice cell `(x, y, z)`, or of one a step outside
    /// the lattice; `None` where no light passes.
    pub(crate) fn cell(&self, x: i32, y: i32, z: i32) -> Option<CellLight> {
        match self {
            NodeLight::Uniform(all) => Some(*all),
            NodeLight::Fine(fine) => fine.cell(x, y, z),
            NodeLight::Coarse(coarse) => coarse.cell(x, y, z),
        }
    }

    /// The light of a face whose front cell `(x, y, z)` lets none through
    /// (`cubara_voxel::MeshLight::Cells`): one on the node's border that
    /// its neighbour of the same level covers, kept for a neighbour at
    /// another level of detail that draws its ground lower there. It is seen
    /// at a change of level and where the land is still loading.
    ///
    /// **As that neighbour would show it** (`docs/LIGHT.md` §6.1, as built):
    /// daylight at the top of the bare land, and a level less for each block
    /// under it, so the side of a block of the surface is in daylight and one
    /// deep under the land is dark, cave or not. The top is the lowest that
    /// any of them draws there, the node's own level with them: they lie a
    /// block or two apart on gentle land, and tens of blocks on a cliff,
    /// where the own level's alone made a black strip of a wall in the open
    /// air (#357). The same sum at every level. A node with one light
    /// everywhere shows that light on these faces too, whatever their depth:
    /// asking cell by cell for them alone would take the short way from most
    /// nodes.
    ///
    /// **Where a wood stands up** (`docs/BIOMES.md` §8.3) its side is the side it has where
    /// nothing covers it, and the land under it darkens from the shade of the crowns on: the
    /// level beside draws the trees one by one, and one sees in between them.
    pub(crate) fn covered(&self, x: i32, y: i32, z: i32) -> CellLight {
        let sky = match self {
            NodeLight::Uniform(all) => return *all,
            NodeLight::Fine(fine) => covered_sky(fine.floor + y - fine.lowest_top(x, z)),
            NodeLight::Coarse(coarse) => {
                let (row, lowest) = (coarse.corner[1] + y, coarse.lowest_top(x, z));
                coarse_covered_sky(row, coarse.top(x, z), lowest)
            }
        };
        CellLight {
            sky,
            parent_sky: sky,
            block: 0,
        }
    }
}

/// The daylight on a face rock covers whose front cell is `over_the_top`
/// blocks over the top of the bare land, less than 0 under it: all of it at
/// the top, a level less a block under it. Over the top there is a trunk or
/// something built, in the open.
fn covered_sky(over_the_top: i32) -> u8 {
    (i32::from(MAX_LIGHT) + over_the_top.min(0)).max(0) as u8
}

/// [`covered_sky`] in a coarse cell that draws `top`, for the face whose front cell is in the
/// block row `row`, `lowest` the lowest top of the bare land there: in the shade where a wood
/// stands up on it.
fn coarse_covered_sky(row: i32, top: CellTop, lowest: i32) -> u8 {
    covered_sky(match top.ground > top.land {
        true if row > top.land => 0,
        true => (row - lowest).min(0) - SHADE,
        false => row - lowest,
    })
}

/// Whether a chunk whose lowest row is `floor` lies so far under
/// `lowest_top`, the lowest top of the bare land over it and round it, that
/// [`covered_sky`] is dark in every cell its faces read, the row over its
/// own rows too.
fn is_deep_under(floor: i32, lowest_top: i32) -> bool {
    floor + SIZE + i32::from(MAX_LIGHT) <= lowest_top
}

/// The blocks a node's light is asked about: its own, and its neighbours'.
pub(crate) struct Around<'a> {
    pub(crate) world: &'a WorldSnapshot,
    pub(crate) registry: &'a BlockRegistry,
    pub(crate) node: NodeKey,
    pub(crate) chunk: &'a NodeChunk,
    pub(crate) neighbours: &'a NeighbourBlocks<'a>,
}

impl Around<'_> {
    /// Whether light passes the lattice cell: by the node's own blocks inside
    /// it, and by its neighbours' outside.
    fn passes(&self, x: i32, y: i32, z: i32) -> bool {
        let dims = self.chunk.mesh_dims().map(|n| n as i32);
        let inside =
            (0..dims[0]).contains(&x) && (0..dims[1]).contains(&y) && (0..dims[2]).contains(&z);
        if inside {
            let block = self.chunk.drawn(x as usize, y as usize, z as usize);
            self.registry.light(block).0 != LightPass::Opaque
        } else {
            self.neighbours.passes_light(x, y, z)
        }
    }
}

/// The light of `around.node`.
pub(crate) fn node_light<'a>(around: Around<'a>, land: &FactsCache) -> NodeLight<'a> {
    if around.node.level > 0 {
        return NodeLight::Coarse(Coarse::of(around));
    }
    let (world, coord) = (around.world, around.node.chunk_origin());
    // The room a solve works in is made for this chunk alone: 80 KB to clear,
    // against a job of a millisecond.
    let light = chunk_light(world, land, coord, &mut LightRoom::default());
    let uniform = match (&light.sky, &light.block) {
        (Channel::Uniform(sky), Channel::Uniform(block)) => Some((*sky, *block)),
        _ => None,
    };
    // In daylight everywhere, the level above shows daylight too, and nothing
    // more is asked: most chunks a player sees the top of.
    if let Some((MAX_LIGHT, block)) = uniform {
        return NodeLight::Uniform(CellLight {
            block,
            ..CellLight::FULL
        });
    }
    let bare = std::array::from_fn(|i| {
        let (dx, dz) = (i as i32 % 3 - 1, i as i32 / 3 - 1);
        land.land_tops(world, [coord.x + dx, coord.z + dz])
    });
    let fine = Fine {
        around,
        light,
        bare,
        floor: coord.world_block()[1],
    };
    // No daylight anywhere and all of it deep under the land's top: the
    // level above shows the same, and so does a face rock covers.
    match uniform {
        Some((0, block)) if fine.is_deep_under_the_land() => NodeLight::Uniform(CellLight {
            block,
            ..CellLight::DARK
        }),
        _ => NodeLight::Fine(fine),
    }
}

/// A chunk's light, cell by cell.
pub(crate) struct Fine<'a> {
    around: Around<'a>,
    light: ChunkLight,
    /// The land's tops in the nine chunk columns the chunk and the cells
    /// round it stand in, `x` first.
    bare: [Arc<LandTops>; 9],
    /// The row of the chunk's lowest cells.
    floor: i32,
}

impl Fine<'_> {
    /// The top of the bare land in the column `(x, z)`, -1 to 16 each from
    /// the chunk's corner.
    fn bare_top(&self, x: i32, z: i32) -> i32 {
        let (tops, [x, z]) = self.column(x, z);
        tops.bare_at(x, z)
    }

    /// The tops the column is one of, and its place there.
    fn column(&self, x: i32, z: i32) -> (&LandTops, [usize; 2]) {
        let [x, z] = [x, z].map(|c| (c + SIZE) as usize);
        let tops = &self.bare[z / Chunk::SIZE * 3 + x / Chunk::SIZE];
        (tops, [x % Chunk::SIZE, z % Chunk::SIZE])
    }

    /// The leaf that closes a wood's roof over the column, if there is one.
    fn roof(&self, x: i32, z: i32) -> Option<i32> {
        let (tops, [x, z]) = self.column(x, z);
        tops.roof_at(x, z)
    }

    /// What level 1 shows on the ground of the column: its cell is two blocks wide.
    fn mean_of_the_cell(&self, x: i32, z: i32) -> u8 {
        let [x, z] = [x, z].map(|c| c.div_euclid(2) * 2);
        let columns = [[0, 0], [1, 0], [0, 1], [1, 1]].map(|[dx, dz]| [x + dx, z + dz]);
        let under = columns.iter().filter(|[x, z]| self.roof(*x, *z).is_some());
        mean_level(under.count() as u32, 4)
    }

    /// The lowest top any level a face is seen from draws there: this one's,
    /// or a neighbour's at another level ([`NodeLight::covered`]).
    fn lowest_top(&self, x: i32, z: i32) -> i32 {
        let others = self.around.neighbours.lowest_top(x, z);
        self.bare_top(x, z).min(others)
    }

    /// Whether every cell the chunk's faces read is so far under the top of
    /// the bare land in its column that a face rock covers is dark there
    /// ([`NodeLight::covered`]): as many blocks as light has levels. By the
    /// same tops as there. No test would notice if it asked this level's own
    /// alone: that shows only on a chunk of rock whose every column stands 31
    /// blocks over its floor, with a cliff one column on. There is none within
    /// 192 blocks of the default world's highest summit, nor by the canyon's
    /// wall the test of the cliffs stands on.
    fn is_deep_under_the_land(&self) -> bool {
        (-1..=SIZE).all(|z| (-1..=SIZE).all(|x| is_deep_under(self.floor, self.lowest_top(x, z))))
    }

    fn cell(&self, x: i32, y: i32, z: i32) -> Option<CellLight> {
        if !self.around.passes(x, y, z) {
            return None;
        }
        let sky = self.light.sky.at([x, y, z]);
        let over_the_land = self.floor + y - self.bare_top(x, z);
        let block = self.light.block.at([x, y, z]);
        if over_the_land <= 0 {
            return Some(CellLight {
                sky,
                parent_sky: sky,
                block,
            });
        }
        // (Where all of the daylight falls, whoever felled the trees over it.)
        let roofed = || self.roof(x, z).is_some_and(|roof| self.floor + y < roof);
        let dim = sky < MAX_LIGHT && roofed();
        let under = |light: u8| if dim { under_a_roof(light) } else { light };
        Some(CellLight {
            sky: under(sky),
            // On the ground the level above has its own cell's; higher up it draws the
            // trees themselves, trunks and all, as dim as they are here.
            parent_sky: match self.around.world.worldgen().wood() {
                Some(_) if over_the_land == 1 => self.mean_of_the_cell(x, z),
                _ => under(MAX_LIGHT),
            },
            block,
        })
    }
}

/// The last level that draws a wood's trees as trees.
const MODELS_TO: u32 = 2;

/// How many levels of the daylight a wood's crowns take.
const SHADE: i32 = (MAX_LIGHT - UNDER_LEAVES) as i32;

/// How many cells beyond the node's own a coarse node's light asks the tops
/// of: one for the cells its faces read, and as far as light goes sideways
/// from there, 7 cells where they are two blocks wide.
const REACH: i32 = 1 + (MAX_LIGHT as i32 - 1) / 2;

/// The cells along a side of what a coarse node's light asks the tops of.
const SIDE: i32 = SIZE + 2 * REACH;

/// A coarse node's light, cell by cell.
pub(crate) struct Coarse<'a> {
    around: Around<'a>,
    /// How wide its cells are, in blocks.
    w: i32,
    /// The world block of its lattice's corner.
    corner: [i32; 3],
    /// The tops of its cells and of those round them, each asked once: most
    /// are never asked for, since a cell over its own ground asks no other.
    tops: Vec<Cell<Option<CellTop>>>,
    /// How many of the columns of its cells, and of the two round them, stand under a
    /// crown; `None` where no tree stands as a tree ([`shade`](Self::shade)).
    crowned: OnceCell<Option<Vec<u16>>>,
}

/// The cells along a side of [`Coarse::crowned`].
const CROWNED: i32 = SIZE + 4;

impl<'a> Coarse<'a> {
    fn of(around: Around<'a>) -> Self {
        Self {
            w: around.node.extent_chunks(),
            corner: around.node.world_origin(),
            tops: vec![Cell::new(None); (SIDE * SIDE) as usize],
            crowned: OnceCell::new(),
            around,
        }
    }

    /// Where daylight falls to in the cell `(x, z)` of the lattice.
    fn top(&self, x: i32, z: i32) -> CellTop {
        let slot = &self.tops[((z + REACH) * SIDE + x + REACH) as usize];
        if let Some(top) = slot.get() {
            return top;
        }
        let (x0, z0) = (self.corner[0] + x * self.w, self.corner[2] + z * self.w);
        let top = CellTop::from(&self.around.world.cell_ground(x0, z0, self.w));
        slot.set(Some(top));
        top
    }

    /// The daylight on the ground of the cell `(x, z)` under the crowns of a wood, and
    /// what the level above has there.
    fn shade(&self, x: i32, z: i32) -> [u8; 2] {
        let gen = self.around.world.worldgen();
        let crowned = self.crowned.get_or_init(|| {
            let corner = [self.corner[0], self.corner[2]].map(|v| v - 2 * self.w);
            (self.around.node.level <= MODELS_TO).then(|| gen.crowned(corner, self.w, CROWNED))?
        });
        let Some(crowned) = crowned else {
            return [MAX_LIGHT; 2];
        };
        let at = |x: i32, z: i32| u32::from(crowned[((z + 2) * CROWNED + x + 2) as usize]);
        let [x0, z0] = [x, z].map(|c| c.div_euclid(2) * 2);
        let four = at(x0, z0) + at(x0 + 1, z0) + at(x0, z0 + 1) + at(x0 + 1, z0 + 1);
        let of = (self.w * self.w) as u32;
        [mean_level(at(x, z), of), mean_level(four, 4 * of)]
    }

    /// The lowest top any level a face is seen from draws there: this one's,
    /// or a neighbour's at another level ([`NodeLight::covered`]).
    fn lowest_top(&self, x: i32, z: i32) -> i32 {
        let others = self.around.neighbours.lowest_top(x, z);
        self.top(x, z).bare().min(others)
    }

    fn cell(&self, x: i32, y: i32, z: i32) -> Option<CellLight> {
        if !self.around.passes(x, y, z) {
            return None;
        }
        // A row of the lattice is a block.
        let floor = self.corner[1];
        let sky = coarse_sky(
            self.w,
            floor + y,
            |[dx, dz]| self.top(x + dx, z + dz),
            |row| self.around.passes(x, row - floor, z),
        );
        let [own, parent] = match self.around.world.worldgen().wood() {
            Some(_) => match self.top(x, z) {
                top if sky == MAX_LIGHT && floor + y == top.ground + 1 => self.shade(x, z),
                // In a wood that stands up: the shade of its crowns, as from nearer by. To
                // the formula it is a cellar, and that drew soot on the ground beside it.
                top if (top.land + 1..=top.ground).contains(&(floor + y)) => {
                    [sky.max(UNDER_LEAVES); 2]
                }
                _ => [sky; 2],
            },
            None => [sky; 2],
        };
        Some(CellLight {
            sky: own,
            parent_sky: parent,
            block: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A chunk takes the dark short way exactly where a face rock covers
    /// is dark anyway**: one row nearer the land's top such a face has a
    /// level of daylight left, and the short way would draw it black, a wall
    /// of black at the edge of what is loaded.
    #[test]
    fn the_dark_short_way_starts_where_a_covered_face_is_dark() {
        let floor = -48;
        for lowest_top in floor - 40..floor + 80 {
            // The highest cell a face of the chunk reads: the row over its own.
            let brightest = covered_sky(floor + SIZE - lowest_top);
            assert_eq!(
                is_deep_under(floor, lowest_top),
                brightest == 0,
                "a chunk from row {floor} under a top at {lowest_top}: a covered face has {brightest}"
            );
        }
        // And the falloff itself: all of the daylight at the top and over it,
        // a level less a block under it, none from 15 under.
        assert_eq!(
            [3, 0, -1, -14, -15, -40].map(covered_sky),
            [15, 15, 14, 1, 0, 0]
        );
    }

    /// **The land under a wood that stands up darkens from the shade of its crowns on, a level
    /// a block** (`docs/BIOMES.md` §8.3), and what stands on it has the daylight of a side in
    /// the open. Without a wood the top of the land is in daylight.
    #[test]
    fn the_land_under_a_wood_darkens_a_level_a_block() {
        let top = |ground, land| CellTop {
            ground,
            land,
            water: None,
        };
        let (wood, bare) = (top(30, 20), top(20, 20));
        for under in 0..20 {
            let want = |lit: u8| lit.saturating_sub(under as u8);
            assert_eq!(coarse_covered_sky(20 - under, wood, 20), want(UNDER_LEAVES));
            assert_eq!(coarse_covered_sky(20 - under, bare, 20), want(MAX_LIGHT));
            // A level beside it that draws its land lower: from there on down.
            let lower = |top| coarse_covered_sky(20 - under, top, 15);
            assert_eq!(lower(wood), want(UNDER_LEAVES + 5).min(UNDER_LEAVES));
            assert_eq!(lower(bare), want(MAX_LIGHT + 5).min(MAX_LIGHT));
        }
        for over in 1..=10 {
            assert_eq!(coarse_covered_sky(20 + over, wood, 20), MAX_LIGHT);
        }
    }
}
