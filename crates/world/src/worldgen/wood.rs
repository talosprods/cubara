//! **A wood**: where its trees stand (`docs/BIOMES.md` §8.1), and what wide cells
//! draw of it where its trees are no longer drawn one by one (§8.3).
//!
//! The ground is divided in squares of [`SQUARE`] blocks, and a square holds one
//! tree or none. One hash of the seed and the square says everything about it, so
//! whoever asks -- a chunk, its neighbour, one block, a coarse level, a far patch
//! -- gets the same tree. Integers only (`ARCHITECTURE.md` Rule 1).

use super::*;
use cubara_voxel::Crown;

/// The side of the square that holds one tree or none, in blocks: a cell of level 3.
pub const SQUARE: i32 = 8;

/// From this share of squares with a tree, in 1,000, a place is a wood (§8.3).
const WOOD_FROM: i32 = 200;
/// From this share a quad wider than two squares stands up as a wood does.
const STANDS_FROM: i32 = 300;
/// The two waves of the grove, in blocks, and how much each counts.
const WAVES: [(i32, i64); 2] = [(256, 3), (64, 2)];
/// How much steeper than the waves' own sum the grove runs, in tenths: without it
/// the sum stays near its middle, and a forest has no clearings. PROVISIONAL.
const STEEPER: i64 = 21;
/// The ground a tree stands on steps less than this to every side (#359).
const STEP: i32 = 2;
/// From this level on a wood's tree is three boxes and not its model (§8.3). Level 1
/// is the first of the design's levers.
const BOXES_FROM: u32 = 2;

/// The woods of a world (`docs/BIOMES.md` step 1: one forest of oaks over the whole
/// land): how many trees stand, and how they are shaped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wood {
    /// Squares in 1,000 that hold a tree, where the grove is in its middle.
    pub share: u32,
    /// The trunk's height, least and most.
    pub height: (i32, i32),
    pub crown: Crown,
}

impl Wood {
    /// One giant forest of oaks: as many trees as that biome has, each as the
    /// structures of a world of woods have it
    /// ([`StructureRegistry::in_a_wood`](cubara_voxel::StructureRegistry::in_a_wood)).
    /// `None` where either is missing.
    pub fn giant_forest(
        biomes: &cubara_voxel::BiomeRegistry,
        structures: &cubara_voxel::StructureRegistry,
    ) -> Option<Self> {
        let biome = biomes
            .all()
            .iter()
            .find(|b| b.name == "cubara:giant_forest")?;
        let oak = structures
            .get("cubara:oak")
            .filter(|_| structures.has_woods())?;
        Some(Self {
            share: biome.trees.share,
            height: oak.trunk.height,
            crown: oak.canopy.crown(),
        })
    }
}

/// What a wide cell draws of the wood on it: the blocks `from..=top` are leaves,
/// and under them stand trunks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stand {
    pub top: i32,
    pub from: i32,
}

/// A slow noise from 0 to 2,000, 1,000 in its middle: how thickly a place is
/// wooded, against the wood's own share.
pub(crate) fn grove(seed: u64, x: i32, z: i32) -> i32 {
    let mut sum = 0i64;
    let mut parts = 0i64;
    for (n, counts) in WAVES {
        let (i, j) = (x.div_euclid(n), z.div_euclid(n));
        let node = |a: i32, b: i32| {
            (crate::noise::hash(seed ^ 0x6_0E5 ^ n as u64, i + a, 0, j + b) % 2001) as i64
        };
        // Smooth from node to node, so that no clearing has the lattice's corners.
        let n = i64::from(n);
        let ease = |t: i32| {
            let t = i64::from(t);
            t * t * (3 * n - 2 * t) / (n * n)
        };
        let (u, v) = (ease(x.rem_euclid(n as i32)), ease(z.rem_euclid(n as i32)));
        let near = node(0, 0) * (n - u) + node(1, 0) * u;
        let far = node(0, 1) * (n - u) + node(1, 1) * u;
        sum += counts * (near * (n - v) + far * v) / (n * n);
        parts += counts;
    }
    (1000 + (sum / parts - 1000) * STEEPER / 10).clamp(0, 2000) as i32
}

