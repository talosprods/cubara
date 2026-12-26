//! **A wood**: where its trees stand (`docs/BIOMES.md` §8.1), and what wide cells
//! draw of it where its trees are no longer drawn one by one (§8.3).
//!
//! The ground is divided in squares of [`SQUARE`] blocks, and a square holds one
//! tree or none. One hash of the seed and the square says everything about it, so
//! whoever asks -- a chunk, its neighbour, one block, a coarse level, a far patch
//! -- gets the same tree. Integers only (`ARCHITECTURE.md` Rule 1).

use super::*;
use cubara_voxel::{Crowns, TreeLook, TreePart, CROWN_REACH};
use std::sync::Arc;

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
/// A tree of a wood is a few boxes wherever it is not blocks (§8.3, and the first of the
/// design's levers, which has them from level 1 on); from this level on fewer.
const FEWER_BOXES_FROM: u32 = 2;

/// Whether ground of this cover carries a wood: the land's own, and the lush floor of a
/// canyon. A ledge in a canyon's wall is rock with grass on it, and nothing grows on what
/// lies loose on its floor.
pub(super) fn grows_on(cover: Cover) -> bool {
    matches!(cover, Cover::Land | Cover::Lush)
}

/// The woods of a world (`docs/BIOMES.md` step 1: one forest of oaks over the whole
/// land): how many trees stand, and how they are shaped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wood {
    /// Squares in 1,000 that hold a tree, where the grove is in its middle.
    pub share: u32,
    pub crowns: Arc<Crowns>,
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
        Some(Self {
            share: biome.trees.share,
            crowns: structures.woods()?.clone(),
        })
    }

    /// The tallest trunk, and how far the widest crown reaches: what bounds a tree.
    pub fn largest(&self) -> (i32, i32) {
        (self.crowns.trunks().1, self.crowns.reach())
    }
}

/// The tree of a square before anybody has looked at the ground it stands on.
#[derive(Clone, Copy, Debug)]
pub(super) struct Drawn {
    pub(super) x: i32,
    pub(super) z: i32,
    height: i32,
    look: TreeLook,
}

/// **What the trees of a wood fill** of the columns of a chunk, or of fewer: a bit a
/// block, tree by tree, so that a block asks for one bit and not each of the up to 25
/// crowns that reach the chunk.
#[derive(Clone, Debug)]
pub(crate) struct Canopy {
    /// The first of the columns, and the lowest row.
    min: [i32; 2],
    low: i32,
    rows: Vec<CanopyRow>,
}

/// One row of blocks: per `z` a bit for each `x`.
#[derive(Clone, Copy, Debug, Default)]
struct CanopyRow {
    logs: [u16; Chunk::SIZE],
    leaves: [u16; Chunk::SIZE],
    /// How green each leaf is ([`TreeLook::shade`]): the lower and the upper bit of it.
    shade: [[u16; Chunk::SIZE]; 2],
}

impl CanopyRow {
    /// The two bits of the leaf's shade.
    fn shade(&self, k: usize, i: usize) -> u8 {
        let [lower, upper] = self.shade.map(|bits| (bits[k] >> i & 1) as u8);
        lower | upper << 1
    }
}

impl Canopy {
    /// Where a column's bits stand: its `z` and the bit of its `x`.
    fn place(&self, [x, z]: [i32; 2]) -> (usize, usize) {
        ((z - self.min[1]) as usize, (x - self.min[0]) as usize)
    }

    /// What stands in the block, one of the columns this was made for.
    pub(crate) fn part(&self, [x, y, z]: [i32; 3]) -> Option<TreePart> {
        let row = self.rows.get(usize::try_from(y - self.low).ok()?)?;
        let (k, i) = self.place([x, z]);
        if row.logs[k] >> i & 1 == 1 {
            return Some(TreePart::Trunk);
        }
        (row.leaves[k] >> i & 1 == 1).then_some(TreePart::Canopy)
    }

    /// How green the leaf in the block is, if a leaf of the wood's is there.
    #[cfg(test)]
    pub(crate) fn shade(&self, [x, y, z]: [i32; 3]) -> Option<u8> {
        let row = self.rows.get(usize::try_from(y - self.low).ok()?)?;
        let (k, i) = self.place([x, z]);
        (row.leaves[k] >> i & 1 == 1).then(|| row.shade(k, i))
    }

