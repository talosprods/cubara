//! Daylight on the coarse levels (`docs/LIGHT.md` §5.4): a formula over the
//! tops the cells draw, where level 0 has a solve
//! ([`light`](crate::light)).
//!
//! A coarse cell is `w` blocks wide and is drawn block row by block row. Over
//! its ground it has the sky's own light, or what the water lets through, and
//! most faces of a node look out on such a cell. Only what is open *under* a
//! drawn top -- a cave and its mouth, an overhang -- looks round itself for a
//! way out. No lamps: the coarse levels do not know what somebody built.

use cubara_voxel::MAX_LIGHT;

use crate::worldgen::CellGround;

const MOST: i32 = MAX_LIGHT as i32;

/// Where daylight falls to in a coarse cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellTop {
    /// The top block it draws.
    pub ground: i32,
    /// The top block of its land: lower, where a wood stands up on it.
    pub land: i32,
    /// The highest block of its water, wherever its ground is.
    pub water: Option<i32>,
}

impl From<&CellGround> for CellTop {
    fn from(cell: &CellGround) -> Self {
        Self {
            ground: cell.top,
            land: cell.ground,
            water: cell.water_top,
        }
    }
}

impl CellTop {
    /// Daylight at the block row `y` over this cell's ground: all of it in the
    /// open, and a level less for each block of water it has come through. What
    /// the solver says of open water too, so a bed is as bright from afar as
    /// from near. None at the ground's top and under it.
    pub fn fall(self, y: i32) -> u8 {
        if y <= self.ground {
            return 0;
        }
        (MOST - self.under(y)).max(0) as u8
    }

    /// The highest block of the cell: what it draws, or its water.
    fn highest(self) -> i32 {
        self.water.map_or(self.ground, |w| w.max(self.ground))
    }

    /// The highest block of its bare land, or its water: without the wood on it.
    pub(crate) fn bare(self) -> i32 {
        self.water.map_or(self.land, |w| w.max(self.land))
    }

    /// How many blocks the row `y` is under the open air over this cell.
    fn under(self, y: i32) -> i32 {
        (self.highest() + 1 - y).max(0)
    }
}