impl WorldGen {
    /// The woods of this world; `None` in the game, until the biomes go on.
    pub fn wood(&self) -> Option<Wood> {
        self.wood
    }

    /// Squares in 1,000 with a tree round the column `(x, z)`: the wood's share,
    /// grove counted in. 0 in a world without woods.
    pub(crate) fn wooded(&self, x: i32, z: i32) -> i32 {
        self.wood.map_or(0, |wood| {
            (wood.share as i32 * grove(self.seed, x, z) / 1000).min(1000)
        })
    }

    /// Whether a wood stands at the column: thick enough to be one, on ground that
    /// carries trees.
    pub fn is_wooded(&self, x: i32, z: i32) -> bool {
        self.wooded(x, z) >= WOOD_FROM && self.wears_its_surface(&self.column(x, z))
    }

    /// [`wooded`](Self::wooded) of a whole square: asked at its middle.
    fn square_share(&self, [i, j]: [i32; 2]) -> i32 {
        self.wooded(i * SQUARE + SQUARE / 2, j * SQUARE + SQUARE / 2)
    }

    /// Whether a node of `level` draws the tree as three boxes: one of a wood's, from
    /// [`BOXES_FROM`] on. Outside a wood a tree keeps its model.
    pub(crate) fn as_boxes(&self, level: u32, site: &TreeSite) -> bool {
        level >= BOXES_FROM && self.stands_in_a_wood([site.x, site.z])
    }

    /// Whether the square stands in a wood, where wide cells stand up; outside one a
    /// tree stays a tree at every distance.
    pub(crate) fn in_a_wood(&self, square: [i32; 2]) -> bool {
        self.square_share(square) >= WOOD_FROM
    }

    /// Where the trunk of the square would stand and how tall it is, before anybody
    /// has looked at the ground: `None` where the draw leaves the square empty.
    pub(super) fn drawn_in(&self, [i, j]: [i32; 2]) -> Option<(i32, i32, i32)> {
        let wood = self.wood?;
        let h = crate::noise::hash(self.seed ^ 0x300D, i, 0, j);
        if (h % 1000) as i32 >= self.square_share([i, j]) {
            return None;
        }
        // The middle 6 x 6: trunks of two squares are at least 3 apart.
        let inside = |bits: u32| 1 + ((h >> bits) % (SQUARE as u64 - 2)) as i32;
        let (lo, hi) = wood.height;
        let height = lo + ((h >> 40) % (hi - lo + 1).max(1) as u64) as i32;
        Some((i * SQUARE + inside(16), j * SQUARE + inside(28), height))
    }

    /// **The tree of one square**, if it holds one.
    pub(crate) fn tree_in_square(&self, square: [i32; 2]) -> Option<PlacedTree> {
        let (x, z, height) = self.drawn_in(square)?;
        let base = self.carries_a_tree(x, z)? + 1;
        let crown = self.wood?.crown;
        Some(PlacedTree {
            x,
            z,
            base,
            height,
            crown,
        })
    }

    /// Whether a block at or under the ground of its column stays the ground's where a
    /// crown reaches into it: a wood's crowns are wide, and hang against banks. (The
    /// game's own small oaks cut into them, as they always have.)
    pub(super) fn keeps_its_ground(&self, [x, y, z]: [i32; 3]) -> bool {
        self.wood.is_some() && y <= self.surface_height(x, z)
    }