    /// Every leaf in a shade of its own ([`TreeLook::shade`] over 0) in the chunk of
    /// these columns from `floor` on, by its cell there.
    pub(crate) fn greens(&self, floor: i32, mut each: impl FnMut([usize; 3], u8)) {
        for y in 0..Chunk::SIZE {
            let row = usize::try_from(floor + y as i32 - self.low);
            let Some(row) = row.ok().and_then(|row| self.rows.get(row)) else {
                continue;
            };
            for z in 0..Chunk::SIZE {
                let mut left = (row.shade[0][z] | row.shade[1][z]) & !row.logs[z];
                while left != 0 {
                    let x = left.trailing_zeros() as usize;
                    left &= left - 1;
                    each([x, y, z], row.shade(z, x));
                }
            }
        }
    }

    /// Whether one of its rows is among the chunk's from `floor` on.
    pub(crate) fn reaches(&self, floor: i32) -> bool {
        floor < self.low + self.rows.len() as i32 && self.low < floor + Chunk::SIZE as i32
    }

    /// The highest block of a tree in the column.
    pub(crate) fn top_at(&self, column: [i32; 2]) -> Option<i32> {
        let (k, i) = self.place(column);
        let there = |row: &CanopyRow| (row.logs[k] | row.leaves[k]) >> i & 1 == 1;
        self.rows
            .iter()
            .rposition(there)
            .map(|row| self.low + row as i32)
    }

    /// Per column of a chunk, `x` first, the leaf that closes the roof over what is under
    /// it: the third from the top ([`ROOF`](cubara_voxel::ROOF)); `i32::MIN` where there
    /// are fewer.
    pub(crate) fn roofs(&self) -> [i32; Chunk::SIZE * Chunk::SIZE] {
        const { assert!(cubara_voxel::ROOF == 3) };
        let mut roofs = [i32::MIN; Chunk::SIZE * Chunk::SIZE];
        for z in 0..Chunk::SIZE {
            // Where one leaf has been met on the way down, where two, and where three.
            let mut met = [0u16; 3];
            for (k, row) in self.rows.iter().enumerate().rev() {
                let mut closed = row.leaves[z] & met[1] & !met[2];
                met[2] |= closed;
                met[1] |= row.leaves[z] & met[0];
                met[0] |= row.leaves[z];
                while closed != 0 {
                    roofs[z * Chunk::SIZE + closed.trailing_zeros() as usize] = self.low + k as i32;
                    closed &= closed - 1;
                }
            }
        }
        roofs
    }

    /// Fill in one tree, of the columns before `end`.
    fn add(&mut self, tree: &PlacedTree, crowns: &Crowns, end: [i32; 2]) {
        let (crown, turn) = (crowns.get(tree.look), tree.look.turn);
        let topmost = tree.base + tree.height - 1;
        let [x0, z0] = self.min;
        let mask = (1u64 << (end[0] - x0)) - 1;
        // The crown's bits along x, moved to where its trunk stands.
        let shift = tree.x - CROWN_REACH - x0;
        let moved = |bits: u32| match shift < 0 {
            true => (u64::from(bits) >> -shift & mask) as u16,
            false => (u64::from(bits) << shift & mask) as u16,
        };
        let r = crown.reach();
        let along = z0.max(tree.z - r)..end[1].min(tree.z + r + 1);
        let (lowest, highest) = crown.rows();
        for dy in lowest..=highest {
            let row = &mut self.rows[(topmost + dy - self.low) as usize];
            for z in along.clone() {
                let k = (z - z0) as usize;
                // Where two crowns meet, the leaf is the first one's.
                let new = moved(crown.leaves(turn, dy, z - tree.z)) & !row.leaves[k];
                row.leaves[k] |= new;
                for (bit, shade) in row.shade.iter_mut().enumerate() {
                    shade[k] |= if tree.look.shade >> bit & 1 == 1 {
                        new
                    } else {
                        0
                    };
                }
            }
        }
        let (lowest, highest) = crown.bough_rows();
        for dy in lowest..=highest {
            let row = &mut self.rows[(topmost + dy - self.low) as usize];
            for z in along.clone() {
                row.logs[(z - z0) as usize] |= moved(crown.boughs(turn, dy, z - tree.z));
            }
        }
        // The trunk and its roots, pillar by pillar.
        let wide = 0..crown.width();
        let trunk = wide
            .clone()
            .flat_map(|z| wide.clone().map(move |x| (x, z, tree.height)));
        for (dx, dz, high) in trunk.chain(crown.roots(turn).iter().copied()) {
            let [x, z] = [tree.x + dx, tree.z + dz];
            if !(x0..end[0]).contains(&x) || !(z0..end[1]).contains(&z) {
                continue;
            }
            let (k, i) = self.place([x, z]);
            let foot = (tree.base - self.low) as usize;
            self.rows[foot..foot + high as usize]
                .iter_mut()
                .for_each(|row| row.logs[k] |= 1 << i);
        }
    }
}

