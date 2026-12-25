//! Water that runs by the rule (`docs/WATER_FLOW.md` section 4): the faces of
//! a chunk's flowing and falling blocks, as one sheet over the ground.
//!
//! **A corner belongs to all the blocks round it.** How high the water stands
//! there, which way and how much it runs, foams and thins out is asked of the
//! corner and never of a block (section 7.2), so neighbours meet without a step
//! and down a slope of one-block steps the water is one slanting sheet. Only
//! where it drops further than a block does a wall stand between the two.
//!
//! So is its light (`docs/LIGHT.md` section 9.2): the mean of the open air over
//! the corner, as the ground beside it has it. Where a brook comes out of a
//! cave it grows lighter as the cave's floor does.
//!
//! Water that stands is not laid here: the greedy pass merges it as it did
//! before water could run (`voxel.rs`), and this one ends on its level. But for
//! a [`spring`], the one block of a stream that stands.

use std::cell::Cell;

use crate::face_light::{mean, CellLight, MeshLight};
use crate::mesh::{Face, Mesh, Vertex};
use crate::registry::{BlockRegistry, FluidState};
use crate::voxel::WATER_SURFACE_DROP_16THS;
use crate::{BlockId, Chunk};

const SIZE: i32 = Chunk::SIZE as i32;
/// How far past its chunk's sides, and over and under it, a sheet asks for
/// blocks. A change there is a change of the sheet.
pub const ASIDE: i32 = 3;
pub const ABOVE: i32 = 6;

/// How full a block that runs is, in sixteenths: falling, then from the
/// thickest (`FluidState::Flowing`'s 1) to the thinnest.
const RUNS_16THS: [i32; 8] = [16, 12, 10, 9, 7, 5, 4, 2];
const STANDS_16THS: i32 = 16 - WATER_SURFACE_DROP_16THS as i32;

/// How much lower the water stands where it goes over an edge, in sixteenths:
/// it bends before it falls.
const BEND_16THS: i32 = 5;
/// The one speed of [`WaterLook::speeds`](crate::water::WaterLook) a sheet
/// runs at. One for all of it: its pattern is one over tops and walls
/// (`water.wgsl`, `along_and_across`), and two speeds would tear it.
const SPEED: u32 = 1;
/// How thin a rim is, where the sheet ends on open ground (of
/// [`MAX_THIN`](crate::water::MAX_THIN)), and at its very foot.
const RIM: u32 = 7;
const RIM_FOOT: u32 = 13;
/// How much a wall runs, and its foam by how many blocks it is under the lip
/// and over the foot.
const WALL_RUN: u32 = 9;
/// How much it runs on the flat. Little: there it turns the most.
const FLAT_RUN: u32 = 2;
const FOAM_UNDER_LIP: [u32; 4] = [4, 3, 2, 2];
const FOAM_OVER_FOOT: [u32; 4] = [9, 5, 3, 2];

/// A place where drops jump up: the middle of a block's edge, where water that
/// falls lands (section 7.7), or where it goes over an edge. The mesh says
/// where they are, and whoever draws it throws the drops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Splash {
    /// In sixteenths of a block from the chunk's corner.
    pub at: [i32; 3],
    /// The way the wall over or under it looks: 0 is +x, and on toward +z in
    /// quarter turns.
    pub looks: u32,
    pub kind: SplashKind,
    /// How much of the daylight reaches it, a level of 0 to 15.
    pub sky: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SplashKind {
    /// Under water that comes down `blocks` or more, up to [`HIGHEST_FALL`].
    Foot { blocks: u32 },
    /// Over a drop of so many half blocks; `None` for one deeper than a sheet
    /// looks down ([`ABOVE`]).
    Lip { half_blocks: Option<u32> },
}

/// The fall whose foot throws the highest. Chosen: past it a fall looks no
/// heavier from its foot.
pub const HIGHEST_FALL: u32 = 4;
/// The lowest that throws any. Chosen: more than the thickest water on a step
/// of one block stands over the thinnest under it, for down such steps a stream
/// would be striped with drops.
const LOWEST_FALL_16THS: i32 = 28;

/// Whether `state` is that of water this module lays.
pub fn runs(state: Option<FluidState>) -> bool {
    matches!(state, Some(FluidState::Flowing(_) | FluidState::Falling))
}

/// Whether the water in `p` is a spring: a block that stands, from which water
/// runs or falls, and that is of no pool. A pool is two blocks wide both ways,
/// so what a player pours on a slope is one, also a few in a row. It is the top
/// of its stream and is laid with it: drawn as a lake is, it was a cube on the
/// slope.
pub fn spring(
    registry: &BlockRegistry,
    block: impl Fn([i32; 3]) -> BlockId,
    [x, y, z]: [i32; 3],
) -> bool {
    let is = |dx: i32, dy: i32, dz: i32| {
        let id = block([x + dx, y + dy, z + dz]);
        let water = registry.is_water(id);
        (water, water && !runs(registry.fluid_state(id)))
    };
    let stands = |dx: i32, dy: i32, dz: i32| is(dx, dy, dz).1;
    let feeds = |[dx, dy, dz]: [i32; 3]| is(dx, dy, dz) == (true, false);
    let from = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, -1, 0]];
    let pool = |[dx, dz]: [i32; 2]| stands(dx, 0, 0) && stands(0, 0, dz) && stands(dx, 0, dz);
    stands(0, 0, 0)
        && from.into_iter().any(feeds)
        && ![[1, 1], [1, -1], [-1, 1], [-1, -1]].into_iter().any(pool)
        && !stands(0, -1, 0)
        && !is(0, 1, 0).0
}

/// What a cell is to the water beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Is {
    Open,
    Solid,
    /// Water, `full` sixteenths high when none stands on it. A spring runs.
    Water {
        full: i32,
        runs: bool,
    },
}

/// What stands round a corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Member {
    Ground,
    Runs,
    Stands,
}

/// The water at a corner of the lattice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Corner {
    /// How high it stands, in sixteenths over the chunk's floor.
    high: i32,
    /// Which way it runs, 1 to 8 as [`FLOW`](crate::water::FLOW) counts them;
    /// 0 in the middle of a fall, where that is up to the wall.
    way: u32,
    run: u32,
    foam: u32,
    thin: u32,
}

/// The chunk's cells and those round it, each asked once.
struct Cells<'a, F> {
    registry: &'a BlockRegistry,
    block: F,
    light: MeshLight<'a>,
    seen: Vec<Cell<Option<Is>>>,
}

