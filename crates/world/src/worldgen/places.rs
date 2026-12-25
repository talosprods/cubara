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

use super::cracks::{apart2, Piece, BLOCK, WHOLE};
use super::hydro::{Hydro, Near};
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

/// Where a cave opens in a wall, found by rule: the nearest column to `(x, z)`, within
/// `reach` blocks, with two rows of a cave open to the air beside it. The lowest of its
/// open blocks, and the way out.
pub fn mouth(gen: &WorldGen, [x, z]: [i32; 2], reach: i32) -> Option<([i32; 3], [i32; 2])> {
    let far = reach + 1;
    let gen = gen.tiled([x - far, z - far], [x + far, z + far]);
    rings(1, reach).find_map(|(dx, dz)| {
        let (x, z) = (x + dx, z + dz);
        let top = gen.surface_height(x, z);
        let beside = |[dx, dz]: [i32; 2]| (gen.surface_height(x + dx, z + dz), [dx, dz]);
        let (low, out) = GROUND_DIRECTIONS.map(beside).into_iter().min()?;
        let is_open = |y: i32| !gen.solid_on(x, y, z, top);
        let floor = (low + 1..top - 2).find(|&y| is_open(y) && is_open(y + 1))?;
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