/// What a wide cell draws of the wood on it: the blocks `from..=top` are leaves,
/// and under them stand trunks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stand {
    pub top: i32,
    pub from: i32,
}

/// A square as high as its tree: the mean of the crown's own top, down to its lowest
/// leaf.
pub(super) fn stand_of(tree: &PlacedTree, crowns: &Crowns) -> Stand {
    let (crown, topmost) = (crowns.get(tree.look), tree.base + tree.height - 1);
    Stand {
        top: topmost + crown.mean_top(),
        from: topmost + crown.rows().0,
    }
}

/// The shade of green a tree's own draw gives it.
fn shade_of(drawn: u64) -> u8 {
    ((drawn >> 24) % cubara_voxel::LEAF_SHADES as u64) as u8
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
    pub fn wood(&self) -> Option<&Wood> {
        self.wood.as_ref()
    }

    /// Squares in 1,000 with a tree round the column `(x, z)`: the wood's share,
    /// grove counted in. 0 in a world without woods.
    pub(crate) fn wooded(&self, x: i32, z: i32) -> i32 {
        self.wood.as_ref().map_or(0, |wood| {
            (wood.share as i32 * grove(self.seed, x, z) / 1000).min(1000)
        })
    }

    /// Whether a wood stands at the column: thick enough to be one, on ground that
    /// carries trees.
    pub fn is_wooded(&self, x: i32, z: i32) -> bool {
        self.wooded(x, z) >= WOOD_FROM && self.carries_a_wood(&self.column(x, z))
    }

    /// [`wooded`](Self::wooded) of a whole square: asked at its middle.
    fn square_share(&self, [i, j]: [i32; 2]) -> i32 {
        self.wooded(i * SQUARE + SQUARE / 2, j * SQUARE + SQUARE / 2)
    }

    /// Whether a node of `level` draws a tree as the fewer boxes of its two models: from
    /// [`FEWER_BOXES_FROM`] on, in a world of woods.
    pub(crate) fn as_fewer_boxes(&self, level: u32) -> bool {
        level >= FEWER_BOXES_FROM && self.wood.is_some()
    }

    /// Whether the square stands in a wood, where wide cells stand up; outside one a
    /// tree stays a tree at every distance.
    pub(crate) fn in_a_wood(&self, square: [i32; 2]) -> bool {
        self.square_share(square) >= WOOD_FROM
    }

    /// The tree of the square, before anybody has looked at the ground: `None` where
    /// the draw leaves the square empty.
    pub(super) fn drawn_in(&self, [i, j]: [i32; 2]) -> Option<Drawn> {
        let wood = self.wood.as_ref()?;
        let thick = self.square_share([i, j]);
        let h = crate::noise::hash(self.seed ^ 0x300D, i, 0, j);
        if (h % 1000) as i32 >= thick {
            return None;
        }
        // The middle 6 x 6: trunks of two squares are at least 3 apart.
        let inside = |bits: u32| 1 + ((h >> bits) % (SQUARE as u64 - 2)) as i32;
        let own = self.look_drawn([i, j]);
        let look = TreeLook {
            crown: wood.crowns.drawn((own % 1000) as u32, thick as u32),
            turn: (own >> 16 & 3) as u8,
            shade: shade_of(own),
        };
        let (lo, hi) = wood.crowns.get(look).trunk();
        Some(Drawn {
            x: i * SQUARE + inside(16),
            z: j * SQUARE + inside(28),
            height: lo + ((h >> 40) % (hi - lo + 1).max(1) as u64) as i32,
            look,
        })
    }

    /// What the square's tree looks like, by a draw of its own.
    fn look_drawn(&self, [i, j]: [i32; 2]) -> u64 {
        crate::noise::hash(self.seed ^ 0xC407, i, 0, j)
    }

    /// How green the square's tree is, if it holds one ([`TreeLook::shade`]).
    pub(crate) fn shade_in(&self, square: [i32; 2]) -> u8 {
        shade_of(self.look_drawn(square))
    }

    /// The tree on its ground, where that carries one.
    pub(super) fn stood(&self, tree: Drawn) -> Option<PlacedTree> {
        let Drawn { x, z, height, look } = tree;
        Some(PlacedTree {
            x,
            z,
            base: self.carries_a_tree(x, z)? + 1,
            height,
            canopy_radius: self.wood.as_ref()?.crowns.get(look).reach(),
            look,
        })
    }

    /// **The tree of one square**, if it holds one.
    pub(crate) fn tree_in_square(&self, square: [i32; 2]) -> Option<PlacedTree> {
        self.stood(self.drawn_in(square)?)
    }

    /// Whether a block at or under the ground of its column stays the ground's where a
    /// crown of a wood reaches into it: they are wide, and hang against banks. (The
    /// game's own small oaks cut into them, as they always have.)
    pub(super) fn keeps_its_ground(&self, [x, y, z]: [i32; 3]) -> bool {
        y <= self.surface_height(x, z)
    }

    /// This generator over one tile that holds a chunk column and every tree that
    /// reaches into it, each column worked out once; in a world without woods itself,
    /// whose few trees are asked one by one.
    pub(crate) fn for_a_chunk_of_trees(&self, [cx, cz]: [i32; 2]) -> std::borrow::Cow<'_, Self> {
        let Some(wood) = &self.wood else {
            return std::borrow::Cow::Borrowed(self);
        };
        let size = Chunk::SIZE as i32;
        // (Two past the trunk: its neighbour's step, and what a column by a river reads.)
        let r = wood.crowns.reach() + 2;
        let min = [cx * size - r, cz * size - r];
        let max = min.map(|v| v + size - 1 + 2 * r);
        std::borrow::Cow::Owned(self.tiled(min, max).remembering())
    }

    /// The height of the column's ground where a tree of the wood may stand on it: dry
    /// ground that [carries one](grows_on), no cave under it, no step beside it.
    fn carries_a_tree(&self, x: i32, z: i32) -> Option<i32> {
        let own = self.ground_at(x, z);
        let surface = own.surface;
        let level = |dx: i32, dz: i32| (self.surface_height(x + dx, z + dz) - surface).abs() < STEP;
        (!own.sunk
            && !own.in_a_river()
            && own.water.is_none()
            && grows_on(own.cover)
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
        let Some(wood) = &self.wood else { return };
        let widest = wood.crowns.reach();
        let [lo, hi] = [min.map(|v| v - widest), max.map(|v| v + widest)];
        for j in lo[1].div_euclid(SQUARE)..=hi[1].div_euclid(SQUARE) {
            for i in lo[0].div_euclid(SQUARE)..=hi[0].div_euclid(SQUARE) {
                // The draw first: it is a hash, the ground is a hundred times that.
                let reaches = |tree: &Drawn| {
                    let r = wood.crowns.get(tree.look).reach();
                    (min[0] - r..=max[0] + r).contains(&tree.x)
                        && (min[1] - r..=max[1] + r).contains(&tree.z)
                };
                let drawn = self.drawn_in([i, j]).filter(reaches);
                if let Some(tree) = drawn.and_then(|tree| self.stood(tree)) {
                    each(tree);
                }
            }
        }
    }

    /// **How much of the ground lies in the shade of crowns**: of the `n` by `n` cells `w`
    /// blocks wide from the column `min` on, `x` first, how many columns have a roof of
    /// leaves over them ([`ROOF`](cubara_voxel::ROOF)). `None` where no crown reaches.
    pub(crate) fn crowned(&self, min: [i32; 2], w: i32, n: i32) -> Option<Vec<u16>> {
        const { assert!(cubara_voxel::ROOF == 3) };
        /// How far apart in height two leaves of a column are the same to the count: no
        /// two crowns over it are.
        const HIGH: i32 = 64;
        let crowns = &*self.wood.as_ref()?.crowns;
        let side = w * n;
        debug_assert!(side <= 128, "a row of columns is one number");
        // The leaves over each row of columns, height by height: where two crowns run into
        // each other a leaf is one leaf.
        let mut rows = vec![[0u128; HIGH as usize]; side as usize];
        self.trees_reaching(min, min.map(|v| v + side - 1), |tree| {
            let crown = crowns.get(tree.look);
            let shift = tree.x - CROWN_REACH - min[0];
            let (topmost, (low, high)) = (tree.base + tree.height - 1, crown.rows());
            for dz in -crown.reach()..=crown.reach() {
                let row = usize::try_from(tree.z + dz - min[1]);
                let Some(leaves) = row.ok().and_then(|row| rows.get_mut(row)) else {
                    continue;
                };
                for dy in low..=high {
                    let bits = u128::from(crown.leaves(tree.look.turn, dy, dz));
                    leaves[(topmost + dy).rem_euclid(HIGH) as usize] |= match shift < 0 {
                        true => bits >> -shift,
                        false => bits << shift,
                    };
                }
            }
        });
        // The columns with one leaf over them, with two, and with three or more.
        let under_a_roof = |leaves: &[u128; HIGH as usize]| {
            let [_, _, three] = leaves.iter().fold([0; 3], |[one, two, three], leaf| {
                [one | leaf, two | (one & leaf), three | (two & leaf)]
            });
            three
        };
        let roofed: Vec<u128> = rows.iter().map(under_a_roof).collect();
        if roofed.iter().all(|&row| row == 0) {
            return None;
        }
        let cell = |k: i32| {
            let (x, z) = (k % n * w, (k / n * w) as usize);
            let of_a_row = |row: &u128| (row >> x & ((1 << w) - 1)).count_ones() as u16;
            roofed[z..z + w as usize].iter().map(of_a_row).sum()
        };
        Some((0..n * n).map(cell).collect())
    }

    /// What the wood fills of the columns `min..=max`, at most a chunk of them; `None`
    /// where no tree of it reaches them.
    pub(super) fn canopy_over(&self, min: [i32; 2], max: [i32; 2]) -> Option<Canopy> {
        let crowns = &*self.wood.as_ref()?.crowns;
        let mut trees = Vec::new();
        self.trees_reaching(min, max, |tree| trees.push(tree));
        let highest = |t: &PlacedTree| t.base + t.height - 1 + crowns.get(t.look).highest();
        let low = trees.iter().map(|t| t.base).min()?;
        let high = trees.iter().map(highest).max()?;
        let mut canopy = Canopy {
            min,
            low,
            rows: vec![CanopyRow::default(); (high - low + 1) as usize],
        };
        let end = max.map(|v| v + 1);
        trees.iter().for_each(|tree| canopy.add(tree, crowns, end));
        Some(canopy)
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
        let crowns = &*self.wood.as_ref().filter(|_| w >= SQUARE)?.crowns;
        if w > 2 * SQUARE {
            let thick = share();
            let (top, from) = crowns.mean_stand(thick.max(0) as u32);
            return (thick >= STANDS_FROM).then_some(Stand {
                top: ground + top,
                from: ground + from,
            });
        }
        let n = w / SQUARE;
        let (i0, j0) = (x0.div_euclid(SQUARE), z0.div_euclid(SQUARE));
        let (mut count, mut tops, mut lows) = (0, 0, 0);
        for square in (0..n * n).map(|k| [i0 + k % n, j0 + k / n]) {
            if !self.in_a_wood(square) {
                continue;
            }
            if let Some(tree) = self.tree_in_square(square) {
                let Stand { top, from } = stand_of(&tree, crowns);
                (count, tops, lows) = (count + 1, tops + top, lows + from);
            }
        }
        let mean = |sum: i32| div_round_half_even(i64::from(sum), i64::from(count)) as i32;
        (count >= n).then(|| Stand {
            top: mean(tops).max(ground + 1),
            from: mean(lows),
        })
    }
}