impl<F: Fn([i32; 3]) -> BlockId> Cells<'_, F> {
    fn at(&self, p: [i32; 3]) -> Is {
        let across = SIZE + 2 * ASIDE;
        let slot = ((p[1] + ABOVE) * across + p[2] + ASIDE) * across + p[0] + ASIDE;
        let seen = &self.seen[slot as usize];
        if let Some(is) = seen.get() {
            return is;
        }
        let id = (self.block)(p);
        let is = match self.registry.fluid_state(id) {
            Some(FluidState::Flowing(level)) => Is::Water {
                full: RUNS_16THS[level as usize],
                runs: true,
            },
            Some(FluidState::Falling) => Is::Water {
                full: RUNS_16THS[0],
                runs: true,
            },
            _ if self.registry.is_water(id) => Is::Water {
                full: STANDS_16THS,
                runs: spring(self.registry, &self.block, p),
            },
            _ if self.registry.is_solid(id) => Is::Solid,
            _ => Is::Open,
        };
        seen.set(Some(is));
        is
    }

    fn wet(&self, p: [i32; 3]) -> bool {
        matches!(self.at(p), Is::Water { .. })
    }

    /// How high the water's surface is in `p`, where it is in `p`.
    fn top(&self, [x, y, z]: [i32; 3]) -> Option<i32> {
        match self.at([x, y, z]) {
            Is::Water { full, .. } if !self.wet([x, y + 1, z]) => Some(16 * y + full),
            _ => None,
        }
    }

    /// The light on the water at the corner `at` of a face, where it stands
    /// `high`: the mean of the cells round the corner in the row over it that
    /// are open, by the rule a block's corner has (`face_light::corner_light`).
    /// `own` is the cell the face is seen from; light comes to the corner from
    /// the two beside that one, and past one of those from the one behind.
    ///
    /// Water in the row over it is not asked: it takes light, and beside a fall
    /// a brook under the open sky would be darker than the lake it comes from.
    /// Where rock lies on all of it the water has the light it has inside.
    fn lit(&self, own: [i32; 3], at: [i32; 2], high: i32) -> CellLight {
        if let MeshLight::Uniform(all) = self.light {
            return all;
        }
        // The light is known one step round the chunk.
        let over = ((high - 1).div_euclid(16) + 1).clamp(0, SIZE);
        let (x, z) = (own[0], own[2]);
        let (far_x, far_z) = (2 * at[0] - 1 - x, 2 * at[1] - 1 - z);
        let round = |row: i32, in_water: bool| {
            let cell = |x: i32, z: i32| {
                let asked = in_water || !self.wet([x, row, z]);
                self.light.at([x, row, z]).filter(|_| asked)
            };
            let beside = [cell(far_x, z), cell(x, far_z)];
            let behind = cell(far_x, far_z).filter(|_| beside != [None; 2]);
            mean(
                [cell(x, z), beside[0], beside[1], behind]
                    .into_iter()
                    .flatten(),
            )
        };
        round(over, false)
            .or_else(|| round(over - 1, true))
            .or_else(|| self.light.at(own))
            .unwrap_or(CellLight::DARK)
    }

    /// The water at the corner `[x, z]` of a surface that is `of` high in one
    /// of the four columns round it (section 7.2). The surfaces there no more
    /// than a block apart are one run and share one height; the same for
    /// whichever of them asks.
    fn corner(&self, [cx, cz]: [i32; 2], of: i32) -> Corner {
        let columns = [[-1, -1], [0, -1], [-1, 0], [0, 0]].map(|[x, z]| [cx + x, cz + z]);
        let own = (of - 1).div_euclid(16);
        let mut round: Vec<(i32, Member)> = Vec::with_capacity(8);
        for y in own - 3..=own + 3 {
            let tops = columns.map(|[x, z]| self.top([x, y, z]));
            if tops == [None; 4] {
                continue;
            }
            for ([x, z], top) in columns.into_iter().zip(tops) {
                if let Some(high) = top {
                    let stands = matches!(self.at([x, y, z]), Is::Water { runs: false, .. });
                    let member = if stands { Member::Stands } else { Member::Runs };
                    round.push((high, member));
                } else if self.at([x, y, z]) == Is::Open && self.at([x, y - 1, z]) == Is::Solid {
                    round.push((16 * y, Member::Ground));
                }
            }
        }
        round.sort_unstable();
        let mine = round.iter().position(|m| m.0 == of).unwrap_or(0);
        let apart = |i: usize| round[i + 1].0 - round[i].0 > 16;
        let from = (0..mine).rev().find(|&i| apart(i)).map_or(0, |i| i + 1);
        let to = (mine..round.len() - 1).find(|&i| apart(i));
        let run = &round[from..=to.unwrap_or(round.len() - 1)];

        let water = || run.iter().filter(|m| m.1 != Member::Ground).map(|m| m.0);
        let (low, peak) = (water().min().unwrap_or(of), water().max().unwrap_or(of));
        let row = (peak - 1).div_euclid(16);
        // A column of water that comes past from higher up, and one the water
        // goes over the edge of.
        let past = columns
            .iter()
            .any(|&[x, z]| self.wet([x, row, z]) && self.wet([x, row + 1, z]));
        let edge = columns.iter().any(|&[x, z]| {
            self.at([x, row, z]) == Is::Open
                && match self.at([x, row - 1, z]) {
                    Is::Solid => false,
                    Is::Open => true,
                    Is::Water { .. } => self.top([x, row - 1, z]).is_none_or(|top| top < run[0].0),
                }
        });
        // One more block out, foam still comes over from a fall's foot.
        let near = !past
            && (cx - 2..=cx + 1)
                .flat_map(|x| (cz - 2..=cz + 1).map(move |z| [x, z]))
                .any(|[x, z]| {
                    matches!(self.at([x, row, z]), Is::Water { runs: true, .. })
                        && self.wet([x, row + 1, z])
                        && self.wet([x, row + 2, z])
                });

        let steep = (peak - low) as u32;
        let rim = run[0].1 == Member::Ground;
        let still = run.iter().rev().find(|m| m.1 == Member::Stands);
        if let Some(&(high, _)) = still {
            // Where it comes from or ends in water that stands, it is that
            // water: nobody sees the line.
            return Corner {
                high,
                way: self.way([cx, cz], high),
                run: if past { 9 } else { 0 },
                foam: if past { 8 } else { 0 },
                thin: 0,
            };
        }
        let mean = run
            .iter()
            .map(|m| m.0)
            .sum::<i32>()
            .div_euclid(run.len() as i32);
        let (high, run, foam) = if past {
            (16 * (row + 1), 11, FOAM_OVER_FOOT[0])
        } else if edge {
            let bent = (mean - BEND_16THS).max(16 * row + 1);
            (bent, WALL_RUN, FOAM_UNDER_LIP[0])
        } else {
            (mean, (FLAT_RUN + steep / 3).min(8), (steep / 6).min(3))
        };
        Corner {
            high,
            way: self.way([cx, cz], high),
            run,
            foam: foam.max(if near { FOAM_OVER_FOOT[1] } else { 0 }),
            thin: if rim && !past { RIM } else { 0 },
        }
    }

    /// The water of a wall between the column `own` and the open column
    /// `out`, at the line between the rows `row - 1` and `row`.
    fn wall(&self, own: [i32; 2], out: [i32; 2], row: i32) -> Corner {
        let over_foot = (0..3).find(|k| self.at([out[0], row - 1 - k, out[1]]) != Is::Open);
        let under_lip = (0..3).find(|k| !self.wet([own[0], row + k, own[1]]));
        let foam = FOAM_OVER_FOOT[over_foot.unwrap_or(3) as usize]
            .max(FOAM_UNDER_LIP[under_lip.unwrap_or(3) as usize]);
        Corner {
            high: 16 * row,
            way: 0,
            run: WALL_RUN,
            foam,
            thin: 0,
        }
    }

    /// Which way the water runs over the ground at the corner `[cx, cz]`,
    /// where it stands `high`: 1 to 8 as [`FLOW`](crate::water::FLOW) counts
    /// them, where the surfaces in the four by four columns round it are pulled
    /// ([`pull`](Self::pull)) together. Of a column beside the corner that is
    /// the one no more than a block higher or lower, one column on no more than
    /// two.
    ///
    /// Of the corner, for whoever has it: by a way for each block the streaks
    /// broke off on its border, and where steps kink they were a herringbone.
    fn way(&self, [cx, cz]: [i32; 2], high: i32) -> u32 {
        let row = (high - 1).div_euclid(16);
        let on = |at: i32, c: i32| (at - c).max(c - 1 - at);
        let round = (cx - 2..=cx + 1).flat_map(|x| (cz - 2..=cz + 1).map(move |z| [x, z]));
        let pulls = round.filter_map(|[x, z]| {
            let far = 1 + on(x, cx).max(on(z, cz));
            (0..=far)
                .flat_map(|up| [row - up, row + up])
                .map(|y| [x, y, z])
                .find(|&q| self.top(q).is_some_and(|t| (t - high).abs() <= 16 * far))
                .filter(|&q| matches!(self.at(q), Is::Water { runs: true, .. }))
                .map(|q| self.pull(q))
        });
        compass(pulls.fold([0; 2], |all, pull| [all[0] + pull[0], all[1] + pull[1]]))
    }

    /// How hard the water in `p` is pulled along x and z: from the higher
    /// water to the lower, and over an edge.
    ///
    /// Where rock stands on one side, or ground the water has not come over,
    /// the side across from it counts for both. So the blocks along a wall run
    /// as those beside them do, and water that spreads is a fan: counted as
    /// level, each turned by 45 degrees from the next, and its streaks were
    /// parquet.
    fn pull(&self, [x, y, z]: [i32; 3]) -> [i32; 2] {
        let Is::Water { full: own, .. } = self.at([x, y, z]) else {
            return [0; 2];
        };
        let less = |dx: i32, dz: i32| {
            let n = [x + dx, y, z + dz];
            match self.at(n) {
                Is::Water { full, .. } => Some(own - full),
                Is::Open if self.at([n[0], y - 1, n[2]]) != Is::Solid => Some(own),
                _ => None,
            }
        };
        let along = |on: Option<i32>, back: Option<i32>| match (on, back) {
            (Some(on), Some(back)) => on - back,
            (Some(on), None) => 2 * on,
            (None, Some(back)) => -2 * back,
            (None, None) => 0,
        };
        [
            along(less(1, 0), less(-1, 0)),
            along(less(0, 1), less(0, -1)),
        ]
    }

    /// The splash of the wall of `p` that looks toward `out`, and whether it is
    /// at its foot: where the water comes down `onto` something there, else at
    /// its lip if the wall begins in `p`. `None` too where it comes down less
    /// than [`LOWEST_FALL_16THS`].
    fn splash(
        &self,
        [x, y, z]: [i32; 3],
        out: [i32; 3],
        onto: Option<i32>,
    ) -> Option<(bool, SplashKind)> {
        if let Some(onto) = onto {
            let top = (0..=HIGHEST_FALL as i32).find_map(|k| self.top([x, y + k, z]));
            let high = top.map_or(16 * HIGHEST_FALL as i32, |top| top - onto);
            let blocks = (high / 16).clamp(1, HIGHEST_FALL as i32) as u32;
            let falls = high >= LOWEST_FALL_16THS;
            return falls.then_some((true, SplashKind::Foot { blocks }));
        }
        let top = self.top([x, y, z])?;
        let lands = (1..=ABOVE)
            .map(|k| [out[0], y - k, out[2]])
            .find(|&q| self.at(q) != Is::Open);
        let deep = lands.map(|q| top - self.top(q).unwrap_or(16 * (q[1] + 1)));
        let falls = deep.is_none_or(|deep| deep >= LOWEST_FALL_16THS);
        let half_blocks = deep.map(|deep| deep as u32 / 8);
        falls.then_some((false, SplashKind::Lip { half_blocks }))
    }

    /// Lay the faces of the water in `p`.
    fn faces(&self, p: [i32; 3], water: &mut Mesh) {
        let [x, y, z] = p;
        let top = self.top(p);
        let below = self.at([x, y - 1, z]);
        // Its surface, and its corners: its sides begin there.
        let surface = top.map(|of| {
            [[0, 0], [0, 1], [1, 1], [1, 0]].map(|[dx, dz]| {
                let at = [x + dx, z + dz];
                (at, self.corner(at, of))
            })
        });
        if let Some(corners) = surface {
            self.push(water, Face::PosY, 0, p, corners);
        }
        // Water in the air, for the moment before it has fallen on.
        if below == Is::Open {
            let corners = [[0, 0], [1, 0], [1, 1], [0, 1]].map(|[dx, dz]| {
                let at = [x + dx, z + dz];
                (at, self.wall([x, z], [x, z], y))
            });
            self.push(water, Face::NegY, 0, [x, y - 1, z], corners);
        }
        // Each side, from its foot at `a` and `b` up, and the way it looks.
        let sides = [
            (Face::PosX, [1, 0], [1, 1], [1, 0], 1),
            (Face::PosZ, [0, 1], [0, 1], [1, 1], 3),
            (Face::NegX, [-1, 0], [0, 0], [0, 1], 5),
            (Face::NegZ, [0, -1], [1, 0], [0, 0], 7),
        ];
        // Water that stands draws no wall of its own down from its row's top.
        let floor = match below {
            Is::Water { runs: false, .. } => 16 * y - WATER_SURFACE_DROP_16THS as i32,
            _ => 16 * y,
        };
        for (side, (face, [dx, dz], a, b, looks)) in (0..).zip(sides) {
            let out = [x + dx, y, z + dz];
            if self.at(out) == Is::Solid || (self.wet(out) && self.top(out).is_none()) {
                continue;
            }
            let ground = self.at([out[0], y - 1, out[2]]) == Is::Solid;
            // The surface beside, in this row or just under it.
            let beside = self
                .top(out)
                .or_else(|| (!self.wet(out)).then(|| self.top([out[0], y - 1, out[2]]))?);
            // No more than a block apart the two are one sheet (`corner`).
            if top.zip(beside).is_some_and(|(a, b)| (a - b).abs() <= 16) {
                continue;
            }
            let [low_a, low_b, high_a, high_b] = [(a, false), (b, false), (a, true), (b, true)]
                .map(|([ax, az], upper)| {
                    let at = [x + ax, z + az];
                    let own = surface
                        .and_then(|corners| corners.into_iter().find(|c| c.0 == at))
                        .map_or_else(
                            || {
                                // Under water, a wall ends where the sheet
                                // over it comes down to: down a step the sheet
                                // slants into this block, and a wall up to the
                                // block's top stood out of it, white.
                                let mut wall = self.wall([x, z], [out[0], out[2]], y + 1);
                                if let Some(over) = self.top([x, y + 1, z]) {
                                    wall.high = wall.high.min(self.corner(at, over).high);
                                }
                                wall
                            },
                            |c| c.1,
                        );
                    if upper {
                        return (at, own);
                    }
                    let foot = match beside {
                        Some(of) => self.corner(at, of),
                        None => self.wall([x, z], [out[0], out[2]], y),
                    };
                    let mut foot = if foot.high < floor {
                        Corner {
                            high: floor,
                            ..self.wall([x, z], [out[0], out[2]], y)
                        }
                    } else {
                        foot
                    };
                    if ground && beside.is_none() {
                        // The rim of the sheet, not a fall.
                        foot = Corner {
                            foam: 0,
                            run: own.run,
                            thin: RIM_FOOT,
                            ..foot
                        };
                    }
                    foot.high = foot.high.min(own.high);
                    (at, foot)
                });
            if low_a.1.high < high_a.1.high || low_b.1.high < high_b.1.high {
                self.push(water, face, looks, out, [low_a, low_b, high_b, high_a]);
                // It comes down on water, or on bare ground it has not run on
                // over yet: not on a ledge that it falls past.
                let on_ground = ground && beside.is_none();
                let onto = if on_ground {
                    if below != Is::Solid {
                        continue;
                    }
                    Some(16 * y)
                } else {
                    beside
                };
                if let Some((foot, kind)) = self.splash(p, out, onto) {
                    let [a, b] = if foot {
                        [low_a, low_b]
                    } else {
                        [high_a, high_b]
                    };
                    let high = (a.1.high + b.1.high).div_euclid(2);
                    // In the light its wall is in: dark in a cave.
                    let lit = |v: ([i32; 2], Corner)| self.lit(out, v.0, v.1.high).sky;
                    water.splashes.push(Splash {
                        sky: lit(a).max(lit(b)),
                        at: [16 * x + 8 + 8 * dx, high, 16 * z + 8 + 8 * dz],
                        looks: side,
                        kind,
                    });
                }
            }
        }
    }

    /// One quad, its corners to the left round it as seen from outside, in the
    /// cell `own`; split where that bends it least, and where it bends as
    /// little both ways where its light does. Of a wall that looks the way
    /// `looks`, or level where that is 0.
    fn push(
        &self,
        water: &mut Mesh,
        face: Face,
        looks: u32,
        own: [i32; 3],
        corners: [([i32; 2], Corner); 4],
    ) {
        let start = water.vertices.len() as u32;
        let lit = corners.map(|(at, corner)| self.lit(own, at, corner.high));
        for (([x, z], corner), light) in corners.into_iter().zip(lit) {
            let way = match looks {
                0 => corner.way.max(1),
                _ => down(looks, corner.way),
            };
            let lattice = (corner.high + 15).div_euclid(16).max(0);
            // A surface a little under the chunk's floor: the next chunk's sheet
            // meets it there.
            let drop = (lattice * 16 - corner.high).clamp(0, 15);
            water.vertices.push(
                Vertex::new(x as u32, lattice as u32, z as u32, 3, face, 0)
                    .with_drop(drop as u32)
                    .with_flow(way, SPEED)
                    .with_foam(corner.foam)
                    .with_run(corner.run)
                    .with_thin(corner.thin)
                    .with_sky(light.sky.into(), light.parent_sky.into())
                    .with_block_light(light.block.into(), false),
            );
        }
        let bright = |k: usize| lit[k].sky.max(lit[k].block);
        let bends = |a: usize, b: usize| {
            let high = (corners[a].1.high - corners[b].1.high).abs();
            (high, bright(a).abs_diff(bright(b)))
        };
        let split = if bends(0, 2) <= bends(1, 3) {
            [0, 1, 2, 0, 2, 3]
        } else {
            [1, 2, 3, 1, 3, 0]
        };
        water.indices.extend(split.map(|corner| start + corner));
    }
}