/// Daylight in an open coarse cell at the block row `y`. The cells are `w`
/// blocks wide; `top` is that of the cell so many cells along x and z from this
/// one, and `open` whether this one is open at a row over `y`.
///
/// Over the cell's own ground that is [`CellTop::fall`], and no other cell is
/// asked for. Under it, light finds the way that costs it least: up in the cell
/// itself, as far as that is open, and from there straight to a cell whose
/// ground is lower. It loses a level a block, as in the solver, but does not
/// see what stands in the way beside it: **a guess at a solve**, too bright
/// behind a rock and too dark where a way out bends down.
pub fn coarse_sky(
    w: i32,
    y: i32,
    top: impl Fn([i32; 2]) -> CellTop,
    open: impl Fn(i32) -> bool,
) -> u8 {
    let own = top([0, 0]);
    if y > own.ground {
        return own.fall(y);
    }
    let up = (1..MOST).take_while(|&k| open(y + k)).count() as i32;
    let far = (MOST - 1) / w;
    let mut light = 0;
    for z in -far..=far {
        let wide = far - z.abs();
        for x in -wide..=wide {
            let cell = top([x, z]);
            // Out over that cell's ground: in its water or in the open, and it
            // makes no difference how much of the climb is in which.
            let climb = cell.ground + 1 - y;
            if climb <= up {
                light = light.max(MOST - cell.under(y) - w * (x.abs() + z.abs()));
            }
        }
    }
    light as u8
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;

    use cubara_voxel::{BlockId, NodeChunk};

    use super::*;
    use crate::node::NodeKey;
    use crate::worldgen::tests::{ground_corners, tree_blocks};
    use crate::worldgen::{places, TerrainBlocks};
    use crate::{World, WorldSnapshot};

    /// A deterministic stream of numbers (splitmix64).
    struct Rng(u64);

    impl Rng {
        /// `lo` to `hi`, without `hi`.
        fn within(&mut self, lo: i32, hi: i32) -> i32 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            lo + ((z ^ (z >> 31)) % (hi - lo) as u64) as i32
        }
    }

    /// The formula is what the design writes down in three lines, `side` and the
    /// climb worked out one by one. And over its own ground a cell asks for no
    /// other: that is what most faces look out on.
    #[test]
    fn the_formula_is_its_three_lines() {
        let mut rng = Rng(1);
        let mut found = [0usize; 16];
        for case in 0..20_000 {
            let w = [2, 4, 8][case % 3];
            let mut tops = BTreeMap::new();
            for z in -7..=7 {
                for x in -7..=7 {
                    let ground = rng.within(-12, 20);
                    let top = CellTop {
                        ground,
                        land: ground,
                        water: (rng.within(0, 3) == 0).then(|| rng.within(-10, 20)),
                    };
                    tops.insert([x, z], top);
                }
            }
            let top = |[x, z]: [i32; 2]| tops[&[x, z]];
            let shut = rng.within(1, 18);
            let open = |y: i32| y < shut;

            let fall = |cell: CellTop, y: i32| {
                let water = cell.water.unwrap_or(cell.ground);
                match y {
                    _ if y <= cell.ground => 0,
                    _ if y > water => 15,
                    _ => (14 - (water - y)).max(0),
                }
            };
            let side = |y: i32| {
                let cells = tops
                    .iter()
                    .map(|([x, z], &cell)| (w * (x.abs() + z.abs()), cell));
                let lit = cells.filter(|&(steps, _)| steps <= 14);
                lit.map(|(steps, cell)| fall(cell, y) - steps)
                    .fold(0, i32::max)
            };
            let own = top([0, 0]);
            let want = if own.ground < 0 {
                fall(own, 0)
            } else {
                (0..=14)
                    .take_while(|&k| k == 0 || open(k))
                    .map(|k| side(k) - k)
                    .fold(0, i32::max)
            };
            for y in own.ground - 1..own.ground + 17 {
                let found = i32::from(own.fall(y));
                assert_eq!(found, fall(own, y), "{own:?} at row {y}");
            }
            let asked = Cell::new(0);
            let counted = |step| {
                asked.set(asked.get() + 1);
                top(step)
            };
            let light = coarse_sky(w, 0, counted, open);
            assert_eq!(i32::from(light), want, "case {case}, cells {w} wide");
            if own.ground < 0 {
                assert_eq!(asked.get(), 1, "case {case} looks round for nothing");
            }
            found[light as usize] += 1;
        }
        assert!(found.iter().all(|&n| n > 100), "levels by count: {found:?}");
    }

    /// The nodes of one level round the ground of a place, as they are drawn.
    struct Drawn {
        world: WorldSnapshot,
        blocks: TerrainBlocks,
        level: u32,
        w: i32,
        /// The node the ground is in.
        pos: [i32; 3],
        nodes: RefCell<BTreeMap<[i32; 3], Option<NodeChunk>>>,
        tops: RefCell<BTreeMap<[i32; 2], CellTop>>,
    }

    impl Drawn {
        fn at(world: &World, level: u32, (x, z): (i32, i32)) -> Self {
            let pos = [x, world.column(x, z).top, z].map(|c| c.div_euclid(16 << level));
            Self {
                world: world.tiled_for(NodeKey::new(level, pos)),
                blocks: tree_blocks(),
                level,
                w: 1 << level,
                pos,
                nodes: RefCell::default(),
                tops: RefCell::default(),
            }
        }

        /// The cell so many along x and z in the node the ground is in.
        fn cell(&self, [x, z]: [i32; 2]) -> [i32; 2] {
            [16 * self.pos[0] + x, 16 * self.pos[2] + z]
        }

        /// The node the ground is in, and the one under it.
        fn both(&self) -> [[i32; 3]; 2] {
            let [x, y, z] = self.pos;
            [[x, y, z], [x, y - 1, z]]
        }

        /// The block drawn at the row `y` of the cell `[x, z]`.
        fn block(&self, [x, z]: [i32; 2], y: i32) -> BlockId {
            let high = 16 * self.w;
            let node = [x.div_euclid(16), y.div_euclid(high), z.div_euclid(16)];
            let mut nodes = self.nodes.borrow_mut();
            let chunk = nodes.entry(node).or_insert_with(|| {
                self.world
                    .node_at(NodeKey::new(self.level, node), self.blocks)
            });
            chunk.as_ref().map_or(BlockId::AIR, |chunk| {
                let [x, y, z] = [x.rem_euclid(16), y.rem_euclid(high), z.rem_euclid(16)];
                chunk.drawn(x as usize, y as usize, z as usize)
            })
        }

        fn solid(&self, cell: [i32; 2], y: i32) -> bool {
            let block = self.block(cell, y);
            block != BlockId::AIR && block != self.blocks.water
        }

        fn top(&self, [x, z]: [i32; 2]) -> CellTop {
            let mut tops = self.tops.borrow_mut();
            let make = || CellTop::from(&self.world.cell_ground(x * self.w, z * self.w, self.w));
            *tops.entry([x, z]).or_insert_with(make)
        }

        fn sky(&self, [x, z]: [i32; 2], y: i32) -> u8 {
            coarse_sky(
                self.w,
                y,
                |[dx, dz]| self.top([x + dx, z + dz]),
                |y| !self.solid([x, z], y),
            )
        }

        /// A flood through the cells as they are drawn, over the node `pos` and
        /// as far round it as light goes: a level a block, and so `w` a cell
        /// sideways. Asks `each` about every open cell of the node.
        fn flood(&self, pos: [i32; 3], mut each: impl FnMut([i32; 2], i32, u8)) {
            let w = self.w;
            let around = 14 / w + 2;
            let (wide, high) = ((16 + 2 * around) as usize, (16 * w + 32) as usize);
            let corner = [
                16 * pos[0] - around,
                16 * w * pos[1] - 16,
                16 * pos[2] - around,
            ];
            let place = |at: usize| {
                let [x, z, y] = [at % wide, at / wide % wide, at / wide / wide];
                (
                    [corner[0] + x as i32, corner[2] + z as i32],
                    corner[1] + y as i32,
                )
            };
            let volume = wide * wide * high;
            let solid: Vec<bool> = (0..volume)
                .map(|at| {
                    let (cell, y) = place(at);
                    self.solid(cell, y)
                })
                .collect();
            let source = |at: usize| {
                let (cell, y) = place(at);
                let top = self.top(cell);
                i32::from(top.fall(y) == 15) * 15
            };
            let mut light: Vec<i32> = (0..volume).map(source).collect();
            let inside = |at: usize| {
                let [x, z, y] = [at % wide, at / wide % wide, at / wide / wide];
                (1..wide - 1).contains(&x)
                    && (1..wide - 1).contains(&z)
                    && (1..high - 1).contains(&y)
            };
            loop {
                let mut changed = false;
                for at in (0..volume).filter(|&at| !solid[at] && inside(at)) {
                    let sideways = light[at - 1]
                        .max(light[at + 1])
                        .max(light[at - wide])
                        .max(light[at + wide]);
                    let layer = wide * wide;
                    let upright = light[at - layer].max(light[at + layer]);
                    let line = light[at].max(sideways - w).max(upright - 1);
                    changed |= line != light[at];
                    light[at] = line;
                }
                if !changed {
                    break;
                }
            }
            for at in (0..volume).filter(|&at| !solid[at]) {
                let (cell, y) = place(at);
                let own = [
                    cell[0].div_euclid(16),
                    y.div_euclid(16 * w),
                    cell[1].div_euclid(16),
                ];
                if own == pos {
                    each(cell, y, light[at] as u8);
                }
            }
        }
    }

    /// Held to a flood through what is drawn, at pits, on steep ground and at a coast. Over
    /// the ground, in the open and in the water, it is the flood. Under it a guess, and a
    /// coarse node of the game draws nothing open there: its caves are never drawn from
    /// afar (`docs/CAVES.md` §8.6). So the guess is the pictures' land's alone, whose caves
    /// are the noise's. When this was written none of its cells was four levels too dark, and
    /// 33 of 472 at level 1, 20 of 806 at level 2 and none of 128 at level 3 were as much too
    /// bright. (The lines are one in 20 and half a level a cell, and twice that at level 1:
    /// *chosen, not derived*. Most of its cells lie in pits, whose walls are the steepest.)
    #[test]
    fn coarse_light_is_near_a_solve() {
        let (game, old) = (World::new(), World::over_test_land(crate::DEFAULT_SEED));
        let sinkholes = places::pits(&game.worldgen, 40).into_iter().step_by(4);
        let lands = [(sinkholes.collect::<Vec<_>>(), game), (Vec::new(), old)];
        // Cells under the ground: all, four levels too dark, as much too bright, and how
        // much they are off together.
        let mut found = [[[0; 4]; 2]; 3];
        let each = (1..).zip(&mut found).flat_map(|(level, found)| {
            let of = lands.iter().zip(found);
            of.map(move |(land, found)| (level, land, found))
        });
        for (level, (more, world), found) in each {
            let mut places = ground_corners(&world.worldgen);
            places.push(places::coast(&world.worldgen, 32));
            places.extend(more);
            for place in places {
                let drawn = Drawn::at(world, level, place);
                for cell in (0..256).map(|i| drawn.cell([i % 16, i / 16])) {
                    let ground = drawn.top(cell).ground;
                    assert!(
                        drawn.solid(cell, ground) && !drawn.solid(cell, ground + 1),
                        "level {level}: {cell:?} does not draw its top at {ground}"
                    );
                }
                for pos in drawn.both() {
                    drawn.flood(pos, |cell, y, flood| {
                        let sky = drawn.sky(cell, y);
                        if y > drawn.top(cell).ground {
                            assert_eq!(sky, flood, "level {level}: {cell:?}, row {y}");
                            return;
                        }
                        let error = i32::from(sky) - i32::from(flood);
                        let is = [
                            1,
                            i32::from(error <= -4),
                            i32::from(error >= 4),
                            error.abs(),
                        ];
                        for (sum, is) in found.iter_mut().zip(is) {
                            *sum += is;
                        }
                    });
                }
            }
        }
        println!("levels 1 to 3, the game and the pictures' land: {found:?}");
        for (level, [game, [cells, dark, bright, off]]) in (1..).zip(found) {
            assert_eq!(game[0], 0, "the game draws caves from afar: {found:?}");
            assert!(cells > 100, "{found:?}");
            assert!(dark * 100 <= cells, "{found:?}");
            let twice = if level == 1 { 2 } else { 1 };
            assert!(bright * 20 <= twice * cells, "level {level}: {found:?}");
            assert!(off * 2 <= twice * cells, "level {level}: {found:?}");
        }
    }
}
