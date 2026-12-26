//! How still the rock lies round a canyon (`docs/ROCK_LAYERS.md` §2).
//!
//! A canyon's walls climb the rock's own beds, lying as the maps tilt them; far
//! from it the same beds wind. In between the winding comes in little by little:
//! how much of it there is at a place goes by the distance to the canyon, here.
//! Its folds go by the distance to its walls, its slow roll by the distance to the
//! land it lifts, because that is far higher and needs more room.
//!
//! Integers, but for the tilt, which is the walls' own ([`tilt_of`]).

use std::sync::{Arc, OnceLock};

use super::walls::{cell_corners, tilt_of, Walls, LIST};
use super::Canyon;
use crate::worldgen::map::maps::{Maps, Steep};
use crate::worldgen::map::rock::{faults_over, FaultLine};
use crate::worldgen::map::steepness::Steepness;
use crate::worldgen::SEA_LEVEL;

/// Within this many blocks of a canyon nothing winds.
pub const SHUT: i32 = 24;
/// This many blocks farther the folds are whole.
pub const FADE: i32 = 600;
/// And this many the roll.
pub const ROLL_FADE: i32 = 6_000;

/// The share of a winding that is all there.
pub const WHOLE: i32 = 1 << 16;

/// Distances count sixteenths of a block.
const PARTS: i64 = 16;

/// Cells of [`LIST`] blocks beyond a canyon's lists in which the folds are not
/// whole yet.
const ROUND: usize = ((SHUT + FADE + LIST - 1) / LIST) as usize;

/// How much of the winding there is at a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wind {
    /// Of the folds, the lenses and the moves of the boundaries, of [`WHOLE`].
    pub folds: i32,
    /// Of the roll, of [`WHOLE`].
    pub roll: i32,
    /// How far the canyon's rock lies tilted there, 1/256 block: where the folds
    /// are whole nobody asks, and it is 0.
    pub tilt: i64,
}

impl Wind {
    /// Far from every canyon.
    pub const FREE: Self = Self {
        folds: WHOLE,
        roll: WHOLE,
        tilt: 0,
    };

    /// Whether nothing winds: the rock lies as the canyons' walls climb it.
    #[inline]
    pub fn is_calm(self) -> bool {
        self.folds == 0 && self.roll == 0
    }
}

/// The share of a winding `distance` from a canyon that is whole `fade` blocks
/// beyond [`SHUT`]: `t * t * (3 - 2 t)`, rounded down.
fn share(distance: i64, fade: i32) -> i32 {
    let (whole, fade) = (i64::from(WHOLE), i64::from(fade) * PARTS);
    let t = (distance - i64::from(SHUT) * PARTS).clamp(0, fade) * whole / fade;
    (t * t * (3 * whole - 2 * t) / (whole * whole)) as i32
}

/// The distance of a place `aside` (1/16 block) from a canyon and `under` blocks
/// below its floor.
fn distance(aside: i64, under: i64) -> i64 {
    let under = under.max(0) * PARTS;
    (aside * aside + under * under).isqrt()
}

/// What a canyon's walls make of the winding round them: made once, with them.
pub(crate) struct Calm {
    walls: Arc<Walls>,
    /// The height of its lowest floor, blocks.
    floor: i32,
    /// The least corner of its cells of [`LIST`] blocks, [`ROUND`] more than the
    /// lists on every side, and how many across and down.
    low: [i32; 2],
    n: [usize; 2],
    /// At each corner of the cells, `n + 1` across and down, how far the nearest
    /// cell lies that lists a wall, 1/16 block and at most [`ROUND`] cells.
    aside: Vec<u16>,
    /// The tilt over the cells that list none, each made when first read.
    tilts: Vec<OnceLock<Vec<f64>>>,
    faults: Vec<(FaultLine, f64)>,
    near: <Steep as Steepness>::Near,
}

impl Calm {
    pub(crate) fn new(maps: &Maps, walls: Arc<Walls>) -> Self {
        let (lists, across) = walls.lists();
        let low = lists.map(|v| v - ROUND as i32 * LIST);
        let n = across.map(|n| n + 2 * ROUND);
        let high = [0, 1].map(|a| low[a] + n[a] as i32 * LIST);
        let floor = SEA_LEVEL + walls.lowest_line().div_euclid(256) as i32;
        let steep = maps.steep();
        Self {
            floor,
            low,
            n,
            aside: aside(&walls, low, n),
            tilts: (0..n[0] * n[1]).map(|_| OnceLock::new()).collect(),
            faults: faults_over(maps.seed(), low, high),
            near: steep.near(low.map(f64::from), high.map(f64::from)),
            walls,
        }
    }

    /// The cell that holds a column, and the column in it.
    fn cell(&self, x: i32, z: i32) -> Option<([usize; 2], [i32; 2])> {
        let from = [x - self.low[0], z - self.low[1]];
        let cell = from.map(|v| v.div_euclid(LIST));
        let inside = (0..2).all(|a| (0..self.n[a] as i32).contains(&cell[a]));
        inside.then(|| (cell.map(|v| v as usize), from.map(|v| v.rem_euclid(LIST))))
    }

    /// The share of the folds at a place.
    fn folds(&self, [x, y, z]: [i32; 3]) -> i32 {
        let Some(([i, j], [u, v])) = self.cell(x, z) else {
            return WHOLE;
        };
        let row = self.n[0] + 1;
        let at = |di: usize, dj: usize| i64::from(self.aside[(j + dj) * row + i + di]);
        let (u, v, side) = (i64::from(u), i64::from(v), i64::from(LIST));
        let aside = (at(0, 0) * (side - u) + at(1, 0) * u) * (side - v)
            + (at(0, 1) * (side - u) + at(1, 1) * u) * v;
        let aside = aside / (side * side);
        share(distance(aside, i64::from(self.floor) - i64::from(y)), FADE)
    }

