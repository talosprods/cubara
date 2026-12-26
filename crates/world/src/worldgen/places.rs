//! Places for the tests to stand on, **found by rule from the generator**, never
//! written down as coordinates: the maps put the sea, the mountains and the
//! cliffs wherever the seed says, so a test that wants dry land, a steep
//! flank or a coast asks for one and gets the nearest to the origin, in a fixed
//! order (rings of a lattice outward), the same on every machine.
//!
//! **Found on the land before the rivers** ([`WorldGen::plane_height`], #354):
//! the heights a search compares are the maps' plane, not the ground a river
//! climbs from and cuts. So a place is where it was before the rivers were in
//! the blocks, a gorge's wall is not taken for a face of rock, and
//! a search costs what it did: a column asked alone reads the river lines round
//! it, which a ring search of thousands of columns cannot afford (the rock
//! world's mountain took 294 s in release over the carved ground, 8.5 s over the
//! plane). What needs the real columns still reads them: a pit (a cave under
//! the surface), an eye's height, a river's place. A test then reads the real
//! ground at the place it is given.

use std::collections::BTreeMap;

use super::biome::BiomeId;
use super::climate::Climate;
use super::cracks::{apart2, Piece, BLOCK, WHOLE};
use super::hydro::{Hydro, Near, PiecePoint};
use super::map::lakes::{Lake, LAKE_REACH};
use super::map::node::wet_state;
use super::map::rock::fault;
use super::map::steepness::Steepness;
use super::sinkholes::Sinkhole;
use super::{Column, WorldGen, GROUND_DIRECTIONS, SEA_LEVEL};

/// The height a search compares at `(x, z)`: the land before the rivers.
fn height(gen: &WorldGen, x: i32, z: i32) -> i32 {
    gen.plane_height(x, z)
}

/// Columns of the lattice `step` blocks apart, in rings out from the origin
/// (up to `rings`), each ring in a fixed order.
pub fn rings(step: i32, rings: i32) -> impl Iterator<Item = (i32, i32)> {
    (0..=rings).flat_map(move |r| {
        (-r..=r).flat_map(move |k| {
            let cells = if r == 0 {
                vec![(0, 0)]
            } else {
                vec![(k, -r), (k, r), (-r, k), (r, k)]
            };
            cells
                .into_iter()
                .map(move |(i, j)| (i * step, j * step))
                .collect::<Vec<_>>()
        })
    })
}

/// How much the land varies within 64 blocks of a column: the highest and
/// lowest of a 5 x 5 lattice of 16, apart (before the rivers, as every search).
pub fn relief(gen: &WorldGen, x: i32, z: i32) -> i32 {
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for dz in (-32..=32).step_by(16) {
        for dx in (-32..=32).step_by(16) {
            let h = height(gen, x + dx, z + dz);
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    hi - lo
}

/// Whether a column and the ground round it (a 64-block lattice of 9) is dry
/// land, `margin` above the sea.
pub fn is_inland(gen: &WorldGen, x: i32, z: i32, margin: i32) -> bool {
    (-64..=64).step_by(64).all(|dz| {
        (-64..=64)
            .step_by(64)
            .all(|dx| height(gen, x + dx, z + dz) >= SEA_LEVEL + margin)
    })
}

/// The dry land nearest the origin that lies inland (a lattice of 64 blocks):
/// where a test that wants "ordinary ground" stands.
pub fn dry_land(gen: &WorldGen) -> (i32, i32) {
    rings(64, 4000)
        .find(|&(x, z)| is_inland(gen, x, z, 6))
        .expect("the seed has dry land")
}

/// The first place, nearest the origin on a lattice of `step`, whose ground
/// varies by at least `relief` within 64 blocks and which lies inland.
pub fn steep_place(gen: &WorldGen, step: i32, min_relief: i32) -> Option<(i32, i32)> {
    rings(step, 20_000 / step.max(1))
        .find(|&(x, z)| is_inland(gen, x, z, 6) && relief(gen, x, z) >= min_relief)
}

/// A coast, found by rule: the first column, nearest the origin on a lattice
/// of 64, whose ground stands 0 to 3 blocks over the sea and which has open
/// sea `reach` blocks off one way along an axis and dry land `reach` off the
/// opposite way. What a test of water at the shore stands on.
pub fn coast(gen: &WorldGen, reach: i32) -> (i32, i32) {
    rings(64, 4000)
        .find(|&(x, z)| {
            let h = height(gen, x, z);
            (SEA_LEVEL..=SEA_LEVEL + 3).contains(&h)
                && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dz)| {
                    height(gen, x + dx * reach, z + dz * reach) < SEA_LEVEL - 2
                        && height(gen, x - dx * reach, z - dz * reach) > SEA_LEVEL + 3
                })
        })
        .expect("the seed has a coast")
}

/// Where the land field changes its sign on the way from the origin to each place that has
/// the other one, the nearest first (square rings of 512 blocks, then a bisection): the
/// coasts to within a node or two. No region is made for it: the sea may be tens of
/// kilometres away, or the origin itself under it (#350).
pub(crate) fn coasts(gen: &WorldGen) -> impl Iterator<Item = (i32, i32)> + '_ {
    let sea = move |x: i32, z: i32| gen.maps().land_field(f64::from(x), f64::from(z)).0 < 0.0;
    let origin_is_sea = sea(0, 0);
    let ring = |r: i32| (-r..=r).flat_map(move |z| (-r..=r).map(move |x| (r, x, z)));
    (1..=160)
        .flat_map(ring)
        .filter(|&(r, x, z)| x.abs().max(z.abs()) == r)
        .map(|(_, x, z)| (x * 512, z * 512))
        .filter(move |&(x, z)| sea(x, z) != origin_is_sea)
        .map(move |mut far| {
            // (0, 0) has the origin's sign, `far` the other: bisect.
            let mut near = (0, 0);
            for _ in 0..12 {
                let mid = ((near.0 + far.0) / 2, (near.1 + far.1) / 2);
                if sea(mid.0, mid.1) == origin_is_sea {
                    near = mid;
                } else {
                    far = mid;
                }
            }
            far
        })
}

/// Which of the generator's waters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Water {
    Sea,
    Lake,
    River,
}

impl Water {
    /// What stands or runs in `column`, if it is not dry.
    pub fn of(column: Column) -> Option<Self> {
        Some(match (column.flow, column.water_top?) {
            (0, SEA_LEVEL) => Self::Sea,
            (0, _) => Self::Lake,
            _ => Self::River,
        })
    }
}

