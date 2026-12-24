//! Caves: the 3D noise field subtracted from the height field (§8.3), and in a world
//! made with them the galleries along the cracks in the rock ([`cracks`],
//! `docs/CAVES.md`), which are to take its place.

use std::sync::Arc;

use super::cracks::{Carved, Cracks, Network, Reach, READS, STOREY, STOREY_BASE, WHOLE};
use super::map::maps::VALLEY_SQUARE;
use super::sinkholes::Sunk;
use super::*;
use crate::keep::Keep;

#[cfg(test)]
mod tests;

// Cave shape. `CAVE_FREQ` sets tunnel scale; `CAVE_THRESHOLD` sets how much
// of the noise field's ~[-1,1] range counts as "inside a tunnel" -- higher
// means rarer, narrower caves. `CAVE_SEED_MIX` keeps cave noise from being
// the exact same pattern as terrain noise reused at a different frequency.
pub(super) const CAVE_FREQ: f32 = 0.045;

pub(super) const CAVE_OCTAVES: u32 = 1;

pub(super) const CAVE_LACUNARITY: f32 = 2.0;

pub(super) const CAVE_GAIN: f32 = 0.5;

pub(super) const CAVE_THRESHOLD: f32 = 0.6;

/// How far below the surface caves reach in a coarse node -- one farther
/// away than the finest detail ring. Nearby, caves are carved at every depth;
/// far off, only where they could be seen from above: the mouth and the start
/// of the passage, from a mountain or in flight. The rest of a distant cave
/// network is rock until the player comes close, where it has always been
/// hidden anyway, and it was most of what caves at every level cost to draw
/// (the owner: "in de verte niet super gedetailleerd en tot heel diep").
pub(super) const DISTANT_CAVE_DEPTH: i32 = 24;

/// Large enough to flip `density` negative regardless of how far below the
/// surface a cell is -- `density`'s terrain term never approaches this
/// magnitude within any loaded region.
pub(super) const CAVE_CARVE_AMOUNT: f32 = 1_000_000.0;

pub(super) const CAVE_SEED_MIX: u64 = 0xD6E8_FEB8_6659_FD93;

/// **The roof**: a block along a crack is cave only so many blocks under the surface
/// of its own column (#535 decision 1), so no cave opens in the ground. Under a sea,
/// a lake or a river the surface is the bed.
pub(super) const CAVE_ROOF: i32 = 8;

/// The least rock over a passage in a canyon's bare wall: where it would have less it
/// has none, and it lies open to the sky. So a passage comes out of the wall as high
/// as it is. Such a wall climbs three or four blocks a column: under a roof of eight a
/// gallery stops short of the air all along it, and one of a block or two leaves slits,
/// or single blocks that hang in the air. PROVISIONAL (`docs/CAVES.md` §4.6).
pub(super) const BARE_ROOF: i32 = 2;

/// The valley's level on the land of the picture tests, which has no maps to read it
/// from: the height that land swings round.
#[cfg(feature = "test-land")]
const TEST_LAND_VALLEY: i32 = 24;

/// The box of blocks whose pieces are kept for a block asked alone. One storey high,
/// from its floor: two storeys reach into it, its own and the one above.
const LONE_BOX: [i32; 3] = [64, STOREY, 64];

/// How many of those boxes are kept: the four round each of four players, on one
/// storey, as [`LONE_SQUARES`]. *Chosen.*
const LONE_BOXES: usize = 16;

/// **The caves along the cracks**, for a world that has them
/// ([`WorldGen::with_cracks`]), and what questions about them keep.
#[derive(Clone)]
pub(super) struct CrackCaves {
    pub(super) net: Network,
    /// The pieces round the blocks that were asked alone last, by the box they lie
    /// in. A speed, never a result.
    lone: Arc<Keep<[i32; 3], Cracks>>,
    /// Set on the generator of a job ([`WorldGen::over_caves`]): its blocks, all
    /// worked out at once.
    job: Option<Arc<Carved>>,
    /// Where the land has sunk into one.
    pub(super) sunk: Sunk,
}