    /// The tilt of the canyon's rock at a column, 1/256 block: the walls' own where
    /// they have one, and round them what theirs goes on as. `None` where this
    /// canyon stills no folds.
    fn tilt(&self, maps: &Maps, x: i32, z: i32) -> Option<i64> {
        let ([i, j], _) = self.cell(x, z)?;
        if !self.walls.listed(x, z).is_empty() {
            return Some(self.walls.tilt(x, z));
        }
        let corners = self.tilts[j * self.n[0] + i].get_or_init(|| {
            let low = [i, j].map(|v| v as i32 * LIST);
            let low = [self.low[0] + low[0], self.low[1] + low[1]];
            cell_corners(maps.seed(), low, &self.faults, |x, z| {
                maps.steep().rock_fold(&self.near, x, z)
            })
        });
        Some(tilt_of(corners, &self.faults, x, z))
    }
}

/// See [`Calm::aside`]. A cell's nearest point to a corner of the lattice is itself
/// a corner, so the distances are between corners; looked for down the columns
/// first and then along the rows.
fn aside(walls: &Walls, low: [i32; 2], n: [usize; 2]) -> Vec<u16> {
    let (row, rows) = (n[0] + 1, n[1] + 1);
    // Rows to the nearest corner of a listed cell in the same column.
    let mut down = vec![ROUND; row * rows];
    for j in 0..n[1] {
        for i in 0..n[0] {
            let at = [low[0] + i as i32 * LIST, low[1] + j as i32 * LIST];
            if !walls.listed(at[0], at[1]).is_empty() {
                for k in [0, 1, row, row + 1] {
                    down[j * row + i + k] = 0;
                }
            }
        }
    }
    for k in row..row * rows {
        down[k] = down[k].min(down[k - row] + 1);
    }
    for k in (0..row * (rows - 1)).rev() {
        down[k] = down[k].min(down[k + row] + 1);
    }
    let square = |v: usize| v * v;
    (0..row * rows)
        .map(|k| {
            let (i, first) = (k % row, k - k % row);
            let near = i.saturating_sub(ROUND)..=(i + ROUND).min(row - 1);
            let least = near.map(|o| square(o.abs_diff(i)) + square(down[first + o]));
            let least = least.min().expect("itself").min(square(ROUND)) as i64;
            let cell = i64::from(LIST) * PARTS;
            (least * cell * cell).isqrt() as u16
        })
        .collect()
}

/// The canyons near a job, as far as they still the rock there. Far from all of
/// them, and in a world without, there are none and nothing is asked.
#[derive(Clone, Default)]
pub struct Calms<'a> {
    maps: Option<&'a Maps>,
    /// The land each lifts whose roll does not reach the job whole.
    lifted: Vec<([i32; 2], [i32; 2])>,
    calms: Vec<Arc<Calm>>,
}

/// What a job reads beyond its own blocks: the corners of its lattice and the
/// clusters of ore that reach in.
const BESIDE: i32 = 16;

/// The area round a job over `[min, max]` in which a canyon's lifted land may be
/// if its roll is not whole over the job.
pub(crate) fn roll_area(min: [i32; 2], max: [i32; 2]) -> ([i32; 2], [i32; 2]) {
    let by = SHUT + ROLL_FADE + BESIDE;
    (min.map(|v| v - by), max.map(|v| v + by))
}

/// The same of the folds. A canyon's lists begin up to a cell before the land it
/// lifts, and end up to a cell after.
pub(crate) fn fold_area(min: [i32; 2], max: [i32; 2]) -> ([i32; 2], [i32; 2]) {
    let by = SHUT + FADE + LIST + BESIDE;
    (min.map(|v| v - by), max.map(|v| v + by))
}

impl<'a> Calms<'a> {
    pub(crate) fn new(maps: &'a Maps) -> Self {
        Self {
            maps: Some(maps),
            ..Self::default()
        }
    }

    /// `canyon` too, with what its walls make of the folds if those come near.
    pub(crate) fn add(&mut self, canyon: &Canyon, calm: Option<Arc<Calm>>) {
        self.lifted.push(canyon.lifted_area());
        self.calms.extend(calm);
    }

    /// Whether the rock winds in full all over the job.
    #[inline]
    pub(crate) fn is_free(&self) -> bool {
        self.lifted.is_empty()
    }

    /// The winding at a place, in blocks. Where two canyons are near, the smaller
    /// share counts.
    pub(crate) fn wind(&self, place: [i32; 3]) -> Wind {
        let [x, y, z] = place;
        let mut wind = Wind::FREE;
        for (lo, hi) in &self.lifted {
            let aside = |v: i32, a: usize| i64::from((lo[a] - v).max(v - hi[a]).max(0)) * PARTS;
            let (dx, dz) = (aside(x, 0), aside(z, 1));
            let under = i64::from(SEA_LEVEL) - i64::from(y);
            let far = distance((dx * dx + dz * dz).isqrt(), under);
            wind.roll = wind.roll.min(share(far, ROLL_FADE));
        }
        for calm in &self.calms {
            wind.folds = wind.folds.min(calm.folds(place));
        }
        if wind.folds < WHOLE {
            wind.tilt = self.tilt(x, z);
        }
        wind
    }

    /// The tilt of the canyons' rock at a column, 1/256 block: one function of the
    /// place, whichever canyon is asked. 0 where none stills the folds.
    pub(crate) fn tilt(&self, x: i32, z: i32) -> i64 {
        let maps = self.maps.expect("canyons of a world");
        let tilts = self.calms.iter().filter_map(|calm| calm.tilt(maps, x, z));
        tilts.into_iter().next().unwrap_or(0)
    }
}