/// **Where the tests of water stand**: the sea, the lake or the river nearest the origin,
/// as the last column of it with dry land beside. The maps say where to look, from a map
/// level coarse enough that it takes a test under 0.3 s however far that is (beside the
/// first column of a new seed, which takes whoever asks for it 3 s), and the columns there
/// whether it is so.
///
/// A lake is one of map level 1 or 0 (360 blocks across and more) and a river one that map
/// level 2 has: a pond or a brook may lie nearer, and has no room for what a test digs. The
/// river's bed lies four blocks over the sea or more, off the flat before its mouth.
pub fn shore(gen: &WorldGen, of: Water) -> [i32; 2] {
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    let from_origin = |[x, z]: [f64; 2]| x * x + z * z;
    // Points of the rivers of one map level in a square, the nearest to the origin first.
    let wet = |level: usize, [x, z]: [f64; 2], far: f64| {
        let mut near = Near::default();
        let (min, max) = ([x - far, z - far], [x + far, z + far]);
        hydro.near_area_of_level(min, max, level, &mut near);
        let points = near.pieces().flat_map(|(_, points)| points);
        let wet = points.filter(|p| p.state == wet_state::WET && p.bed >= 4 * 256);
        let mut wet: Vec<[f64; 2]> = wet.map(|p| [p.x, p.z]).collect();
        wet.sort_by(|&a, &b| from_origin(a).total_cmp(&from_origin(b)));
        wet
    };
    let found = match of {
        Water::Sea => coasts(gen).find_map(|(x, z)| {
            let mut round = rings(8, 12).map(|(dx, dz)| [x + dx, z + dz]);
            round.find_map(|at| last_of(gen, of, at, 128))
        }),
        Water::Lake => {
            hydro.lakes_area([-65_536.0; 2], [65_536.0; 2], 2_048, &mut near);
            let mut lakes: Vec<&Lake> = near.lakes().iter().filter(|l| !l.dry).collect();
            lakes.sort_by(|a, b| from_origin([a.x, a.z]).total_cmp(&from_origin([b.x, b.z])));
            let mut lakes = lakes.into_iter();
            lakes.find_map(|l| last_of(gen, of, block([l.x, l.z]), (LAKE_REACH * l.r) as i32))
        }
        Water::River => rings(16_384, 4)
            .flat_map(|(x, z)| wet(2, [f64::from(x), f64::from(z)], 8_192.0))
            .flat_map(|at| wet(3, at, 512.0))
            .find_map(|at| last_of(gen, of, block(at), 64)),
    };
    found.unwrap_or_else(|| panic!("no {of:?} round the origin of seed {}", gen.seed()))
}

/// The column a place lies in.
fn block(at: [f64; 2]) -> [i32; 2] {
    at.map(|v| v.floor() as i32)
}

/// The last column of the water `of` on a way straight from `at`, if one of the four comes
/// from that water onto dry land within `reach` blocks.
fn last_of(gen: &WorldGen, of: Water, [x, z]: [i32; 2], reach: i32) -> Option<[i32; 2]> {
    GROUND_DIRECTIONS.into_iter().find_map(|[dx, dz]| {
        let along = |k: i32| [x + dx * k, z + dz * k];
        let water = |k: i32| {
            let [x, z] = along(k);
            Water::of(gen.column(x, z))
        };
        let wet = (0..reach).take_while(|&k| water(k) == Some(of)).count() as i32;
        (wet > 0 && water(wet).is_none()).then(|| along(wet - 1))
    })
}

/// A line of `columns` columns along z, at an `x` that is a multiple of 16,
/// that crosses a coast: the nearest to the origin on a lattice of 128 where
/// at least 100 of them are open sea (a body of water to tell the far water
/// from the voxels' by) and at least 400 are dry land. Returns `(x, z0)`.
pub fn coast_line(gen: &WorldGen, columns: i32) -> (i32, i32) {
    rings(128, 200)
        .map(|(x, z)| (x.div_euclid(16) * 16, z - columns / 2))
        .find(|&(x, z0)| {
            let (mut sea, mut dry) = (0, 0);
            for z in (z0..z0 + columns).step_by(4) {
                let h = height(gen, x, z);
                sea += (h < SEA_LEVEL - 3) as i32 * 4;
                dry += (h > SEA_LEVEL + 3) as i32 * 4;
            }
            sea >= 100 && dry >= 400
        })
        .expect("the seed has a coast to cross")
}

/// The first column, nearest the origin on a lattice of `step`, with a step
/// of at least `min_step` blocks to the column beside it. `None` where the ground
/// has none within `rings` rings: the game's, whose cliffs are a [`face`].
fn cliff(gen: &WorldGen, step: i32, rings_out: i32, min_step: i32) -> Option<(i32, i32)> {
    rings(step, rings_out).find(|&(x, z)| {
        let h = height(gen, x, z);
        // Dry round it for the 16-block windows the tests count in (a cliff
        // on a coast is not inland, which a 64-block rule would ask).
        (-16..=16).step_by(8).all(|dz| {
            (-16..=16)
                .step_by(8)
                .all(|dx| height(gen, x + dx, z + dz) > SEA_LEVEL + 6)
        }) && ((height(gen, x + 1, z) - h).abs() >= min_step
            || (height(gen, x, z + 1) - h).abs() >= min_step)
    })
}

/// The middle of the canyon nearest the origin, of those whose cells lie round it; `None` where
/// there is none. Its walls are the sheer cliffs of the game's land: up to 72 blocks from one
/// column to the next, where the ground round the highest summit has 16 at most.
pub fn canyon(gen: &WorldGen) -> Option<[i32; 2]> {
    let cells = (0..25).map(|k| (k % 5 - 2, k / 5 - 2));
    let plans = cells.filter_map(|(i, j)| gen.maps().canyon_cell(i, j));
    let middles = plans.flat_map(|plan| {
        let middle = |stretch: &[[f64; 2]]| stretch[stretch.len() / 2].map(|v| v as i32);
        let middles = plan.canyons.iter().map(|canyon| middle(&canyon.stretch));
        middles.collect::<Vec<_>>()
    });
    middles.min_by_key(|at| at.iter().map(|&v| i64::from(v).pow(2)).sum::<i64>())
}

/// How many columns in a row a [`face`] is measured over, and what they climb at the least:
/// more than fifty degrees. (On the game's land of five seeds the [`steepest`] climb 14 to 16
/// blocks; with no rock in the land's climb they climb 5 to 7.)
pub const FACE: [i32; 2] = [8, 11];

/// **A face of rock**: the [`steepest`] flank of the mountains, where it is one. On land that
/// has no rock in its climb, the picture tests' for one, the nearest step of five blocks.
/// `None` where there is neither.
pub fn face(gen: &WorldGen) -> Option<(i32, i32)> {
    if gen.on_test_land() || gen.maps().steepness().rock().is_none() {
        return cliff(gen, 32, 250, 5);
    }
    let (climb, at) = steepest(gen);
    (climb >= FACE[1]).then_some(at)
}