impl std::fmt::Debug for CrackCaves {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CrackCaves({:?})", self.net)
    }
}

impl CrackCaves {
    /// Those of the world over these maps.
    pub(super) fn over(maps: &map::maps::Maps) -> Self {
        Self {
            net: Network::new(maps.seed()),
            lone: Arc::new(Keep::new(LONE_BOXES)),
            job: None,
            sunk: Sunk::new(),
        }
    }
}

impl WorldGen {
    /// This world **with the caves along the cracks** (`docs/CAVES.md`) in place of
    /// those of the noise: the same land with other holes in it. It makes its maps
    /// anew, so it is called where a world is made. Off in the game until that
    /// design's step 5.
    pub fn with_cracks(mut self) -> Self {
        self.maps = self.maps.with_cracks();
        self.cracks = Some(CrackCaves::over(&self.maps));
        self
    }

    /// **Whether a block of the ground is cave**, by the column it stands in: the one
    /// rule for what is hollow. A block of the noise's caves, or one along a crack
    /// with the roof over it, or in a canyon's bare wall, where a passage opens.
    pub(super) fn is_cave(&self, [x, y, z]: [i32; 3], own: Ground) -> bool {
        let Some(cracks) = &self.cracks else {
            return self.cave_at(x, y, z);
        };
        if y <= own.surface - CAVE_ROOF {
            return self.is_cracked(cracks, [x, y, z]);
        }
        // Under water a wall keeps the roof: a bed is whole. (And the ground of a wide
        // far quad is not the blocks', so its walls are.)
        let opens = own.cover == Cover::Bare && own.water.is_none() && self.lod.is_none();
        // The block itself, or what lies right under too thin a roof.
        let lowest = y.min(own.surface - BARE_ROOF + 1);
        opens && (lowest..=y).any(|y| self.is_cracked(cracks, [x, y, z]))
    }

    /// Whether a block lies in a piece of the cracks: from the job's blocks, or from
    /// the pieces round it.
    fn is_cracked(&self, cracks: &CrackCaves, block @ [x, y, z]: [i32; 3]) -> bool {
        if let Some(is_hollow) = cracks.job.as_ref().and_then(|job| job.holds(block)) {
            return is_hollow;
        }
        let first = [0, STOREY_BASE, 0];
        let key = [0, 1, 2].map(|a| (block[a] - first[a]).div_euclid(LONE_BOX[a]));
        let (pieces, _) = cracks.lone.get(key, || {
            let min = [0, 1, 2].map(|a| first[a] + key[a] * LONE_BOX[a]);
            let max = [0, 1, 2].map(|a| min[a] + LONE_BOX[a] - 1);
            self.cracks_over(cracks, min, max)
        });
        pieces.shape(x, y, z, &|| rock_number(block))
    }

    /// The pieces of the cracks that reach a box of blocks, those of the sinkholes
    /// among them.
    pub(super) fn cracks_over(&self, cracks: &CrackCaves, min: [i32; 3], max: [i32; 3]) -> Cracks {
        let pieces = cracks
            .net
            .over(&|square| self.valley_level(square), min, max);
        let holes = self.sinkholes([min[0], min[2]], [max[0], max[2]]);
        pieces.with_sinkholes(&holes, min, max)
    }

    /// The valley's level of a square of the land, which the caves go by.
    pub(super) fn valley_level(&self, square: [i32; 2]) -> i32 {
        #[cfg(feature = "test-land")]
        if self.test_land {
            return TEST_LAND_VALLEY;
        }
        self.maps.valley_level(square)
    }