    /// This generator over one tile that holds a chunk column and every tree that
    /// reaches into it, each column worked out once; in a world without woods itself,
    /// whose few trees are asked one by one.
    pub(crate) fn for_a_chunk_of_trees(&self, [cx, cz]: [i32; 2]) -> std::borrow::Cow<'_, Self> {
        let Some(wood) = self.wood else {
            return std::borrow::Cow::Borrowed(self);
        };
        let size = Chunk::SIZE as i32;
        // (Two past the trunk: its neighbour's step, and what a column by a river reads.)
        let r = wood.crown.radius + 2;
        let min = [cx * size - r, cz * size - r];
        let max = min.map(|v| v + size - 1 + 2 * r);
        std::borrow::Cow::Owned(self.tiled(min, max).remembering())
    }

    /// The height of the column's ground where a tree of the wood may stand on it: dry
    /// ground that wears its surface block, no cave under it, no step beside it.
    fn carries_a_tree(&self, x: i32, z: i32) -> Option<i32> {
        let own = self.ground_at(x, z);
        let surface = own.surface;
        let level = |dx: i32, dz: i32| (self.surface_height(x + dx, z + dz) - surface).abs() < STEP;
        (!own.sunk
            && !own.in_a_river()
            && own.water.is_none()
            && self.layer_at(surface, own.cover, false, surface) == GroundLayer::Surface
            && level(1, 0)
            && level(-1, 0)
            && level(0, 1)
            && level(0, -1)
            && self.solid_on(x, surface, z, surface))
        .then_some(surface)
    }

    /// Every tree of the wood with a block over the columns `min..=max`, in the
    /// order of the squares.
    pub(super) fn trees_reaching(
        &self,
        min: [i32; 2],
        max: [i32; 2],
        mut each: impl FnMut(PlacedTree),
    ) {
        let Some(wood) = self.wood else { return };
        let r = wood.crown.radius;
        let [lo, hi] = [min.map(|v| v - r), max.map(|v| v + r)];
        for j in lo[1].div_euclid(SQUARE)..=hi[1].div_euclid(SQUARE) {
            for i in lo[0].div_euclid(SQUARE)..=hi[0].div_euclid(SQUARE) {
                // The draw first: it is a hash, the ground is a hundred times that.
                let reaches = self.drawn_in([i, j]).is_some_and(|(x, z, _)| {
                    (lo[0]..=hi[0]).contains(&x) && (lo[1]..=hi[1]).contains(&z)
                });
                if let Some(tree) = reaches.then(|| self.tree_in_square([i, j])).flatten() {
                    each(tree);
                }
            }
        }
    }

    /// **What the cell `w` blocks wide at `(x0, z0)` draws of the wood on it**, its
    /// ground's top block at `ground` (§8.3). `None` for a cell narrower than a
    /// square: there the trees themselves are drawn.
    ///
    /// A square stands as high as its tree. Two squares wide, a cell stands at the
    /// mean of its trees where two or more of its four hold one. Wider it goes by
    /// `share`, how thickly it is wooded, and not by the draws: one cell in eight would
    /// drop to the ground by chance.
    pub(crate) fn stand_over(
        &self,
        [x0, z0]: [i32; 2],
        w: i32,
        ground: i32,
        share: impl FnOnce() -> i32,
    ) -> Option<Stand> {
        let wood = self.wood.filter(|_| w >= SQUARE)?;
        let mean = |sum: i32, n: i32| div_round_half_even(i64::from(sum), i64::from(n)) as i32;
        let (top, height) = if w <= 2 * SQUARE {
            let n = w / SQUARE;
            let (i0, j0) = (x0.div_euclid(SQUARE), z0.div_euclid(SQUARE));
            let (mut count, mut tops, mut heights) = (0, 0, 0);
            for (i, j) in (0..n * n).map(|k| (i0 + k % n, j0 + k / n)) {
                if !self.in_a_wood([i, j]) {
                    continue;
                }
                if let Some(tree) = self.tree_in_square([i, j]) {
                    count += 1;
                    tops += tree.top();
                    heights += tree.height;
                }
            }
            if count < n {
                return None;
            }
            (mean(tops, count).max(ground + 1), mean(heights, count))
        } else {
            if share() < STANDS_FROM {
                return None;
            }
            let height = (wood.height.0 + wood.height.1) / 2;
            (ground + 1 + height, height)
        };
        Some(Stand {
            top,
            from: top - height + wood.crown.lowest(height),
        })
    }
}