/// Where the ground climbs the most over the columns of a [`FACE`], and by how much: of the
/// lines down from the highest summits ([`peaks`]), 800 blocks each way along the axes. The
/// hard layers of the rock make the faces (P3 §12.15), and they run round a mountain: a line
/// down from its top crosses them.
///
/// Not beside a fault, where the rock on one side lies tens of blocks higher than on the
/// other: a rule of ours that is wrong there makes a false slope. The step of five blocks
/// that the tests asked of this land before stood nowhere else (#357).
pub fn steepest(gen: &WorldGen) -> (i32, (i32, i32)) {
    const ROUND: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    let throw = |x: i32, z: i32| fault(gen.maps().seed(), x.into(), z.into(), 32.0).1;
    let whole = |(x, z): (i32, i32)| {
        let here = throw(x, z);
        let near = |(dx, dz): (i32, i32)| (throw(x + 64 * dx, z + 64 * dz) - here).abs() < 1.0;
        ROUND.into_iter().all(near)
    };
    let mut best = (0, (0, 0));
    for (x, z) in peaks(gen, 8) {
        for (dx, dz) in ROUND {
            let at = |k: i32| (x + k * dx, z + k * dz);
            let line: Vec<i32> = (0..=800).map(|k| height(gen, at(k).0, at(k).1)).collect();
            for k in FACE[0]..=800 {
                let climb = (line[k as usize] - line[(k - FACE[0]) as usize]).abs();
                let middle = at(k - FACE[0] / 2);
                if climb > best.0 && whole(middle) {
                    best = (climb, middle);
                }
            }
        }
    }
    best
}

/// The `n` highest summits on a lattice of 64 within 9.6 km: columns higher
/// than the eight round them at 64, inland, highest first. Where a cell
/// holds a summit (a coarse cell's top rule) is found only on such ground.
pub fn peaks(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
    let h = |x: i32, z: i32| height(gen, x, z);
    let mut found: Vec<(i32, i32, i32)> = rings(64, 150)
        .filter(|&(x, z)| {
            (-1..=1).all(|dz| {
                (-1..=1).all(|dx| (dx, dz) == (0, 0) || h(x + dx * 64, z + dz * 64) < h(x, z))
            }) && is_inland(gen, x, z, 6)
        })
        .map(|(x, z)| (h(x, z), x, z))
        .collect();
    found.sort_unstable_by(|a, b| b.cmp(a));
    found.into_iter().take(n).map(|(_, x, z)| (x, z)).collect()
}

/// The first `n` places nearest the origin where the sky sees a floor under a column's
/// surface. What the tests of a pit's walls and floors stand on. In the game the
/// sinkholes have them, one place to each: a cave opens columns in its wall. (Fewer than
/// `n`, where fewer lie as near as the first: [`NEAR`].) The picture tests' land has the
/// wide pits of its own caves, on a lattice of 16: such a column with the eight round it
/// at 4 blocks the same.
pub fn pits(gen: &WorldGen, n: usize) -> Vec<(i32, i32)> {
    if gen.cracks.is_some() || !gen.on_test_land() {
        let opened = |far| -> Vec<_> {
            let holes = sinkholes_within(gen, far).into_iter();
            let columns = holes.filter_map(|hole| opened_the_deepest(gen, &hole));
            columns.take(n).collect()
        };
        let mut found = NEAR.into_iter().map(opened);
        return found.find(|found| !found.is_empty()).unwrap_or_default();
    }
    let pit = |x: i32, z: i32| {
        let c = gen.column(x, z);
        c.top < c.surface
    };
    // Inland only (a sea floor is not a pit of the ground, and nothing of it
    // morphs): coarse lattice of 128 first, then the fine one of 16 round it.
    rings(128, 150)
        .filter(|&(x, z)| is_inland(gen, x, z, 6))
        .flat_map(|(cx, cz)| {
            (-64..=64)
                .step_by(16)
                .flat_map(move |dz| (-64..=64).step_by(16).map(move |dx| (cx + dx, cz + dz)))
        })
        .filter(|&(x, z)| (-1..=1).all(|dz| (-1..=1).all(|dx| pit(x + dx * 4, z + dz * 4))))
        .take(n)
        .collect()
}

/// The ground the tests of coarse risers stand on: a face of rock ([`face`]) where the
/// world has one, else the steepest slope that has 40, 20 or 10 blocks of relief
/// within 64.
pub fn mountain(gen: &WorldGen) -> (i32, i32) {
    // Dry for 96 blocks each way: the windows of nodes the tests count in are
    // up to 128 wide, and a seabed's top is soil (no grass under water, the owner's rule; soil is #350's placeholder).
    let dry = |x: i32, z: i32| {
        (-96..=96).step_by(32).all(|dz| {
            (-96..=96)
                .step_by(32)
                .all(|dx| height(gen, x + dx, z + dz) > SEA_LEVEL + 6)
        })
    };
    face(gen)
        .or_else(|| {
            [40, 20, 10].into_iter().find_map(|min| {
                rings(128, 150).find(|&(x, z)| dry(x, z) && relief(gen, x, z) >= min)
            })
        })
        .expect("ground that rises")
}

/// The two eyes of the acceptance tour, found by rule: on the highest peak
/// near the origin (`peaks`), and at the foot of the steepest face beside it
/// (the lowest column within 40 blocks of the most uneven place within 800 of
/// the peak, on a lattice of 32). Eye height is the ground's and 1.62 (the
/// real ground's, rivers and all).
pub fn tour_eyes(gen: &WorldGen) -> [[f32; 3]; 2] {
    let (px, pz) = peaks(gen, 1)[0];
    let steepest = rings(32, 25)
        .map(|(dx, dz)| (px + dx, pz + dz))
        .filter(|&(x, z)| is_inland(gen, x, z, 6))
        .max_by_key(|&(x, z)| relief(gen, x, z))
        .expect("ground beside the peak");
    let foot = (-40..=40)
        .step_by(8)
        .flat_map(|dz| {
            (-40..=40)
                .step_by(8)
                .map(move |dx| (steepest.0 + dx, steepest.1 + dz))
        })
        .min_by_key(|&(x, z)| height(gen, x, z))
        .expect("a foot");
    let eye = |(x, z): (i32, i32)| {
        [
            x as f32 + 0.5,
            gen.surface_height(x, z) as f32 + 1.62,
            z as f32 + 0.5,
        ]
    };
    [eye((px, pz)), eye(foot)]
}

/// On the picture tests' land, a pit floor at the top row of a level-0 node whose chunk row is even (so
/// that its level-1 parent has it in its lower half, as the low flight's
/// does): five columns in a row along x at one `z`, whose floor is `y`
/// with `y % 32 == 15` and whose sky sees that floor (a pit under an open
/// sky). The nearest to the origin by `pits`' lattice. Returns
/// `(x0, y, z)` for the columns `x0..x0 + 5`.
pub fn pit_floor(gen: &WorldGen) -> Option<(i32, i32, i32)> {
    for (px, pz) in pits(gen, 400) {
        for z in pz - 24..=pz + 24 {
            for x0 in px - 24..=px + 24 {
                let first = gen.column(x0, z);
                let y = first.top;
                // In one chunk, an even one along x and an odd one along z:
                // the low flight's floor was in chunk (22, 0, 5).
                let (cx, cz) = (x0.div_euclid(16), z.div_euclid(16));
                if first.top >= first.surface
                    || y.rem_euclid(32) != 15
                    || x0.rem_euclid(16) > 11
                    || cx.rem_euclid(2) != 0
                    || cz.rem_euclid(2) != 1
                {
                    continue;
                }
                if (1..5).all(|k| {
                    let c = gen.column(x0 + k, z);
                    c.top == y && c.top < c.surface
                }) {
                    return Some((x0, y, z));
                }
            }
        }
    }
    None
}

