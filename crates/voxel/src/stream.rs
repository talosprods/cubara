//! Water that runs by the rule (`docs/WATER_FLOW.md` section 4): the faces of
//! a chunk's flowing and falling blocks, as one sheet over the ground.
//!
//! **A corner belongs to all the blocks round it.** How high the water stands
//! there, how much it runs, foams and thins out is asked of the corner and
//! never of a block (section 7.2), so neighbours meet without a step and down a
//! slope of one-block steps the water is one slanting sheet. Only where it
//! drops further than a block does a wall stand between the two.
//!
//! Water that stands is not laid here: the greedy pass merges it as it did
//! before water could run (`voxel.rs`), and this one ends on its level.

use std::cell::Cell;

use crate::mesh::{Face, Mesh, Vertex};
use crate::registry::{BlockRegistry, FluidState};
use crate::voxel::WATER_SURFACE_DROP_16THS;
use crate::{BlockId, Chunk};

const SIZE: i32 = Chunk::SIZE as i32;
/// How far past its chunk's sides, and over and under it, a sheet asks for
/// blocks. A change there is a change of the sheet.
pub const ASIDE: i32 = 2;
pub const ABOVE: i32 = 5;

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
/// How much it runs on the flat. Little: there its way turns by 45 degrees
/// from block to block, and strong streaks show every turn as parquet.
const FLAT_RUN: u32 = 2;
const FOAM_UNDER_LIP: [u32; 4] = [4, 3, 2, 2];
const FOAM_OVER_FOOT: [u32; 4] = [9, 5, 3, 2];

/// Whether `state` is that of water this module lays.
pub fn runs(state: Option<FluidState>) -> bool {
    matches!(state, Some(FluidState::Flowing(_) | FluidState::Falling))
}

/// What a cell is to the water beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Is {
    Open,
    Solid,
    /// Water, `full` sixteenths high when none stands on it.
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
    run: u32,
    foam: u32,
    thin: u32,
}

