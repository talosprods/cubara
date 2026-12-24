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
//! into over its level's morph band, so that the swap at the end of the band
//! changes no light. It is one question with a short answer:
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

use std::cell::Cell;
use std::sync::Arc;

use cubara_voxel::{
    BlockRegistry, CellLight, Channel, Chunk, ChunkLight, LightPass, NodeChunk, MAX_LIGHT,
};

use crate::coarse_light::{coarse_sky, CellTop};
use crate::light::{chunk_light, FactsCache, LandTops, LightRoom};
use crate::mesh::NeighbourBlocks;
use crate::node::NodeKey;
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
    /// **As the level above would show it** (`docs/LIGHT.md` §6.1, as built):
    /// daylight at the top of the bare land, and a level less for each block
    /// under it, so the side of a block of the surface is in daylight and one
    /// deep under the land is dark, cave or not. The same sum at every level,
    /// from the tops each level has anyway. A node with one light everywhere
    /// shows that light on these faces too, whatever their depth: asking
    /// cell by cell for them alone would take the short way from most nodes.
    pub(crate) fn covered(&self, x: i32, y: i32, z: i32) -> CellLight {
        let under_the_top = match self {
            NodeLight::Uniform(all) => return *all,
            NodeLight::Fine(fine) => fine.floor + y - fine.bare_top(x, z),
            NodeLight::Coarse(coarse) => {
                let top = coarse.top(x, z);
                coarse.corner[1] + y - top.water.map_or(top.ground, |water| water.max(top.ground))
            }
        };
        // Over the top there is a trunk or something built: in the open.
        let sky = (i32::from(MAX_LIGHT) + under_the_top.min(0)).max(0) as u8;
        CellLight {
            sky,
            parent_sky: sky,
            block: 0,
        }
    }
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
        let [x, z] = [x, z].map(|c| (c + SIZE) as usize);
        let tops = &self.bare[z / Chunk::SIZE * 3 + x / Chunk::SIZE];
        tops.bare_at(x % Chunk::SIZE, z % Chunk::SIZE)
    }

    /// Whether every cell the chunk's faces read is so far under the top of
    /// the bare land in its column that a face rock covers is dark there
    /// ([`NodeLight::covered`]): as many blocks as light has levels.
    fn is_deep_under_the_land(&self) -> bool {
        let highest = self.floor + SIZE + i32::from(MAX_LIGHT);
        (-1..=SIZE).all(|z| (-1..=SIZE).all(|x| highest <= self.bare_top(x, z)))
    }

    fn cell(&self, x: i32, y: i32, z: i32) -> Option<CellLight> {
        if !self.around.passes(x, y, z) {
            return None;
        }
        let sky = self.light.sky.at([x, y, z]);
        let over_the_land = self.floor + y > self.bare_top(x, z);
        Some(CellLight {
            sky,
            parent_sky: if over_the_land { MAX_LIGHT } else { sky },
            block: self.light.block.at([x, y, z]),
        })
    }
}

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
}

impl<'a> Coarse<'a> {
    fn of(around: Around<'a>) -> Self {
        Self {
            w: around.node.extent_chunks(),
            corner: around.node.world_origin(),
            tops: vec![Cell::new(None); (SIDE * SIDE) as usize],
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
        Some(CellLight {
            sky,
            parent_sky: sky,
            block: 0,
        })
    }
}