/// A gallery along a crack in the rock (`docs/CAVES.md`), found by rule: the first in
/// the kilometre round the origin that lies well under the sea's level, has a common
/// size, climbs three blocks or more and goes on at both its ends. Its floor a fifth of
/// the way along its line, and four fifths.
pub fn gallery(gen: &WorldGen) -> Option<[[f64; 3]; 2]> {
    let (min, max) = ([-500, SEA_LEVEL - 100, -500], [500, SEA_LEVEL - 40, 500]);
    let pieces = gen.cracks_over(gen.cracks.as_ref()?, min, max);
    let gallery = pieces.pieces().find_map(|(_, piece)| match *piece {
        Piece::Passage {
            line,
            floors: [a, b],
            wide: 4..=6,
            high: 4..=5,
            shut: [false, false],
        } if (a - b).abs() >= 3 => Some((line, *piece)),
        _ => None,
    });
    let (line, piece) = gallery?;
    Some([1, 4].map(|fifths| {
        let at = line.at(line.length() * fifths / 5);
        let [x, z] = at.map(|v| v as f64 / 16.0);
        let rows = piece.rows(x.floor() as i32, z.floor() as i32, WHOLE);
        [x, f64::from(rows.start), z]
    }))
}

/// Where a cave opens in a wall, found by rule: the nearest column to `at`, within `reach`
/// blocks, with two rows of a cave open to the air beside it. The lowest of its open blocks,
/// and the way out.
pub fn mouth(gen: &WorldGen, at: [i32; 2], reach: i32) -> Option<([i32; 3], [i32; 2])> {
    mouths(gen, at, reach, 0).next()
}

/// The [`mouth`]s in walls of `high` blocks or more, the nearest first, each 48 blocks or more
/// from those before it.
pub fn mouths(
    gen: &WorldGen,
    [x, z]: [i32; 2],
    reach: i32,
    high: i32,
) -> impl Iterator<Item = ([i32; 3], [i32; 2])> {
    let far = reach + 1;
    let gen = gen.tiled([x - far, z - far], [x + far, z + far]);
    let mut found: Vec<[i32; 2]> = vec![];
    rings(1, reach).filter_map(move |(dx, dz)| {
        let (x, z) = (x + dx, z + dz);
        let top = gen.surface_height(x, z);
        let beside = |[dx, dz]: [i32; 2]| (gen.surface_height(x + dx, z + dz), [dx, dz]);
        let (low, out) = GROUND_DIRECTIONS.map(beside).into_iter().min()?;
        let is_near = |f: &[i32; 2]| (f[0] - x).abs().max((f[1] - z).abs()) < 48;
        if top - low < high || found.iter().any(is_near) {
            return None;
        }
        let is_open = |y: i32| !gen.solid_on(x, y, z, top);
        let floor = (low + 1..top - 2).find(|&y| is_open(y) && is_open(y + 1))?;
        found.push([x, z]);
        Some(([x, floor, z], out))
    })
}

/// Where the land has sunk into a cave, found by rule: the nearest to the origin.
pub fn sinkhole(gen: &WorldGen) -> Option<Sinkhole> {
    let nearest = |far| sinkholes_within(gen, far).into_iter().next();
    NEAR.into_iter().find_map(nearest)
}

/// How far from the origin sinkholes are looked for, one after the other until there are
/// some: the first circle, with all that decides them, lies in the four regions of the
/// maps that meet at the origin.
const NEAR: [i32; 3] = [1_024, 2_048, 4_096];

/// Those within so many blocks of the origin, the nearest first.
fn sinkholes_within(gen: &WorldGen, far: i32) -> Vec<Sinkhole> {
    let way = |hole: &Sinkhole| apart2([0; 2], hole.mouth);
    let mut holes = gen.sinkholes([-far; 2], [far; 2]);
    holes.retain(|hole| way(hole) <= (i64::from(far) * BLOCK).pow(2));
    holes.sort_by_key(way);
    holes
}

/// The column in the wall of a sinkhole that its cave opens the deepest, if it opens one.
fn opened_the_deepest(gen: &WorldGen, hole: &Sinkhole) -> Option<(i32, i32)> {
    let [x, z] = hole.mouth.map(|v| v.div_euclid(BLOCK) as i32);
    let gen = gen.tiled([x - 24, z - 24], [x + 24, z + 24]);
    let depth = |&(x, z): &(i32, i32)| {
        let column = gen.column(x, z);
        column.surface - column.top
    };
    let columns = (0..49 * 49).map(|k| (x - 24 + k % 49, z - 24 + k / 49));
    columns.max_by_key(depth).filter(|at| depth(at) > 0)
}

/// A stretch of river at least `2 * min_half_width` across, found by rule: the
/// nearest to the origin on a lattice of 1,024 blocks (squares of 1,024 asked of
/// the query), as the points of its line, every one a wet point of that width,
/// in order along the line, `None` if no square within `rings` has one.
#[cfg(test)]
pub(crate) fn wide_river(
    gen: &WorldGen,
    min_half_width: f32,
    rings_out: i32,
) -> Option<Vec<[f64; 2]>> {
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    for (x, z) in rings(1024, rings_out) {
        hydro.near_area(
            [f64::from(x), f64::from(z)],
            [f64::from(x + 1024), f64::from(z + 1024)],
            0,
            &mut near,
        );
        for (_, pts) in near.pieces() {
            let run: Vec<[f64; 2]> = pts
                .iter()
                .take_while(|p| p.state == 1 && p.half_width >= min_half_width)
                .map(|p| [p.x, p.z])
                .collect();
            if run.len() >= 6 {
                return Some(run);
            }
        }
    }
    None
}

/// A place a river runs by, found by rule: the first column, nearest the origin
/// on a lattice of 128, within `reach` blocks of a wet line of map level 3 whose
/// bed is at least 4 blocks over the sea. Where a test of rivers stands, and
/// the census of what light costs in quads (`examples/geometry_census.rs`).
pub fn river(gen: &WorldGen, reach: f64) -> Option<(i32, i32)> {
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    rings(128, 80).find(|&(x, z)| {
        hydro
            .nearest_river(f64::from(x), f64::from(z), reach, &mut near)
            .is_some()
            && gen.surface_height(x, z) >= SEA_LEVEL + 4
    })
}

// ── Where the grounds of a world with biomes show (`docs/BIOMES.md` §14) ────

/// Where a picture is taken from, and which way it looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    pub at: [f64; 3],
    pub look: [f32; 3],
}

impl Eye {
    /// `above` blocks over the ground of `(x, z)`, looking at `to`.
    fn over(gen: &WorldGen, (x, z): (i32, i32), above: f64, to: [f64; 3]) -> Self {
        let ground = gen.surface_height(x, z).max(SEA_LEVEL);
        let at = [
            f64::from(x) + 0.5,
            f64::from(ground) + 1.0 + above,
            f64::from(z) + 0.5,
        ];
        let look = std::array::from_fn(|a| (to[a] - at[a]) as f32);
        Eye { at, look }
    }
}