/// The chunk's cells and those round it, each asked once.
struct Cells<'a, F> {
    registry: &'a BlockRegistry,
    block: F,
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
                runs: false,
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
            run: WALL_RUN,
            foam,
            thin: 0,
        }
    }

    /// Which way the water in `p` runs over the ground, 1 to 8 as
    /// [`FLOW`](crate::water::FLOW) counts them: where it and the surfaces
    /// round it pull together ([`pull`](Self::pull)), each no further up or
    /// down than a block for every block aside. By its own pull alone, on
    /// steps that kink, a block turned another way than the next one, and the
    /// streaks were a herringbone.
    fn way(&self, p: [i32; 3]) -> u32 {
        let Some(own) = self.top(p) else {
            return compass(self.pull(p));
        };
        let round = (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| [dx, dz]));
        let pulls = round.filter_map(|[dx, dz]: [i32; 2]| {
            let far = dx.abs() + dz.abs();
            (0..=far)
                .flat_map(|up| [p[1] - up, p[1] + up])
                .map(|y| [p[0] + dx, y, p[2] + dz])
                .find(|&q| self.top(q).is_some_and(|t| (t - own).abs() <= 16 * far))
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

    /// Lay the faces of the water in `p`.
    fn faces(&self, p: [i32; 3], water: &mut Mesh) {
        let [x, y, z] = p;
        let top = self.top(p);
        let below = self.at([x, y - 1, z]);
        if let Some(of) = top {
            let corners = [[0, 0], [0, 1], [1, 1], [1, 0]].map(|[dx, dz]| {
                let at = [x + dx, z + dz];
                (at, self.corner(at, of))
            });
            push(water, Face::PosY, self.way(p), corners);
        }
        // Water in the air, for the moment before it has fallen on.
        if below == Is::Open {
            let corners = [[0, 0], [1, 0], [1, 1], [0, 1]].map(|[dx, dz]| {
                let at = [x + dx, z + dz];
                (at, self.wall([x, z], [x, z], y))
            });
            push(water, Face::NegY, self.way(p), corners);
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
        for (face, [dx, dz], a, b, looks) in sides {
            let out = [x + dx, y, z + dz];
            if self.at(out) == Is::Solid || (self.wet(out) && self.top(out).is_none()) {
                continue;
            }
            let ground = self.at([out[0], y - 1, out[2]]) == Is::Solid;
            // The surface beside, in this row or just under it.
            let beside = self
                .top(out)
                .or_else(|| (!self.wet(out)).then(|| self.top([out[0], y - 1, out[2]]))?);
            let [low_a, low_b, high_a, high_b] = [(a, false), (b, false), (a, true), (b, true)]
                .map(|([ax, az], upper)| {
                    let at = [x + ax, z + az];
                    let own = match top {
                        Some(of) => self.corner(at, of),
                        None => self.wall([x, z], [out[0], out[2]], y + 1),
                    };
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
                push(water, face, looks, [low_a, low_b, high_b, high_a]);
            }
        }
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

/// One quad, its corners to the left round it as seen from outside, split
/// where that bends it least.
fn push(water: &mut Mesh, face: Face, way: u32, corners: [([i32; 2], Corner); 4]) {
    let start = water.vertices.len() as u32;
    for ([x, z], corner) in corners {
        let lattice = (corner.high + 15).div_euclid(16).max(0);
        // A surface a little under the chunk's floor: the next chunk's sheet
        // meets it there.
        let drop = (lattice * 16 - corner.high).clamp(0, 15);
        water.vertices.push(
            Vertex::new(x as u32, lattice as u32, z as u32, 3, face, 0, 0, 0)
                .with_drop(drop as u32)
                .with_flow(way, SPEED)
                .with_foam(corner.foam)
                .with_run(corner.run)
                .with_thin(corner.thin),
        );
    }
    let bends = |a: usize, b: usize| (corners[a].1.high - corners[b].1.high).abs();
    let split = if bends(0, 2) <= bends(1, 3) {
        [0, 1, 2, 0, 2, 3]
    } else {
        [1, 2, 3, 1, 3, 0]
    };
    water.indices.extend(split.map(|corner| start + corner));
}

/// Add to `water`, the mesh of a chunk's water that stands, the faces of all
/// its water that runs. `block` answers for every cell of the chunk and for
/// those up to [`ASIDE`] beside and [`ABOVE`] over and under it.
pub fn lay(water: &mut Mesh, registry: &BlockRegistry, block: impl Fn([i32; 3]) -> BlockId) {
    let across = (SIZE + 2 * ASIDE) as usize;
    let rows = (SIZE + 2 * ABOVE) as usize;
    let cells = Cells {
        registry,
        block,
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
    use std::collections::BTreeMap;

    fn registry() -> BlockRegistry {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
        BlockRegistry::load(&dir).expect("the game's own blocks")
    }

    /// The faces of the running water of a world where `name` says what each
    /// block is: `""` air, `"stone"`, or a state of water.
    fn laid(name: impl Fn([i32; 3]) -> &'static str) -> Mesh {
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
        lay(&mut water, &registry, |p| {
            ids.get(name(p)).copied().unwrap_or(BlockId::AIR)
        });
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
            assert_eq!(quad[0].1.flow(), (1, SPEED));
            for ([x, y, z], _) in quad {
                let first = *high.entry((*x, *z)).or_insert(*y);
                assert_eq!(first, *y, "a step at {x}, {z}");
            }
        }
        let at = |x: i32| high[&(x * 16, 5 * 16)];
        for x in 2..12 {
            assert_eq!(at(x) - at(x + 1), 16, "it slants as the steps do");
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
        let ways: Vec<u32> = tops.map(|q| q[0].1.flow().0).collect();
        assert_eq!(ways, [1; 3 * SIZE as usize]);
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
        for top in tops {
            // Its first corner is its block's own.
            let side = (top[0].0[0] / 16 - 5).signum();
            let way = [4, 3, 2][(side + 1) as usize];
            assert_eq!(top[0].1.flow().0, way, "at {:?}", top[0].0);
            asked[(side + 1) as usize] += 1;
        }
        // Ten blocks a half, and the last of each is dry.
        assert_eq!(asked, [9, 6, 9]);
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