/// The nearest of the eight ways to `[x, z]`, as `FLOW` counts them; the
/// first for no way at all.
fn compass([x, z]: [i32; 2]) -> u32 {
    let near = |one: i32, other: i32| {
        if 2 * one.abs() > other.abs() {
            one.signum()
        } else {
            0
        }
    };
    match [near(x, z), near(z, x)] {
        [1, 1] => 2,
        [0, 1] => 3,
        [-1, 1] => 4,
        [-1, 0] => 5,
        [-1, -1] => 6,
        [0, -1] => 7,
        [1, -1] => 8,
        _ => 1,
    }
}

/// The way a wall that looks the way `looks` shows water that runs `way`: as
/// the top over it does, whose streaks go on down it, but not where the water
/// passes along it. There they would lie level.
fn down(looks: u32, way: u32) -> u32 {
    match (way + 8 - looks) % 8 {
        0 | 1 | 7 if way > 0 => way,
        _ => looks,
    }
}

/// Add to `water`, the mesh of a chunk's water that stands, the faces of all
/// its water that runs. `block` answers for every cell of the chunk and for
/// those up to [`ASIDE`] beside and [`ABOVE`] over and under it, `light` for
/// the light of the chunk's own and of those one step round it.
pub fn lay(
    water: &mut Mesh,
    registry: &BlockRegistry,
    block: impl Fn([i32; 3]) -> BlockId,
    light: MeshLight,
) {
    let across = (SIZE + 2 * ASIDE) as usize;
    let rows = (SIZE + 2 * ABOVE) as usize;
    let cells = Cells {
        registry,
        block,
        light,
        seen: vec![Cell::new(None); rows * across * across],
    };
    for y in 0..SIZE {
        for z in 0..SIZE {
            for x in 0..SIZE {
                if matches!(cells.at([x, y, z]), Is::Water { runs: true, .. }) {
                    cells.faces([x, y, z], water);
                }
            }
        }
    }
    water.group_by_face();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    fn registry() -> BlockRegistry {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
        BlockRegistry::load(&dir).expect("the game's own blocks")
    }

    /// The faces of the running water of a world where `name` says what each
    /// block is: `""` air, `"stone"`, or a state of water. In full daylight.
    fn laid(name: impl Fn([i32; 3]) -> &'static str) -> Mesh {
        laid_in(name, MeshLight::FULL)
    }

    /// The same in the light `light`.
    fn laid_in(name: impl Fn([i32; 3]) -> &'static str, light: MeshLight) -> Mesh {
        let registry = registry();
        let id = |name: &str| registry.id_of(name).expect(name);
        let ids: BTreeMap<&str, BlockId> = [
            ("stone", id("cubara:stone")),
            ("lake", id("cubara:water")),
            ("falls", id("cubara:water_falling")),
            ("1", id("cubara:water_flowing_1")),
            ("2", id("cubara:water_flowing_2")),
            ("3", id("cubara:water_flowing_3")),
            ("4", id("cubara:water_flowing_4")),
            ("5", id("cubara:water_flowing_5")),
            ("6", id("cubara:water_flowing_6")),
            ("7", id("cubara:water_flowing_7")),
        ]
        .into();
        let mut water = Mesh::default();
        let block = |p| ids.get(name(p)).copied().unwrap_or(BlockId::AIR);
        lay(&mut water, &registry, block, light);
        assert!(!water.vertices.is_empty(), "water runs there");
        water
    }

    /// Steps `rise` high and one block long down toward +x, in a cut one
    /// block wide between walls: over each step a lip, under it water that
    /// falls.
    fn steps(rise: i32) -> impl Fn([i32; 3]) -> &'static str {
        move |[x, y, z]| {
            let ground = 14 - rise * (x + 1);
            match y - ground {
                _ if z != 5 => "stone",
                up if up <= 0 => "stone",
                up if up <= rise => "falls",
                up if up == rise + 1 => "1",
                _ => "",
            }
        }
    }

    /// A lake up to x = 3, water running from it over flat open ground, and
    /// from x = 8 on a drop of five blocks to the ground it runs on over.
    fn lake_and_fall([x, y, z]: [i32; 3]) -> &'static str {
        let beside = (z - 5).abs();
        match (x, y) {
            (..=3, 9) => "lake",
            (..=7, ..=8) | (_, ..=3) => "stone",
            (4..=7, 9) if beside == 0 => "1",
            (4..=7, 9) if beside == 1 => "2",
            (8, 9) if beside == 0 => "2",
            (8, 4..=8) if beside == 0 => "falls",
            (8..=11, 4) if beside <= 1 => "1",
            _ => "",
        }
    }

    /// The corners of every quad, each with where it is in sixteenths.
    fn quads(mesh: &Mesh) -> Vec<[([i32; 3], Vertex); 4]> {
        let place = |v: &Vertex| {
            let [x, y, z] = [v.x(), v.y(), v.z()].map(|c| c as i32 * 16);
            ([x, y - v.drop_16ths() as i32, z], *v)
        };
        let quads = mesh.vertices.as_chunks::<4>().0.iter();
        quads
            .map(|q| std::array::from_fn(|i| place(&q[i])))
            .collect()
    }

    /// Down steps of one block the water is one sheet: no wall between two
    /// steps, no step in the surface, and one way for all of it, so that its
    /// streaks run on from one to the next.
    #[test]
    fn down_steps_of_a_block_the_water_is_one_slanting_sheet() {
        let mesh = laid(steps(1));
        let quads = quads(&mesh);
        let mut high = BTreeMap::new();
        for quad in &quads {
            assert_eq!(quad[0].1.face(), Face::PosY, "a wall in the sheet");
            for ([x, y, z], v) in quad {
                assert_eq!(v.flow(), (1, SPEED));
                let first = *high.entry((*x, *z)).or_insert(*y);
                assert_eq!(first, *y, "a step at {x}, {z}");
            }
        }
        let at = |x: i32| high[&(x * 16, 5 * 16)];
        for x in 2..12 {
            assert_eq!(at(x) - at(x + 1), 16, "it slants as the steps do");
        }
    }

    /// Where the water is shallow the sheet down a step comes down into the
    /// block under it, and no wall of that block stands out of the sheet: it
    /// was a white dash at every step.
    #[test]
    fn down_steps_no_wall_stands_out_of_shallow_water() {
        let deep = steps(1);
        let mesh = laid(move |p| match deep(p) {
            "1" => "5",
            other => other,
        });
        for quad in quads(&mesh) {
            assert_eq!(
                quad[0].1.face(),
                Face::PosY,
                "a wall at {:?} to {:?}",
                quad[0].0,
                quad[2].0
            );
        }
    }

    /// Down open steps the blocks at its sides run as those in its middle do,
    /// though each of them has an edge to go over sideways: no herringbone.
    #[test]
    fn down_open_steps_all_of_it_runs_one_way() {
        // Treads two blocks long, the water three wide on them, as the rule
        // makes it.
        let mesh = laid(|[x, y, z]| {
            let up = y - (10 - x.div_euclid(2));
            match (up, x.rem_euclid(2)) {
                (..=0, _) => "stone",
                _ if (z - 5).abs() > 1 => "",
                (1, 0) => "falls",
                (2, 0) => "2",
                (1, 1) => "1",
                _ => "",
            }
        });
        let quads = quads(&mesh);
        let tops = quads.iter().filter(|q| q[0].1.face() == Face::PosY);
        let ways: Vec<u32> = tops.flatten().map(|c| c.1.flow().0).collect();
        assert_eq!(ways, [1; 4 * 3 * SIZE as usize]);
    }

    /// Down higher steps it falls: a wall from each lip to the next step, that
    /// begins where the top ends and is whitest where it lands.
    #[test]
    fn down_higher_steps_it_falls_and_is_white_where_it_lands() {
        let mesh = laid(steps(3));
        let walls: Vec<_> = quads(&mesh)
            .into_iter()
            .filter(|q| q[0].1.face() == Face::PosX)
            .collect();
        assert!(!walls.is_empty());
        // Over the edge it bends: the lip is lower there than its block.
        let all = quads(&mesh);
        for lip in all.iter().filter(|q| q[0].1.face() == Face::PosY) {
            for (at, _) in &lip[2..] {
                assert_eq!(at[1].rem_euclid(16), RUNS_16THS[1] - BEND_16THS);
            }
        }
        for [low, _, high, _] in &walls {
            assert!(low.0[1] < high.0[1]);
        }
        let foam = |v: &Vertex| v.foam();
        let whitest = walls.iter().flat_map(|q| [foam(&q[0].1), foam(&q[1].1)]);
        let (lowest, lip) = (
            whitest.max().unwrap(),
            walls.iter().map(|q| foam(&q[2].1)).min().unwrap(),
        );
        assert_eq!(lowest, FOAM_OVER_FOOT[0]);
        assert!(lip < lowest / 2, "{lip} of {lowest}");
    }

    /// Nowhere a slit: every edge of a top, but where rock stands beside it,
    /// is also an edge of the face it meets, or lies on a lake.
    #[test]
    fn every_face_ends_where_the_next_begins() {
        type Scene = Box<dyn Fn([i32; 3]) -> &'static str>;
        let scenes: [Scene; 4] = [
            Box::new(steps(1)),
            Box::new(steps(2)),
            Box::new(steps(3)),
            Box::new(lake_and_fall),
        ];
        for (n, scene) in scenes.iter().enumerate() {
            let quads = quads(&laid(scene));
            let mut edges: BTreeMap<[[i32; 3]; 2], usize> = BTreeMap::new();
            let edge = |a: [i32; 3], b: [i32; 3]| if a < b { [a, b] } else { [b, a] };
            for q in &quads {
                for i in 0..4 {
                    *edges.entry(edge(q[i].0, q[(i + 1) % 4].0)).or_default() += 1;
                }
            }
            let mut asked = 0;
            for q in quads.iter().filter(|q| q[0].1.face() == Face::PosY) {
                // The block the top is of: from its corners, all round it.
                let [x, z] = [q[0].0[0] / 16, q[0].0[2] / 16];
                for (i, [dx, dz]) in [[-1, 0], [0, 1], [1, 0], [0, -1]].into_iter().enumerate() {
                    let (a, b) = (q[i].0, q[(i + 1) % 4].0);
                    let y = (a[1].min(b[1]) - 1).div_euclid(16);
                    let beside = [y, y + 1].map(|y| scene([x + dx, y, z + dz]));
                    let inside = (0..16).contains(&(x + dx)) && (0..16).contains(&(z + dz));
                    if !inside || beside.contains(&"stone") || beside.contains(&"lake") {
                        continue;
                    }
                    asked += 1;
                    assert!(edges[&edge(a, b)] > 1, "scene {n}: a slit at {a:?} {b:?}");
                }
            }
            assert!(asked > 8, "scene {n}: {asked} edges asked");
        }
    }

    /// Where it leaves a lake it is the lake: as high, as still, as clear and
    /// without foam. And on open ground its rim is thin, at a fall's foot it
    /// is not.
    #[test]
    fn it_begins_as_the_lake_and_ends_in_a_clear_rim() {
        let quads = quads(&laid(lake_and_fall));
        let tops = || quads.iter().filter(|q| q[0].1.face() == Face::PosY);
        let corners = |x: i32, z: i32| {
            let all = tops()
                .flatten()
                .filter(move |c| c.0[0] == x * 16 && c.0[2] == z * 16);
            all.copied().collect::<Vec<_>>()
        };
        for (at, v) in corners(4, 5) {
            assert_eq!(at[1], 9 * 16 + 14);
            assert_eq!([v.run(), v.foam(), v.thin()], [0; 3]);
        }
        for (_, v) in corners(6, 4) {
            assert_eq!([v.foam(), v.thin()], [0, RIM], "a rim is clear");
        }
        // The lip of the fall is over that corner too.
        let foot = || corners(9, 5).into_iter().filter(|c| c.0[1] <= 5 * 16);
        for (_, v) in foot() {
            let is = [v.foam(), v.thin()];
            assert_eq!(is, [FOAM_OVER_FOOT[0], 0], "a foot is white");
        }
        let asked = [corners(4, 5).len(), corners(6, 4).len(), foot().count()];
        assert!(asked.iter().all(|n| *n > 1), "{asked:?}");
    }

    /// A fall into a lake comes down to the lake's surface, which stands
    /// under the top of its row: no slit between the two.
    #[test]
    fn a_fall_into_a_lake_comes_down_to_its_surface() {
        let mesh = laid(|p| match p {
            [_, ..=6, _] => "lake",
            [5, 7..=12, 5] => "falls",
            _ => "",
        });
        let quads = quads(&mesh);
        let walls = || quads.iter().filter(|q| q[0].1.face() as usize / 2 != 1);
        assert_eq!(walls().count(), 4 * 6, "four walls of six blocks");
        let lowest = walls().flatten().map(|c| c.0[1]).min();
        assert_eq!(lowest, Some(6 * 16 + STANDS_16THS));
    }

    /// A light in which no two cells near each other are alike.
    fn light_of([x, y, z]: [i32; 3]) -> CellLight {
        CellLight {
            sky: (x + 3 * y + 7 * z).rem_euclid(16) as u8,
            parent_sky: (2 * x + 5 * y + z).rem_euclid(16) as u8,
            block: (x + y + 3 * z).rem_euclid(16) as u8,
        }
    }

    /// The sheet of `scene` in the light `of` gives each of its cells but
    /// stone, which lets none through.
    fn laid_by_cell(
        scene: impl Fn([i32; 3]) -> &'static str,
        of: impl Fn([i32; 3]) -> CellLight,
    ) -> Mesh {
        let cell = |x: i32, y: i32, z: i32| {
            let p = [x, y, z];
            (scene(p) != "stone").then(|| of(p))
        };
        let covered = |_: i32, _: i32, _: i32| -> CellLight { panic!("no water is covered") };
        let light = MeshLight::Cells {
            cell: &cell,
            covered: &covered,
        };
        laid_in(&scene, light)
    }

    fn light_on(v: Vertex) -> CellLight {
        CellLight {
            sky: v.sky() as u8,
            parent_sky: v.parent_sky() as u8,
            block: v.block_light() as u8,
        }
    }

    /// **A corner is in the light of the open air over it** (`docs/LIGHT.md`
    /// section 9.2): the mean of the cells there, as the ground beside it has
    /// it. A cell with rock or water in it is left out, and one that is only to
    /// be come at between two rocks. Under a roof that lies on all of it the
    /// water has the light it has inside.
    #[test]
    fn a_corner_is_in_the_light_of_the_open_air_over_it() {
        type Scene = fn([i32; 3]) -> &'static str;
        // Every corner over the point `x`, `z` in the row `y`.
        let is_of = |scene: Scene, [x, y, z]: [i32; 3], cells: &[[i32; 3]]| {
            let quads = quads(&laid_by_cell(scene, light_of));
            let all = quads.iter().flatten();
            let there = all.filter(|(at, _)| {
                (at[0], (at[1] - 1).div_euclid(16), at[2]) == (16 * x, y, 16 * z)
            });
            let level = |of: fn(CellLight) -> u8| {
                let sum: f64 = cells.iter().map(|&p| f64::from(of(light_of(p)))).sum();
                (sum / cells.len() as f64 + 0.5) as u8
            };
            let expected = CellLight {
                sky: level(|l| l.sky),
                parent_sky: level(|l| l.parent_sky),
                block: level(|l| l.block),
            };
            let shows: Vec<CellLight> = there.map(|(_, v)| light_on(*v)).collect();
            assert!(!shows.is_empty(), "no corner at {x}, {y}, {z}");
            assert!(
                shows.iter().all(|light| *light == expected),
                "at {x}, {y}, {z}: {shows:?}, not {expected:?}"
            );
        };
        let stream = [[5, 10, 4], [6, 10, 4], [5, 10, 5], [6, 10, 5]];
        is_of(lake_and_fall, [6, 9, 5], &stream);
        let roofed: Scene = |p| match p {
            [6, 10, 5] => "stone",
            _ => lake_and_fall(p),
        };
        is_of(roofed, [6, 9, 5], &stream[..3]);
        // An edge of the fall, with air on three sides of it.
        is_of(lake_and_fall, [9, 6, 5], &[[8, 7, 4], [9, 7, 4], [9, 7, 5]]);
        // Water in the air, before it has fallen on, from below.
        let hangs: Scene = |p| match p {
            [5, 6..=12, 5] => "falls",
            _ => "",
        };
        is_of(hangs, [6, 5, 6], &[[6, 6, 5], [5, 6, 6], [6, 6, 6]]);
        let full: Scene = |p| if p[1..] == [5, 5] { "1" } else { "stone" };
        is_of(full, [6, 5, 5], &[[5, 5, 5], [6, 5, 5]]);
        let crack: Scene = |p| match p {
            [5, 5, 5] => "1",
            [5, 6, 5] | [6, 6, 6] => "",
            _ => "stone",
        };
        is_of(crack, [6, 5, 6], &[[5, 6, 5]]);
    }

    /// A quad is cut in two along the diagonal whose ends are the most alike, in
    /// height and, where that is all one, in light, the day's or a lamp's,
    /// whichever is brighter: a corner that differs from the three others lies on
    /// the cut, or it would show over half the quad.
    #[test]
    fn a_quad_is_cut_between_the_corners_most_alike() {
        let mesh = laid_by_cell(lake_and_fall, light_of);
        let quads = quads(&mesh);
        let mut by_light = 0;
        for six in mesh.indices.as_chunks::<6>().0 {
            let on_cut = |k: &usize| six.iter().filter(|i| **i as usize % 4 == *k).count() == 2;
            let a = (0..4).find(on_cut).expect("two corners on the cut");
            let quad = &quads[six[0] as usize / 4];
            let apart = |a: usize| {
                let ((from, one), (to, other)) = (quad[a % 4], quad[(a + 2) % 4]);
                let [one, other] = [one, other].map(|v| v.sky().max(v.block_light()));
                (from[1].abs_diff(to[1]), one.abs_diff(other))
            };
            let (cut, across) = (apart(a), apart(a + 1));
            assert!(cut <= across, "cut along {cut:?}, not {across:?}");
            by_light += usize::from(cut.0 == across.0 && cut.1 < across.1);
        }
        assert!(by_light > 4, "only {by_light} cut for their light");
    }

    /// Under the open sky all of it is in full daylight, down a fall and at its
    /// foot, though the water takes a level of it: there it is drawn as it was
    /// before there was light.
    #[test]
    fn under_the_open_sky_all_of_it_is_in_full_daylight() {
        type Scene = Box<dyn Fn([i32; 3]) -> &'static str>;
        let scenes: [Scene; 3] = [
            Box::new(steps(1)),
            Box::new(steps(3)),
            Box::new(lake_and_fall),
        ];
        for scene in scenes {
            let of = |p: [i32; 3]| match scene(p) {
                "" => CellLight::FULL,
                _ => CellLight::DARK,
            };
            let mesh = laid_by_cell(&scene, of);
            assert!(mesh
                .vertices
                .iter()
                .all(|v| light_on(*v) == CellLight::FULL));
        }
    }

    /// In one light all of it is in that, and none of it glows.
    #[test]
    fn in_one_light_all_of_it_is_in_that() {
        let light = CellLight {
            sky: 3,
            parent_sky: 9,
            block: 5,
        };
        for v in laid_in(lake_and_fall, MeshLight::Uniform(light)).vertices {
            let has = (v.sky(), v.parent_sky(), v.block_light(), v.glows());
            assert_eq!(has, (3, 9, 5, false));
        }
    }

    /// Into a hole of five by five it comes as a fan: straight on in the
    /// middle, and either half of it one way, the blocks along the walls too.
    #[test]
    fn into_a_hole_it_runs_as_a_fan() {
        // What the rule makes of it: one thinner with every block it goes.
        let mesh = laid(|[x, y, z]| {
            let gone = 1 + (z - 3) + (x - 5).abs();
            let hole = (3..=7).contains(&x) && (4..=8).contains(&z);
            match y {
                1 if hole || (x, z) == (5, 3) => {
                    ["1", "2", "3", "4", "5", "6", "7", ""][(gone - 1) as usize]
                }
                2.. if hole => "",
                2.. if (x, z) == (5, 3) => "",
                _ => "stone",
            }
        });
        let tops = quads(&mesh)
            .into_iter()
            .filter(|q| q[0].1.face() == Face::PosY);
        let mut asked = [0; 3];
        for (at, v) in tops.flatten() {
            // The two corners of the middle column, and those to either side.
            let side = match at[0] / 16 {
                ..=4 => 0,
                5 | 6 => 1,
                _ => 2,
            };
            assert_eq!(v.flow().0, [4, 3, 2][side], "at {at:?}");
            asked[side] += 1;
        }
        // Six blocks in the middle column, five beside it and then four: each
        // of the five has a side in the middle.
        assert_eq!(asked, [26, 24 + 2 * 10, 26]);
    }

    /// A slope whose steps kink from row to row, the water five wide on it.
    fn kinked([x, y, z]: [i32; 3]) -> &'static str {
        let ground = |x: i32| 10 - (x + [0, 2, 1, 3, 1][(z - 6).rem_euclid(5) as usize]) / 2;
        let below_a_step = ground(x - 1) > ground(x);
        match y - ground(x) {
            ..=0 => "stone",
            _ if !(6..=10).contains(&z) => "",
            1 if below_a_step => "falls",
            2 if below_a_step => "2",
            1 => "1",
            _ => "",
        }
    }

    /// Whoever has a corner says the same of it: how high, how light, which way,
    /// how much it runs, foams and thins out. So nothing on a sheet ends on a block's
    /// border, and where its way turns it turns from corner to corner. And a
    /// wall never shows water that passes along it.
    #[test]
    fn whoever_has_a_corner_says_the_same_of_it() {
        let mut ways = BTreeSet::new();
        let steps = laid_by_cell(steps(2), light_of);
        let fall = laid_by_cell(lake_and_fall, light_of);
        for mesh in [laid_by_cell(kinked, light_of), steps, fall] {
            let quads = quads(&mesh);
            let (mut said, mut lit) = (BTreeMap::new(), BTreeMap::new());
            for (at, v) in quads.iter().flatten() {
                let light = light_on(*v);
                assert_eq!(*lit.entry(*at).or_insert(light), light, "at {at:?}");
                let looks = [1, 5, 0, 0, 3, 7][v.face() as usize];
                let way = v.flow().0;
                if looks == 0 {
                    ways.insert(way);
                    let says = (way, v.run(), v.foam(), v.thin());
                    assert_eq!(*said.entry(*at).or_insert(says), says, "at {at:?}");
                } else {
                    assert!([0, 1, 7].contains(&((way + 8 - looks) % 8)), "at {at:?}");
                }
            }
        }
        assert!(ways.len() > 1, "it only runs {ways:?}: this tells nothing");
    }

    /// Water poured on the flat, the rule's sheet round it.
    fn poured([x, y, z]: [i32; 3]) -> &'static str {
        match (y, (x - 8).abs() + (z - 8).abs()) {
            (..=4, _) => "stone",
            (5, 0) => "lake",
            (5, far @ 1..=7) => ["1", "2", "3", "4", "5", "6", "7"][far as usize - 1],
            _ => "",
        }
    }

    /// A spring is the top of its sheet and no cube on it: no wall round it,
    /// its corners as high as the water round it makes them, and the water
    /// runs from it to all sides.
    #[test]
    fn a_spring_is_the_top_of_its_sheet() {
        let quads = quads(&laid(poured));
        let of_it = |q: &&[([i32; 3], Vertex); 4]| {
            q.iter()
                .all(|(at, _)| at[0] / 16 / 2 == 4 && at[2] / 16 / 2 == 4)
        };
        let faces: Vec<_> = quads.iter().filter(of_it).collect();
        assert_eq!(faces.len(), 1, "a top and no wall");
        let corners = faces[0].map(|(at, v)| (at, v.flow().0));
        let high = 5 * 16 + 12;
        let way = |x: i32, z: i32, way| ([x * 16, high, z * 16], way);
        let all = [way(8, 8, 6), way(8, 9, 4), way(9, 9, 2), way(9, 8, 8)];
        assert_eq!(corners, all);
        let highest = quads.iter().flatten().map(|c| c.0[1]).max();
        assert_eq!(highest, Some(high), "it is the top");
    }

    /// Only what feeds a stream and is of no pool is a spring: not a lake's
    /// block, not one with nothing running from it, not one a fall comes down
    /// on.
    #[test]
    fn a_lake_is_no_spring() {
        let registry = registry();
        let id = |name: &str| registry.id_of(name).expect(name);
        let (lake, brook) = (id("cubara:water"), id("cubara:water_flowing_1"));
        let falls = id("cubara:water_falling");
        let is = |own: BlockId, beside: &[([i32; 3], BlockId)]| {
            let at = |p: [i32; 3]| match p {
                [0, 0, 0] => own,
                _ => beside
                    .iter()
                    .find(|b| b.0 == p)
                    .map_or(BlockId::AIR, |b| b.1),
            };
            spring(&registry, at, [0; 3])
        };
        let east = ([1, 0, 0], brook);
        assert!(is(lake, &[east]));
        assert!(is(lake, &[([0, -1, 0], falls)]), "over a drop");
        let row = [east, ([0, 0, 1], lake), ([0, 0, -1], lake)];
        assert!(is(lake, &row), "the middle of three in a row");
        assert!(!is(lake, &[]), "a puddle");
        assert!(!is(brook, &[east]), "it runs itself");
        // A pool of four, to every side of it: the stream runs off beside it.
        for [x, z] in [[1, 1], [1, -1], [-1, 1], [-1, -1]] {
            let off = ([-x, 0, 0], brook);
            let mut pool = vec![off, ([x, 0, 0], lake), ([0, 0, z], lake)];
            assert!(is(lake, &pool), "a bend is no pool");
            pool.push(([x, 0, z], lake));
            assert!(!is(lake, &pool), "a pool to {x}, {z}");
        }
        assert!(!is(lake, &[east, ([0, -1, 0], lake)]), "two deep");
        assert!(!is(lake, &[east, ([0, 1, 0], falls)]), "a fall's foot");
    }

    /// The greedy pass leaves water that runs to this module and says so, and
    /// keeps all other water.
    #[test]
    fn the_greedy_pass_leaves_what_runs() {
        let registry = registry();
        let id = |name: &str| registry.id_of(name).expect(name);
        let (stone, lake) = (id("cubara:stone"), id("cubara:water"));
        let runs = id("cubara:water_flowing_3");
        let ctx = crate::MeshContext {
            registry: &registry,
            layer_of: &|_| 0,
        };
        let mesh = |brook: BlockId| {
            let chunk = Chunk::from_fn(|x, y, _| match (x, y) {
                (_, 0) => stone,
                (..=7, 1) => lake,
                (_, 1) => brook,
                _ => BlockId::AIR,
            });
            chunk.build_node_mesh(&ctx)
        };
        let widest = |mesh: &Mesh| mesh.vertices.iter().map(|v| v.x()).max();
        let (still, running) = (mesh(lake), mesh(runs));
        assert!(!still.runs && running.runs);
        assert_eq!(widest(&still.water), Some(16));
        assert_eq!(widest(&running.water), Some(8), "the lake's faces alone");
    }

    /// Drops jump up at the foot of a fall, the higher the fall the higher, and
    /// over its lip by as much as it is deep: once a block of its edge, on the
    /// edge itself.
    #[test]
    fn drops_jump_up_at_a_falls_foot_and_over_its_lip() {
        for (rise, blocks) in [(2, 2), (3, 3), (4, 4), (7, 4)] {
            let mesh = laid(steps(rise));
            let quads = quads(&mesh);
            let edges: BTreeSet<_> = quads
                .iter()
                .filter(|q| q[0].1.face() == Face::PosX)
                .flat_map(|[low, _, _, high]| [low.0, high.0])
                .collect();
            let (mut feet, mut lips) = (0i32, 0i32);
            for splash in &mesh.splashes {
                assert_eq!(splash.looks, 0, "down the steps");
                let [x, y, z] = splash.at;
                assert_eq!([x.rem_euclid(16), z], [0, 5 * 16 + 8]);
                match splash.kind {
                    SplashKind::Foot { blocks: fall } => {
                        assert_eq!(fall, blocks, "steps of {rise}");
                        feet += 1;
                    }
                    SplashKind::Lip { half_blocks } => {
                        // From the bent lip to the water a step lower.
                        let deep = (16 * rise - BEND_16THS) / 8;
                        let known = rise < 7;
                        let near = half_blocks.is_some_and(|h| (h as i32 - deep).abs() <= 1);
                        assert_eq!(near, known, "{half_blocks:?} for {rise}");
                        lips += 1;
                    }
                }
                assert!(edges.contains(&[x, y, 6 * 16]), "{splash:?} on no edge");
            }
            // One of each a step, however many rows its wall has. What the
            // chunk holds of the first and the last is only the one or the
            // other.
            assert!(feet > 0 && lips > 0, "steps of {rise}: {feet}, {lips}");
            assert!((feet - lips).abs() <= 1, "{rise}: {feet}, {lips}");
        }
    }

    /// Nothing splashes where the water is one sheet, nor round the rim of one
    /// on open ground, nor in a lake: not over steps of a block, not where
    /// water poured on the flat ends.
    #[test]
    fn no_drops_where_nothing_falls() {
        assert_eq!(laid(steps(1)).splashes, []);
        assert_eq!(laid(poured).splashes, []);
        // Thick water over a step of one block, thin water under it: a wall
        // between the two, and no fall.
        let step = laid(|[x, y, z]| match (y, x) {
            _ if z != 5 => "stone",
            (..=3, _) | (4, ..=7) => "stone",
            (5, ..=7) => "1",
            (4, _) => "7",
            _ => "",
        });
        let wall = |q: &[([i32; 3], Vertex); 4]| q[0].1.face() == Face::PosX;
        assert!(quads(&step).iter().any(wall));
        assert_eq!(step.splashes, []);
        // Of the lake with its fall the foot of the one fall, on its three open
        // sides, and its lip and the edge to either side of it: nothing along
        // the brook that leads there.
        let mesh = laid(lake_and_fall);
        assert!(mesh.splashes.iter().all(|s| s.at[0] >= 8 * 16));
        let foot = |s: &&Splash| matches!(s.kind, SplashKind::Foot { .. });
        let feet = mesh.splashes.iter().filter(foot).count();
        assert_eq!([feet, mesh.splashes.len() - feet], [3, 5]);
    }

    /// Water that comes down on bare stone splashes there, before it has run on.
    #[test]
    fn it_splashes_on_stone() {
        let mesh = laid(|p| match p {
            [_, ..=3, _] => "stone",
            // A ledge that it falls past.
            [6, 6, 5] => "stone",
            [5, 4..=9, 5] => "falls",
            _ => "",
        });
        let (feet, lips): (Vec<Splash>, Vec<Splash>) = mesh.splashes.iter().partition(|s| {
            s.kind
                == SplashKind::Foot {
                    blocks: HIGHEST_FALL,
                }
        });
        // The top of a fall is a lip too.
        assert_eq!((feet.len(), lips.len()), (4, 4));
        let feet: BTreeSet<_> = feet.iter().map(|s| (s.at, s.looks)).collect();
        let on = |x: i32, z: i32, looks| ([x, 4 * 16, z], looks);
        let all = [on(96, 88, 0), on(88, 96, 1), on(80, 88, 2), on(88, 80, 3)];
        assert_eq!(feet, all.into());
    }

    /// The eight ways, and none.
    #[test]
    fn it_runs_the_nearest_of_eight_ways() {
        let ways = [
            [9, 1],
            [5, 4],
            [1, 9],
            [-4, 5],
            [-9, 0],
            [-5, -5],
            [0, -3],
            [6, -4],
        ];
        for (way, to) in (1..).zip(ways) {
            assert_eq!(compass(to), way, "{to:?}");
            let [x, z] = crate::water::FLOW[way as usize];
            assert!(x * to[0] as f32 + z * to[1] as f32 > 0.0);
        }
        assert_eq!(compass([0, 0]), 1);
    }
}