/// The sixteen ways a walker's eye is turned, as steps of about the same length.
const HEADINGS: [(i32, i32); 16] = [
    (10, 0),
    (9, 4),
    (7, 7),
    (4, 9),
    (0, 10),
    (-4, 9),
    (-7, 7),
    (-9, 4),
    (-10, 0),
    (-9, -4),
    (-7, -7),
    (-4, -9),
    (0, -10),
    (4, -9),
    (7, -7),
    (9, -4),
];

/// What a column shows to somebody who looks at it from the beach.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shows {
    Sand,
    Water,
    Land,
    /// Higher than the eye by so much that it hides what is behind it.
    Wall,
}

/// How much of a beach lies ahead of an eye on `(x, z)` turned to `(hx, hz)`,
/// and on which side its sea is (1 right of the eye, -1 left): the sand is in
/// front of the eye, the water on one side and green land on the other. `None`
/// where it is not so. Counted in columns of a wedge as wide as the picture.
fn beach_view(
    shows: &mut impl FnMut(i32, i32) -> (Shows, i32),
    (x, z): (i32, i32),
    (hx, hz): (i32, i32),
) -> Option<(u32, i32)> {
    // Of the columns to the left, ahead and to the right: how many, and of
    // those how many of each kind.
    let mut count = [[0u32; 4]; 3];
    let (mut near, mut near_sand) = (0, 0);
    for d in [4, 7, 10, 14, 18, 23, 29, 36] {
        for quarter in -4..=4 {
            // `quarter` of the distance to the side: to 45 degrees each way.
            let side = d * quarter / 4;
            let at = (x + (hx * d - hz * side) / 10, z + (hz * d + hx * side) / 10);
            let (what, rise) = shows(at.0, at.1);
            // Nothing close by stands up in front of the eye.
            if d <= 10 && rise > 1 {
                return None;
            }
            count[(quarter.signum() + 1) as usize][what as usize] += 1;
            if d <= 18 && quarter.abs() <= 1 {
                near += 1;
                near_sand += u32::from(what == Shows::Sand);
            }
        }
    }
    let total: u32 = count.iter().flatten().sum();
    let sand: u32 = count.iter().map(|c| c[Shows::Sand as usize]).sum();
    let walls: u32 = count.iter().map(|c| c[Shows::Wall as usize]).sum();
    if walls * 16 > total || near_sand * 4 < near * 3 || sand * 3 < total {
        return None;
    }
    [1, -1].into_iter().find_map(|sea| {
        let wet = &count[(sea + 1) as usize];
        let dry = &count[(1 - sea) as usize];
        let (of_wet, of_dry): (u32, u32) = (wet.iter().sum(), dry.iter().sum());
        let water = wet[Shows::Water as usize];
        let land = dry[Shows::Land as usize];
        // A fifth of its side each, and more of either counts up to half.
        (water * 5 >= of_wet && land * 5 >= of_dry)
            .then(|| (sand + water.min(of_wet / 2) + land.min(of_dry / 2), sea))
    })
}

/// An eye on a beach: its score, the column it stands on, its heading, and on
/// which side the sea is.
type BeachEye = (u32, (i32, i32), (i32, i32), i32);

/// **A warm beach with room on it**, seen by somebody who walks on it: of the
/// coasts, the nearest with an eye on the sand, standing height, that looks
/// along the shore with the sand in front, the sea on one side and the land on
/// the other; and the same coast from 60 blocks up.
pub fn beach(gen: &WorldGen) -> Option<(Eye, Eye)> {
    let surfaces = gen.surfaces()?;
    let sand = |x: i32, z: i32| {
        let ground = surfaces.get(gen.surface_at(x, z));
        !ground.rock && ground.top == surfaces.sand()
    };
    let dry = |x: i32, z: i32| gen.surface_height(x, z) >= SEA_LEVEL;
    // A desert's shore is sand all over: the beach looked for is one with
    // something else behind it, and a desert's only where there is none.
    let green = |x: i32, z: i32| {
        gen.biome_at(x, z)
            .is_some_and(|b| surfaces.get(surfaces.of_biome(b)).top != surfaces.sand())
    };
    let coasts_with = [true, false]
        .into_iter()
        .flat_map(|behind| coasts(gen).take(400).map(move |c| (c, behind)));
    for ((cx, cz), behind) in coasts_with {
        // The land field's coast is a node or two off the blocks': look round.
        let stands: Vec<(i32, i32)> = rings(4, 24)
            .map(|(dx, dz)| (cx + dx, cz + dz))
            .filter(|&(x, z)| dry(x, z) && sand(x, z) && (!behind || green(x, z)))
            // A few blocks from the water: not on its edge.
            .filter(|&(x, z)| {
                GROUND_DIRECTIONS.iter().all(|&d| {
                    let (dx, dz) = (d[0] * 4, d[1] * 4);
                    dry(x + dx, z + dz)
                })
            })
            .take(48)
            .collect();
        if stands.is_empty() {
            continue;
        }
        let mut seen = BTreeMap::new();
        let mut best: Option<BeachEye> = None;
        for &(x, z) in &stands {
            let eye = gen.surface_height(x, z);
            let mut shows = |x: i32, z: i32| {
                let (height, sandy) = *seen
                    .entry((x, z))
                    .or_insert_with(|| (gen.surface_height(x, z), sand(x, z)));
                let what = if height > eye + 3 {
                    Shows::Wall
                } else if height < SEA_LEVEL {
                    Shows::Water
                } else if sandy {
                    Shows::Sand
                } else {
                    Shows::Land
                };
                (what, height - eye)
            };
            for heading in HEADINGS {
                if let Some((score, sea)) = beach_view(&mut shows, (x, z), heading) {
                    if best.is_none_or(|b| score > b.0) {
                        best = Some((score, (x, z), heading, sea));
                    }
                }
            }
        }
        if let Some((_, (x, z), (hx, hz), sea)) = best {
            let (ax, az) = (f64::from(hx) / 10.0, f64::from(hz) / 10.0);
            // To the side of the sea, a unit long.
            let (ox, oz) = (-az * f64::from(sea), ax * f64::from(sea));
            let ground = f64::from(gen.surface_height(x, z));
            // A little down: the horizon stays in the picture's upper half.
            let to = [
                f64::from(x) + 0.5 + 40.0 * ax,
                ground + 2.6 - 7.0,
                f64::from(z) + 0.5 + 40.0 * az,
            ];
            let near = Eye::over(gen, (x, z), 1.6, to);
            let back = (
                x + (60.0 * ox - 90.0 * ax) as i32,
                z + (60.0 * oz - 90.0 * az) as i32,
            );
            let high = Eye::over(
                gen,
                back,
                60.0,
                [
                    f64::from(x) + 90.0 * ax - 18.0 * ox,
                    f64::from(SEA_LEVEL) - 2.0,
                    f64::from(z) + 90.0 * az - 18.0 * oz,
                ],
            );
            return Some((near, high));
        }
    }
    None
}