    /// This generator with the caves of a box of up to 64 rows of blocks worked out at
    /// once, for a job that asks for all of them: a chunk, or a node and the blocks
    /// round it. What it has already is used again where it covers the box. A block
    /// outside is answered as ever, so the box is a speed and never a result.
    pub(crate) fn over_caves(mut self, min: [i32; 3], max: [i32; 3]) -> Self {
        let Some(cracks) = &self.cracks else {
            return self;
        };
        let has = |job: &Arc<Carved>| [min, max].iter().all(|&b| job.holds(b).is_some());
        if cracks.job.as_ref().is_some_and(has) {
            return self;
        }
        let carved = self
            .cracks_over(cracks, min, max)
            .carve(Reach { min, max }, &rock_number);
        self.cracks = Some(CrackCaves {
            job: Some(Arc::new(carved)),
            ..cracks.clone()
        });
        self
    }
}

/// The first and the last square of the land whose valley the caves of a job over
/// `[min, max]` may go by: a block that it asks alone has all of its box asked.
pub(super) fn valleys_round(min: [i32; 2], max: [i32; 2]) -> [[i32; 2]; 2] {
    let square = |v: i32| v.div_euclid(VALLEY_SQUARE);
    let round = READS + LONE_BOX[0];
    [
        min.map(|v| square(v - round)),
        max.map(|v| square(v + round)),
    ]
}

/// How much of a cave the rock of a block leaves ([`cracks::WHOLE`] to 0,
/// `docs/CAVES.md` §4.5). All of it, until that design's step 7 gives every kind of
/// rock its number.
fn rock_number(_block: [i32; 3]) -> u8 {
    WHOLE
}

impl WorldGen {
    /// Whether the block at `(x, y, z)` is cave: where the cave noise
    /// crosses the threshold. **A block, and only a block**: a coarse cell is
    /// cave where every block of ground in it is
    /// ([`row_is_cave`](Self::row_is_cave)), which asks this of each.
    pub(super) fn cave_at(&self, x: i32, y: i32, z: i32) -> bool {
        fbm3(
            self.seed ^ CAVE_SEED_MIX,
            x as f32 * CAVE_FREQ,
            y as f32 * CAVE_FREQ,
            z as f32 * CAVE_FREQ,
            CAVE_OCTAVES,
            CAVE_LACUNARITY,
            CAVE_GAIN,
        ) > CAVE_THRESHOLD
    }
}

impl WorldGen {
    /// Whether a cave has carved away the row of `v` blocks from `y` of a
    /// coarse cell whose top is `top` and whose highest column is `peak`:
    /// `columns` its level-0 columns as `(x, z, top)`, each one's top what
    /// the sky sees of it ([`column_top`](Self::column_top)).
    ///
    /// **Only where every block of ground in the row is cave at level 0**:
    /// every block of the cell's columns in these rows that is at or under
    /// its own column's top (and at or under the cell's top, above which
    /// the row is not drawn). One block of rock among them and the cell
    /// stays whole. (The air of a pit above its floor is not ground: the
    /// cell's top has sunk for it already, [`cell_top`](Self::cell_top).)
    ///
    /// **So caves nest, and a pit only ever opens on approach.** A finer
    /// cell inside this one covers some of the same blocks; if all of this
    /// cell's are cave, so are all of its, and level 0 is the blocks
    /// themselves. Whatever a level draws carved, every finer level draws
    /// open there too (`coarse_caves_nest`,
    /// `crates/render/tests/lod_consistency`). A cave narrower than a cell
    /// is detail: it shows when the level that can hold it is drawn.
    ///
    /// Until #423's second round a cell of rows one block tall was cave
    /// where the noise at its corner block was, and a level-3 cell where
    /// most of eight samples near its middle were: a cell-wide pit could
    /// open at level 3 over ground every finer level drew whole (up to 267
    /// columns of a 64-block footprint, 8 x 8 blocks at a time and up to 12
    /// deep), and close again as the player came nearer.
    ///
    /// **Only within [`DISTANT_CAVE_DEPTH`] of the highest column**: a row
    /// whose lowest block is deeper than that below `peak` is rock. Measured
    /// from the highest covered column and the row's lowest block so that
    /// this nests as well -- a finer cell's highest column is no higher and
    /// its row no lower.
    ///
    /// The first block of rock ends the count, and nearly every cell has
    /// one at the first block asked: one noise sample a cell, as a cave
    /// sample has always cost.
    ///
    /// **Necessary, not enough**: a row this finds cave is drawn as cave only
    /// where no level opens it through ground level 0 draws
    /// ([`cave_opens_only_where_level_0_does`](Self::cave_opens_only_where_level_0_does)).
    ///
    /// None in a world with the caves along the cracks (`docs/CAVES.md` §8.6): where
    /// one stands open to the sky, the tops of its columns say so. The rest lies under
    /// a roof, where no one sees it from afar, and is drawn at level 0 alone.
    pub(super) fn row_is_cave(
        &self,
        columns: impl Iterator<Item = (i32, i32, i32)>,
        peak: i32,
        top: i32,
        y: i32,
        v: i32,
    ) -> bool {
        if self.cracks.is_some() || y <= peak - DISTANT_CAVE_DEPTH {
            return false;
        }
        let last = (y + v - 1).min(top);
        let mut ground = false;
        for (x, z, column_top) in columns {
            for row in y..=last.min(column_top) {
                if !self.cave_at(x, row, z) {
                    return false;
                }
                ground = true;
            }
        }
        // No ground in the row at all is not a cave: the row is above the
        // top, and never asked.
        ground
    }
}