/// Where the ground of the biome changes its top block on dry land, and the way the walk
/// went that came upon it: the nearest, walking out along the four axes.
pub fn border_of_two_lands(gen: &WorldGen) -> Option<([i32; 2], [i32; 2])> {
    let surfaces = gen.surfaces()?;
    let top = |[x, z]: [i32; 2]| {
        let biome = gen.biome_at(x, z).expect("a world with biomes");
        (gen.surface_height(x, z) > SEA_LEVEL + 4)
            .then(|| surfaces.get(surfaces.of_biome(biome)).top)
    };
    for k in 1..2_000 {
        for way in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
            let at = |d: i32| way.map(|w: i32| w * d);
            let (mut lo, mut hi) = ((k - 1) * 256, k * 256);
            let [first, last] = [top(at(lo)), top(at(hi))];
            if first.is_none() || last.is_none() || first == last {
                continue;
            }
            while hi - lo > 4 {
                let mid = (lo + hi) / 2;
                if top(at(mid)) == first {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            // Dry on both sides for a way, or it is a shore and no border.
            let dry = |d: i32| gen.surface_height(at(d)[0], at(d)[1]) > SEA_LEVEL;
            if (-8..=8).all(|s| dry(lo + s * 32)) {
                return Some((at(lo), way));
            }
        }
    }
    None
}

/// The dry ground nearest to the origin, on a grid of 512 blocks, that lies in a land that
/// is `wanted`, and with it the corners of the square of 256 round it. `None` in a world
/// without biomes, and where none lies within 100 km.
pub fn in_land(gen: &WorldGen, wanted: impl Fn(BiomeId) -> bool) -> Option<[i32; 2]> {
    let is = |x: i32, z: i32| {
        height(gen, x, z) > SEA_LEVEL + 4 && gen.biome_at(x, z).is_some_and(&wanted)
    };
    gen.surfaces()?;
    rings(512, 200)
        .find(|&(x, z)| {
            let round = [(0, 0), (-128, -128), (128, -128), (-128, 128), (128, 128)];
            round.iter().all(|(dx, dz)| is(x + dx, z + dz))
        })
        .map(|(x, z)| [x, z])
}

/// **The border of two lands that look different**, from a height on one side
/// ([`border_of_two_lands`]).
pub fn biome_border(gen: &WorldGen) -> Option<Eye> {
    let ([x, z], [dx, dz]) = border_of_two_lands(gen)?;
    // The highest ground 200 to 300 blocks to this side of it.
    let stand = (-10..=10)
        .flat_map(|s| (7..=10).map(move |d| (d * 32, s * 32)))
        .map(|(back, side)| (x - dx * back + dz * side, z - dz * back + dx * side))
        .max_by_key(|&(x, z)| gen.surface_height(x, z))?;
    let to = [x, gen.surface_height(x, z), z].map(f64::from);
    Some(Eye::over(gen, stand, 45.0, to))
}

/// **A mountainside of bare rock over green**: of the summits near the origin,
/// the one with the most bare rock round it, seen from low ground before it.
pub fn bare_flank(gen: &WorldGen) -> Option<Eye> {
    let surfaces = gen.surfaces()?;
    let bare = |x: i32, z: i32| surfaces.get(gen.surface_at(x, z)).rock;
    let rock_round = |(px, pz): (i32, i32)| {
        (-20..=20)
            .flat_map(|i| (-20..=20).map(move |j| (px + i * 12, pz + j * 12)))
            .filter(|&(x, z)| gen.surface_height(x, z) >= SEA_LEVEL && bare(x, z))
            .count()
    };
    let summit = peaks(gen, 12).into_iter().max_by_key(|&p| rock_round(p))?;
    let stand = (-12..=12)
        .flat_map(|i| (-12..=12).map(move |j| (i * 48, j * 48)))
        .filter(|&(dx, dz)| {
            let d2 = dx * dx + dz * dz;
            (350 * 350..=550 * 550).contains(&d2)
        })
        .map(|(dx, dz)| (summit.0 + dx, summit.1 + dz))
        .filter(|&(x, z)| gen.surface_height(x, z) > SEA_LEVEL)
        .min_by_key(|&(x, z)| gen.surface_height(x, z))?;
    let top = f64::from(gen.surface_height(summit.0, summit.1));
    let ground = f64::from(gen.surface_height(stand.0, stand.1));
    let to = [
        f64::from(summit.0),
        ground + (top - ground) * 0.55,
        f64::from(summit.1),
    ];
    Some(Eye::over(gen, stand, 30.0, to))
}

// ── Where water wets the ground (`docs/BIOMES.md` §5, §9) ────────────────────

/// What a picture shows, as shares of it.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub water: f64,
    /// The dry ground of each land, by the number of its [`BiomeId`].
    pub lands: BTreeMap<u8, f64>,
}

impl Seen {
    /// The share of it that is dry ground of `land`.
    pub fn of(&self, land: BiomeId) -> f64 {
        self.lands.get(&land.0).copied().unwrap_or(0.0)
    }

    /// The share of it that is dry ground of any other land.
    pub fn but(&self, land: BiomeId) -> f64 {
        self.lands.values().sum::<f64>() - self.of(land)
    }
}

impl Eye {
    /// What it sees within `reach` blocks: the ground alone, no trees. A place in the
    /// picture is a slope away from the middle of it, up or aside (90 degrees wide is one
    /// each way, 60 high `HALF_HIGH`), as on a picture's own plane.
    pub fn sees(&self, gen: &WorldGen, reach: f64) -> Seen {
        const RAYS: i32 = 13;
        const HALF_HIGH: f64 = 0.577;
        let [dx, dy, dz] = self.look.map(f64::from);
        let flat = (dx * dx + dz * dz).sqrt().max(1e-6);
        let (ahead, middle) = ([dx / flat, dz / flat], dy / flat);
        let mut seen = Seen::default();
        for ray in 0..RAYS {
            let aside = f64::from(ray - RAYS / 2) / f64::from(RAYS / 2);
            let way = [ahead[0] - ahead[1] * aside, ahead[1] + ahead[0] * aside];
            let (mut top, high) = (middle - HALF_HIGH, middle + HALF_HIGH);
            let mut d = 1.5;
            while d < reach && top < high {
                let x = (self.at[0] + d * way[0]).floor() as i32;
                let z = (self.at[2] + d * way[1]).floor() as i32;
                let c = gen.column(x, z);
                let y = f64::from(c.surface.max(c.water_top.unwrap_or(c.surface))) + 1.0;
                let up = ((y - self.at[1]) / d).min(high);
                if up > top {
                    let share = (up - top) / (2.0 * HALF_HIGH) / f64::from(RAYS);
                    match (c.water_top, gen.biome_at(x, z)) {
                        (None, Some(land)) => *seen.lands.entry(land.0).or_default() += share,
                        _ => seen.water += share,
                    }
                    top = up;
                }
                d += (d * 0.03).max(1.0);
            }
        }
        seen
    }
}

/// How much of what is wanted a share is: all of it from `wanted` on.
fn enough(share: f64, wanted: f64) -> f64 {
    (share / wanted).min(1.0)
}

/// Eyes `above` blocks over the dry grounds `offs` blocks from `at` in sixteen ways, each
/// turned to every one of the grounds `to`.
fn eyes_round(gen: &WorldGen, at: [i32; 2], offs: &[i32], above: f64, to: &[[i32; 2]]) -> Vec<Eye> {
    let to: Vec<_> = (to.iter())
        .map(|&[x, z]| [x, gen.surface_height(x, z), z].map(f64::from))
        .collect();
    (offs.iter())
        .flat_map(|&off| HEADINGS.map(|(x, z)| (at[0] + x * off / 10, at[1] + z * off / 10)))
        .filter(|&(x, z)| gen.column(x, z).water_top.is_none())
        .flat_map(|stand| to.iter().map(move |&to| (stand, to)))
        .map(|(stand, to)| Eye::over(gen, stand, above, to))
        .collect()
}

/// Of `eyes` the one with the highest `score` for what it sees within `reach` blocks, with
/// that score. All of them stand within `round` blocks of `at`: one tile answers for them.
fn best_view(
    gen: &WorldGen,
    [x, z]: [i32; 2],
    [round, reach]: [i32; 2],
    eyes: impl Fn(&WorldGen) -> Vec<Eye>,
    score: impl Fn(&Seen) -> f64,
) -> Option<(f64, Eye)> {
    // (A ray to the picture's corner is half as long again as the way it looks.)
    let far = round + reach * 3 / 2 + 2;
    let tile = gen.tiled([x - far, z - far], [x + far, z + far]);
    let tile = tile.remembering();
    (eyes(&tile).into_iter())
        .map(|eye| (score(&eye.sees(&tile, f64::from(reach))), eye))
        .max_by(|a, b| a.0.total_cmp(&b.0))
}

/// The squares of 2,048 blocks round the origin, nearest first, in whose middle there is
/// land and the climate is `wanted`, up to `rings_out` of them away.
pub(crate) fn squares_with_a_climate<'a>(
    gen: &'a WorldGen,
    rings_out: i32,
    wanted: impl Fn(&Climate) -> bool + 'a,
) -> impl Iterator<Item = [i32; 2]> + 'a {
    let middle_is_wanted = move |&[x, z]: &[i32; 2]| {
        let [x, z] = [x + 1024, z + 1024];
        let maps = gen.maps();
        wanted(&maps.climate_square(x, z).at(x, z))
            && maps.land_field(f64::from(x), f64::from(z)).0 > 0.0
    };
    rings(2048, rings_out)
        .map(|(x, z)| [x, z])
        .filter(middle_is_wanted)
}

/// Air over desert, where no water is near.
pub(crate) fn is_desert_air(c: &Climate) -> bool {
    c.t_sl > 1900 && c.wet < 110
}

/// Whether the ground `off` blocks from `at` is `land` in all eight ways.
fn land_round(gen: &WorldGen, [x, z]: [i32; 2], off: i32, land: BiomeId) -> bool {
    (HEADINGS.iter().step_by(2))
        .all(|&(a, b)| gen.biome_at(x + a * off / 10, z + b * off / 10) == Some(land))
}

/// **A river through each land**: by the number of its [`BiomeId`] the first place found on
/// a river with water, at least 6 blocks wide, that has that land on all its sides 300
/// blocks off. Of the swamp, which lies beside its water only, the place itself.
pub fn rivers_by_land(gen: &WorldGen) -> BTreeMap<u8, [i32; 2]> {
    let mut found = BTreeMap::new();
    let Some(surfaces) = gen.surfaces() else {
        return found;
    };
    let swamp = surfaces.named("cubara:swamp");
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    for (x, z) in rings(2048, 40) {
        if found.len() == surfaces.names().len() {
            break;
        }
        let corner = [x, z].map(f64::from);
        hydro.near_area(corner, corner.map(|v| v + 2048.0), 64, &mut near);
        let wet = (near.pieces())
            .flat_map(|(_, points)| points)
            .filter(|p| p.state == wet_state::WET && p.half_width >= 3.0);
        for p in wet.step_by(16) {
            let at = [p.x as i32, p.z as i32];
            let beside = gen.biome_at(at[0] + 300, at[1]);
            let own = gen.biome_at(at[0], at[1]);
            let land = own.filter(|_| own == swamp).or(beside);
            if let Some(land) = land.filter(|l| !found.contains_key(&l.0)) {
                if Some(land) == swamp || land_round(gen, at, 300, land) {
                    found.insert(land.0, at);
                }
            }
        }
    }
    found
}

/// **A river through a desert**: the sand, the green strip in it and its water, from 25
/// blocks over the ground beside it. Of the first rivers found the best view.
pub fn desert_river(gen: &WorldGen) -> Option<Eye> {
    let desert = gen.surfaces()?.named("cubara:desert")?;
    let hydro = Hydro::new(gen.maps().clone());
    let river_in = |[x, z]: [i32; 2]| {
        let mut near = Near::default();
        let corner = [x, z].map(f64::from);
        hydro.near_area(corner, corner.map(|v| v + 2048.0), 64, &mut near);
        // The widest that has water, with where its line goes on both sides of it.
        let wet = |p: &PiecePoint| p.state == wet_state::WET && p.half_width >= 4.0;
        let widest = (near.pieces())
            .flat_map(|(_, points)| points.windows(9))
            .filter(|run| run.iter().all(wet))
            .max_by(|a, b| a[4].half_width.total_cmp(&b[4].half_width))?;
        let run = [4, 0, 8].map(|k| [widest[k].x as i32, widest[k].z as i32]);
        land_round(gen, run[0], 400, desert).then_some(run)
    };
    squares_with_a_climate(gen, 80, is_desert_air)
        .filter_map(river_in)
        .take(5)
        .filter_map(|run| {
            let eyes = |tile: &WorldGen| eyes_round(tile, run[0], &[90, 160], 25.0, &run);
            best_view(gen, run[0], [160, 500], eyes, |seen| {
                enough(seen.water, 0.06)
                    * enough(seen.but(desert), 0.15)
                    * enough(seen.of(desert), 0.3)
            })
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, eye)| eye)
}

/// **An oasis**: a pond in a ring of green in the sand, from the top of a dune by it (a
/// walker's eye) and from the air. Of the first found the best view.
pub fn oasis(gen: &WorldGen) -> Option<[Eye; 2]> {
    let desert = gen.surfaces()?.named("cubara:desert")?;
    let hydro = Hydro::new(gen.maps().clone());
    let pond_in = |[x, z]: [i32; 2]| {
        let mut near = Near::default();
        let corner = [x, z].map(f64::from);
        hydro.lakes_area(corner, corner.map(|v| v + 2048.0), 64, &mut near);
        let ponds = near.lakes().iter().filter(|l| !l.dry);
        (ponds.map(|l| [l.x as i32, l.z as i32])).find(|&at| land_round(gen, at, 400, desert))
    };
    // The highest sand in each way, near enough to see the water and far enough to see all of
    // the green.
    let from_a_dune = |at: [i32; 2]| {
        let to = [at[0], gen.surface_height(at[0], at[1]), at[1]].map(f64::from);
        let eyes = |tile: &WorldGen| {
            let tops = HEADINGS.iter().filter_map(|&(a, b)| {
                (100..=240)
                    .step_by(20)
                    .map(|off| (at[0] + a * off / 10, at[1] + b * off / 10))
                    .filter(|&(x, z)| tile.biome_at(x, z) == Some(desert))
                    .max_by_key(|&(x, z)| tile.surface_height(x, z))
            });
            (tops.map(|top| Eye::over(tile, top, 1.62, to))).collect()
        };
        best_view(gen, at, [240, 400], eyes, |seen| {
            enough(seen.water, 0.03) * enough(seen.but(desert), 0.1) * enough(seen.of(desert), 0.3)
        })
    };
    let (at, dune) = squares_with_a_climate(gen, 80, is_desert_air)
        .filter_map(pond_in)
        .take(8)
        .filter_map(|at| Some((at, from_a_dune(at)?)))
        .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))?;
    let eyes = |tile: &WorldGen| eyes_round(tile, at, &[130, 180], 90.0, &[at]);
    let above = best_view(gen, at, [180, 400], eyes, |seen| {
        enough(seen.water, 0.05) * enough(seen.but(desert), 0.2) * enough(seen.of(desert), 0.3)
    })?;
    Some([dune.1, above.1])
}