impl WorldGen {
    /// Whether the cave [`row_is_cave`](Self::row_is_cave) has found in the
    /// block rows `rows` (`y` to `y + v - 1`) of the coarse cell `w` blocks
    /// wide at `(x0, z0)` (`cell`), its top at `top`, is drawn: **only where
    /// no level opens it through ground that level 0 draws**
    /// (`docs/PHASE3_ARCHITECTURE.md` §9.12). `column_top` is a level-0
    /// column's top ([`column_top`](Self::column_top)) and `cell_top` a
    /// cell's ([`cell_top`](Self::cell_top)), over the same ground.
    ///
    /// **Why.** At level 0 a cave under the ground is hidden by the ground
    /// around it and over it. A coarse level draws that ground lower wherever
    /// a cell's mean stands under some of its columns -- by design (§9.3) --
    /// and where that ground is what hid a cave, the cave is open to the sky:
    /// the owner's floating block, a level-2 cell at (5460, 3068) whose rows
    /// 135 and 136 are cave, seen past the cell in front of it standing at
    /// its mean, 134, where level 0's columns stand at 136 to 138 and close
    /// the cave. The sky showed through it from 346 blocks away, and it
    /// closed at 288. The cave itself was right -- every block of it is cave
    /// at level 0 -- and what opened it was a top.
    ///
    /// So a cell that may be drawn around the cave must not **unroof** it: a
    /// cell drawn under one of its rows (its top under the row, so it leaves
    /// the row open to the sky) while one of its columns stands at or over
    /// the row (so at level 0 the sky does not see the row there: ground, or
    /// a roof over a cave, is in the way). Asked of:
    ///
    /// - **the cells beside it**, in each of its block rows: of every level
    ///   from 1 to this one, the cells that touch each side, and where the
    ///   side is the node's edge the cell one level coarser (rings are one
    ///   level apart; past the coarsest voxel level the far terrain's quads at
    ///   the join are that level's cells, §9.3);
    /// - **the finer cells inside it**, in the row over its highest (which
    ///   covers its rows: see below) -- the levels that may be drawn here as
    ///   the player comes nearer, whose tops do not nest;
    /// - **the cells over it**, in the row over its highest: the cell itself
    ///   (so the row that holds the cell's top is never cave: the cell's top
    ///   is where the ground is) and, where that row is the next node's, the
    ///   cell one level coarser.
    ///
    /// Otherwise the row stays rock, as a cave too narrow for the cell does:
    /// it shows when a level that keeps it closed where level 0 does is
    /// drawn.
    ///
    /// **It nests, so caves still do** (`coarse_caves_nest`): a finer cell in
    /// this one passes the same test in the same row. Its own ground is part
    /// of this cell's; the cells beside it, inside it and over it are among
    /// those this cell asked about (inside it, beside it, over it), or are
    /// this cell itself, which stands at or over every row it carves. Asking
    /// only what the cell's own level draws beside it would close the
    /// owner's gap and not nest: tops do not nest, and a finer cell beside a
    /// cave can stand lower than the coarser one that hid it.
    ///
    /// Asked only of a row [`row_is_cave`](Self::row_is_cave) has found cave,
    /// which few rows are; a cell's top first, its columns only where the
    /// top is under the row.
    pub(super) fn cave_opens_only_where_level_0_does(
        column_top: &dyn Fn(i32, i32) -> i32,
        cell_top: &dyn Fn(i32, i32, i32) -> i32,
        cell: [i32; 3],
        top: i32,
        rows: (i32, i32),
    ) -> bool {
        let [x0, z0, w] = cell;
        let (y, v) = rows;
        let level = w.trailing_zeros();
        // A node is 16 cells wide and deep, and 16 cells' widths tall.
        let (cells, node) = (Chunk::SIZE as i32, Chunk::SIZE as i32 * w);
        // Where a cell one level coarser may be drawn beside or over this
        // one; past the coarsest voxel level it is the far terrain, whose
        // quads at the join are this level's cells.
        let coarser = level < crate::far::FINEST_LEVEL;
        let highest = (y + v - 1).min(top);
        // The cell `cw` wide at `(cx, cz)` leaves row `r` open to the sky
        // where level 0 has ground at or over it.
        let unroofs = |cx: i32, cz: i32, cw: i32, r: i32| {
            cell_top(cx, cz, cw) < r
                && (0..cw * cw).any(|k| column_top(cx + k % cw, cz + k / cw) >= r)
        };
        // The cells of every level finer than this one inside it.
        let inside = |r: i32| {
            (1..level).any(|k| {
                let cw = 1 << k;
                let per = w / cw;
                (0..per * per).any(|q| unroofs(x0 + q % per * cw, z0 + q / per * cw, cw, r))
            })
        };
        let (i, j) = (
            x0.div_euclid(w).rem_euclid(cells),
            z0.div_euclid(w).rem_euclid(cells),
        );
        for r in y..=highest {
            for [dx, dz] in GROUND_DIRECTIONS {
                // The columns just across this side, and whether it is the
                // node's.
                let across = |t: i32| match (dx, dz) {
                    (1, _) => (x0 + w, z0 + t),
                    (-1, _) => (x0 - 1, z0 + t),
                    (_, 1) => (x0 + t, z0 + w),
                    _ => (x0 + t, z0 - 1),
                };
                let edge = match (dx, dz) {
                    (1, _) => i == cells - 1,
                    (-1, _) => i == 0,
                    (_, 1) => j == cells - 1,
                    _ => j == 0,
                };
                let last = if edge && coarser { level + 1 } else { level };
                for k in 1..=last {
                    let cw = 1 << k;
                    for t in (0..w).step_by(cw.min(w) as usize) {
                        let (x, z) = across(t);
                        if unroofs(x.div_euclid(cw) * cw, z.div_euclid(cw) * cw, cw, r) {
                            return false;
                        }
                    }
                }
            }
        }
        // The finer cells inside it are asked in the row over its highest
        // alone: one that unroofs a row of the cave unroofs that row too. A
        // column of this cell that reaches a cave row is cave there, and a
        // column's top is never cave, so it stands over the row -- over
        // every cave row above it in turn, and over the highest.
        let over = highest + 1;
        if inside(over) || unroofs(x0, z0, w, over) {
            return false;
        }
        if over.rem_euclid(node) == 0 && coarser {
            let pw = 2 * w;
            if unroofs(x0.div_euclid(pw) * pw, z0.div_euclid(pw) * pw, pw, over) {
                return false;
            }
        }
        true
    }
}