/// **The heart of a swamp**: the place from which one can walk the farthest to every side and
/// stand in it still, and how far that is, blocks. Of the first lowlands round the origin that
/// lie flat in wet air: the first that is `wanted` wide, or else the widest of twelve.
pub fn heart_of_a_swamp(gen: &WorldGen, wanted: i32) -> Option<([i32; 2], i32)> {
    const STEP: i32 = 16;
    const ACROSS: usize = 2048 / STEP as usize;
    let swamp = gen.surfaces()?.named("cubara:swamp")?;
    let is_wet = |c: &Climate| c.wet > 850 && (400..2200).contains(&c.t_sl);
    // Whether a third of a square lies flat: first by the land of map level 2, whose points lie
    // 256 blocks apart (it costs next to nothing, and most squares are out by it).
    let lies_flat = |&[x, z]: &[i32; 2]| {
        let at = |k: i32| [x + 128 + k % 8 * 256, z + 128 + k / 8 * 256];
        let wide = gen.maps().view(2, [x, z], [x + 2100, z + 2100]);
        let hardly_climbs = |&[x, z]: &[i32; 2]| {
            let own = wide.ground_lod(x, z);
            let ways = [[128, 0], [0, 128]].map(|[a, b]| wide.ground_lod(x + a, z + b) - own);
            own > 0 && ways.iter().all(|up| up.abs() < 128 * 256 / 20)
        };
        let flat = |&[x, z]: &[i32; 2]| gen.lies_flat(x, z);
        (0..64).map(at).filter(hardly_climbs).count() >= 21
            && (0..64).map(at).filter(flat).count() >= 21
    };
    let mut widest: Option<([i32; 2], i32)> = None;
    let squares = squares_with_a_climate(gen, 80, is_wet).filter(lies_flat);
    for [x, z] in squares.take(12) {
        let tile = gen.tiled([x, z], [x + 2047, z + 2047]);
        let at = |k: usize| {
            [
                x + (k % ACROSS) as i32 * STEP,
                z + (k / ACROSS) as i32 * STEP,
            ]
        };
        // The steps of swamp round a point: one more than its neighbours have, from the first
        // corner on and then from the last. (Outside the square is no swamp.)
        let mut steps: Vec<i32> = (0..ACROSS * ACROSS)
            .map(at)
            .map(|[x, z]| i32::from(tile.biome_at(x, z) == Some(swamp)))
            .collect();
        let all: Vec<usize> = (0..steps.len()).collect();
        for (order, way) in [(all.clone(), -1), (all.into_iter().rev().collect(), 1)] {
            for k in order {
                let [i, j] = [k % ACROSS, k / ACROSS].map(|v| v as i32);
                let beside = [[way, 0], [-1, way], [0, way], [1, way]].map(|[a, b]| [i + a, j + b]);
                let inside =
                    |[i, j]: [i32; 2]| [i, j].iter().all(|v| (0..ACROSS as i32).contains(v));
                let least = (beside.into_iter())
                    .map(|at| {
                        if inside(at) {
                            steps[at[1] as usize * ACROSS + at[0] as usize]
                        } else {
                            0
                        }
                    })
                    .fold(i32::MAX, i32::min);
                let own = if way < 0 { i32::MAX } else { steps[k] };
                steps[k] = steps[k].signum() * own.min(least + 1);
            }
        }
        let (k, most) = (0..).zip(&steps).max_by_key(|(_, n)| **n)?;
        let far = (most - 1).max(0) * STEP;
        if *most > 0 && widest.is_none_or(|(_, w)| far > w) {
            widest = Some((at(k), far));
        }
        if far >= wanted {
            break;
        }
    }
    widest
}

/// **A swamp**, from a walker's eye in the heart of it and from over the trees beside it.
pub fn swamp(gen: &WorldGen) -> Option<[Eye; 2]> {
    let swamp = gen.surfaces()?.named("cubara:swamp")?;
    let (at, _) = heart_of_a_swamp(gen, 120)?;
    let own = |seen: &Seen| (seen.of(swamp) + seen.water) / (seen.but(swamp) + 0.02);
    let inside = best_view(
        gen,
        at,
        [60, 260],
        |tile| {
            let line = |v: i32| (-3..=3).map(move |k| v + k * 20);
            let stands = line(at[0]).flat_map(|x| line(at[1]).map(move |z| [x, z]));
            let stands = stands.filter(|&[x, z]| tile.column(x, z).water_top.is_none());
            let ways = [(9, 4), (4, -9), (-9, -4), (-4, 9)];
            (stands.flat_map(|[x, z]| ways.map(|(a, b)| ([x, z], [x + a * 4, z + b * 4]))))
                .map(|([x, z], [tx, tz])| {
                    let to = [tx, tile.surface_height(x, z) - 1, tz].map(f64::from);
                    Eye::over(tile, (x, z), 1.62, to)
                })
                .collect()
        },
        |seen| own(seen).min(12.0) * enough(seen.water, 0.12),
    )?;
    let above = best_view(
        gen,
        at,
        [250, 500],
        |tile| eyes_round(tile, at, &[180, 250], 35.0, &[at]),
        |seen| enough(seen.of(swamp), 0.4) * enough(seen.water, 0.06),
    )?;
    Some([inside.1, above.1])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests of water stand on what [`shore`] finds, so it must be what it says: a
    /// column of that water, with dry land beside it. On all seeds they use.
    #[test]
    fn a_shore_is_water_beside_dry_land() {
        for seed in [crate::DEFAULT_SEED, 1, 99] {
            let gen = WorldGen::new(seed);
            for of in [Water::Sea, Water::Lake, Water::River] {
                let [x, z] = shore(&gen, of);
                println!("seed {seed}: {of:?} at [{x}, {z}]");
                let water = |x: i32, z: i32| Water::of(gen.column(x, z));
                assert_eq!(water(x, z), Some(of), "seed {seed}: [{x}, {z}]");
                let beside = GROUND_DIRECTIONS.map(|[dx, dz]| water(x + dx, z + dz));
                assert!(beside.contains(&None), "seed {seed}: no land by [{x}, {z}]");
            }
        }
    }
}
