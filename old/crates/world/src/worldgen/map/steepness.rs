//! How steep the land may be: the one function the climb asks.
//!
//! The height of a place is the cheapest climb from the sea, and a step costs its
//! length times this (`docs/PHASE3_ARCHITECTURE.md` §12.1). The climb knows
//! nothing else about the land: ranges, plateau rings and volcanoes are #351's
//! changes to *this* function, and nothing in the climb changes when they land.
//! [`PlainSteepness`] is the plain land the prototype grew without them.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use super::gradient::{clamp01, gradient_noise};
use super::hashing::{hash, hi01, lo01};
use super::land::{Field, IslandKind};
use super::land::{LandField, LandRules};
use super::provisional::{GROUP_STEEP, ISLAND_STEEP};
use super::rock::{fault, fold_tilt, FaultLine, Side, Stack};
use super::summits::{self, Summit, FLANK, HILLS, STEEPEST};
use super::tilts::Tilts;
use super::{LEVELS, SPACING};

/// What the climb asks of the land. A pure function of the seed it was made
/// for and the place; shared between workers.
pub trait Steepness: Send + Sync {
    /// What one computation remembers of the places round an area, filled when
    /// asked. It holds no reference and no `RefCell`, so it goes to a worker
    /// thread; it is a speed, never a result (a place outside the area gives the
    /// same answer, only slower).
    type Near: Send + Sync;

    /// The memory for the area `min..max` (blocks, `[x, z]`).
    fn near(&self, min: [f64; 2], max: [f64; 2]) -> Self::Near;

    /// Blocks climbed per block walked, at `(x, z)` blocks, on map level `level`,
    /// where `coast` is the land field there (positive on land).
    ///
    /// A stream that drains one node of that level; the climb multiplies it by
    /// the upstream area itself.
    fn steep(&self, near: &Self::Near, level: usize, x: f64, z: f64, coast: f64) -> f64;

    /// The steepness and the tilt of the rock layers at a node (1/256 block, the
    /// stack's own height shift there), from one reading of the land. Plain land
    /// has no tilt. The tilt is made in the call that makes the steepness: the
    /// relief of the place is not read twice.
    fn node(&self, near: &Self::Near, level: usize, x: f64, z: f64, coast: f64) -> (f64, i32) {
        (self.steep(near, level, x, z, coast), 0)
    }

    /// The tilt of the rock layers at a place (1/256 block) as an exact function
    /// of the place, for what lies between nodes: the fit of the ground and the
    /// drop of a river line. 0 without rock.
    fn tilt(&self, _near: &Self::Near, _level: usize, _x: f64, _z: f64) -> i32 {
        0
    }

    /// The part of the tilt that is smooth over many nodes, blocks: the folds.
    /// The ground fit may take it on a coarser lattice (§12.15).
    fn fold(&self, _near: &Self::Near, _level: usize, _x: f64, _z: f64) -> f64 {
        0.0
    }

    /// [`tilt`](Self::tilt) with the fold given: the fold plus the exact throw of
    /// the faults.
    fn tilt_with_fold(
        &self,
        _near: &Self::Near,
        _level: usize,
        _x: f64,
        _z: f64,
        _fold: f64,
    ) -> i32 {
        0
    }

    /// The layers of the rock, if the land has rock (§12.15): `None` is the plain
    /// world, bit for bit.
    fn rock(&self) -> Option<&Stack> {
        None
    }

    /// The most the finer levels can climb above a node of map level `level`
    /// at `(x, z)`, in blocks: for each finer level `m` the stream's steepness
    /// there times the spacing of the level above it, as much of it as a cell
    /// reaches, [`REACH`]. What a bound adds to the height of a node of the
    /// coarse levels (§12.14).
    fn climb_above(&self, near: &Self::Near, level: usize, x: f64, z: f64, coast: f64) -> f64 {
        let mut sum = 0.0;
        for m in level + 1..LEVELS {
            sum += self.steep(near, m, x, z, coast) * SPACING[m - 1];
        }
        // Hard layers climb steeper than the table: a cost buys up to the
        // hardest layer's factor in blocks (§12.15).
        REACH * sum * self.rock().map_or(1.0, Stack::max_hardness)
            + self.lift_above(near, level, x, z)
    }

    /// The most [`lift`](Self::lift) rises above a node of map level `level` at `(x, z)` before
    /// the next node, blocks: what the nodes of that level do not say themselves.
    fn lift_above(&self, _near: &Self::Near, _level: usize, _x: f64, _z: f64) -> f64 {
        0.0
    }

    /// Whether a closed basin may start at `(x, z)`. Basins start on plains: a
    /// range answers `false` where it rises.
    fn allows_basin(&self, near: &Self::Near, x: f64, z: f64) -> bool;

    /// How high a mountain with a form of its own carries the land at a place, blocks, from
    /// map level 1 on: an exact function of the place, the same on every level.
    ///
    /// The climb goes up it on top of what the land costs, and never down it for free
    /// ([`climb`](super::climb::climb)); what lies between two nodes or along a river's
    /// line goes the way the form goes, not straight. 0 is land that carries itself.
    fn lift(&self, _near: &Self::Near, _level: usize, _x: f64, _z: f64) -> f64 {
        0.0
    }

    /// Where a trunk river that would run through `(x, z)` runs instead: round the foot of a
    /// mountain that stands there, not through it. A smooth bend of the map, so the lines
    /// still meet where they met and cross nowhere.
    fn round_a_mountain(&self, _near: &Self::Near, x: f64, z: f64) -> (f64, f64) {
        (x, z)
    }

    /// Whether any place within `within` blocks of `(x, z)` may be carried (at most
    /// [`LIFTS_WITHIN`]): where the answer is `false`, [`lift`](Self::lift) is 0 there.
    fn lifts_within(&self, _near: &Self::Near, _x: f64, _z: f64, _within: f64) -> bool {
        false
    }
}

/// How far round a place [`Steepness::lifts_within`] can look, blocks: a summit further off
/// may stand in a cell it does not ask.
pub const LIFTS_WITHIN: f64 = 7_000.0;

/// How much of the spacing of the level above a finer level's river climbs above
/// the coarser line it starts from, at most (a finer climb starts at a line of
/// the coarser level, at most about 0.7 spacing away). Chosen, not derived:
/// `reach_covers_the_climb_of_the_finer_levels` measures what the steepest cells
/// of map levels 1 and 2 need over three seeds (worst 0.68) and this is 1.25
/// times that.
pub const REACH: f64 = 0.85;

/// The steepest a stream can be on any land per map level: the young range or
/// the ring at its roughest (the local variation reaches 1.28), or plain land
/// at its hilliest (1.95 times the table). A summit's flank and steep hills are gentler.
pub const TOP: [f64; 4] = top_table();

const fn top_table() -> [f64; 4] {
    let mut out = [0.0; 4];
    let mut l = 0;
    while l < 4 {
        let r = if YOUNG[l] > BAND[l] {
            YOUNG[l]
        } else {
            BAND[l]
        } * 1.28;
        let p = PLAIN[l] * 1.95;
        out[l] = if r > p { r } else { p };
        assert!(out[l] > 1.3 * FLANK[l] && out[l] > HILLS[l]);
        l += 1;
    }
    out
}

/// Steepness of a stream draining one node, per map level, on plain land
/// (blocks climbed per block walked).
pub const PLAIN: [f64; 4] = [0.0022, 0.0068, 0.020, 0.055];
/// The steepness of a young range's stream per map level: the yardstick a node's
/// steepness is measured against to say how much its river winds (a river on
/// gentle land winds more). Plain land has no part in making a range; the value
/// is kept because the winding is the prototype's.
pub const YOUNG: [f64; 4] = [0.050, 0.165, 0.44, 0.88];
/// The steepness at which a river no longer winds more than the land forces it
/// to, per map level.
pub fn winding_yardstick(level: usize) -> f64 {
    0.30 * YOUNG[level]
}
/// The width of the ramp from the shore, in km, per map level: the land is
/// gentle near the sea, so the descent to it is long.
pub const COAST_RAMP_KM: [f64; 4] = [14.0, 2.0, 0.3, 0.04];

/// Plain land everywhere: the prototype's `PLAIN` table, scaled by a smooth
/// roughness field (0.45 to 1.95) and eased in from the shore.
#[derive(Clone, Copy, Debug)]
pub struct PlainSteepness {
    seed: u64,
}

/// The prototype's warp, shared by every field of the land: the place in km,
/// bent by a slow noise, and the same turned by 36.9 degrees. `(wx, wz, rx, rz)`.
fn warped(seed: u64, x: f64, z: f64) -> (f64, f64, f64, f64) {
    let (s, qx, qz) = (seed, x / 1000.0, z / 1000.0);
    let wx = qx + 28.0 * gradient_noise(s + 31, qx / 110.0, qz / 110.0);
    let wz = qz + 28.0 * gradient_noise(s + 32, qx / 110.0, qz / 110.0);
    (wx, wz, 0.8 * wx - 0.6 * wz, 0.6 * wx + 0.8 * wz)
}

/// The ribbon of a range at a warped place: how near its middle, 0 beside it to 1 along the
/// middle, and how much of a range there is, 0 to 1. Together its weight.
fn ribbon(s: u64, (wx, wz, rx, rz): (f64, f64, f64, f64)) -> (f64, f64) {
    let r = gradient_noise(s + 33, rx / 190.0, rz / 190.0)
        + 0.30 * gradient_noise(s + 34, wx / 62.0, wz / 62.0)
        + 0.12 * gradient_noise(s + 35, rx / 21.0, rz / 21.0)
        + 0.05 * gradient_noise(s + 36, wx / 8.0, wz / 8.0);
    (
        smooth((1.0 - r.abs() / 0.27) * 1.25),
        smooth((gradient_noise(s + 37, rx / 430.0, rz / 430.0) + 0.25) / 0.4),
    )
}

/// The plain roughness at a turned, warped place (`rx`, `rz` of [`warped`]):
/// gentle in most places, hillier in a few.
fn roughness(seed: u64, rx: f64, rz: f64) -> f64 {
    let h = 0.5 + 0.5 * gradient_noise(seed + 41, rx / 95.0, rz / 95.0);
    0.45 + 1.5 * h * h
}

impl PlainSteepness {
    pub fn new(seed: u64) -> Self {
        Self { seed }
    }

    /// The plain roughness at a place.
    fn hill(&self, x: f64, z: f64) -> f64 {
        let (_, _, rx, rz) = warped(self.seed, x, z);
        roughness(self.seed, rx, rz)
    }
}

impl Steepness for PlainSteepness {
    type Near = ();

    fn near(&self, _min: [f64; 2], _max: [f64; 2]) {}

    fn steep(&self, _near: &(), level: usize, x: f64, z: f64, coast: f64) -> f64 {
        let plain = PLAIN[level] * self.hill(x, z);
        // The land field grows by about one per 130 km inland (the prototype's
        // measured scale), so `coast * 130` is the distance from the shore in km:
        // a quarter of the steepness at the shore, all of it from the ramp's end.
        plain * (0.25 + 0.75 * clamp01(coast * 130.0 / COAST_RAMP_KM[level]))
    }

    fn allows_basin(&self, _near: &(), _x: f64, _z: f64) -> bool {
        true
    }
}

/// The part of a steepness the distance to the sea leaves, per map level: a quarter
/// at the shore, all of it from the end of the ramp ([`COAST_RAMP_KM`]).
fn shore(level: usize, coast: f64) -> f64 {
    0.25 + 0.75 * clamp01(coast * 130.0 / COAST_RAMP_KM[level])
}

/// The prototype's smoothstep.
fn smooth(x: f64) -> f64 {
    let t = clamp01(x);
    t * t * (3.0 - 2.0 * t)
}

/// The steepness of an old range's stream per map level (blocks climbed per
/// block walked), before the local variation.
pub const OLD: [f64; 4] = [0.012, 0.040, 0.12, 0.30];
/// The steepness on a plateau's ring per map level.
pub const BAND: [f64; 4] = [0.050, 0.160, 0.42, 0.88];

/// The hardest layer of the stack the maps climb with (`docs/LAND.md` §6.2): a canyon's
/// wall keeps 2.8, the prototype's, and a mountain has fewer walls than one.
pub const CLIMB_TOP: f64 = 2.2;

/// One plateau candidate per cell of this many km (decision 2 of #351).
pub const PLATEAU_CELL_KM: f64 = 230.0;
/// How wide the steep ring is: the steepness falls to the plain value this far
/// (km) from the ring's edge.
const RING_HALF_WIDTH_KM: f64 = 6.5;
/// A plateau's ring is looked for out to this many radii (plus 10 km) from the
/// centre: the edge wobbles to 1.46 radii.
const RING_REACH: f64 = 1.7;
/// The share of cells that may hold a plateau.
const PLATEAU_CHANCE: f64 = 0.8;
/// The land field (inland seas included) must exceed this over the ring's band
/// and its foot, in [`RING_TRIES`] directions, or the cell holds no plateau: the
/// ring then lies on land with room to spare. The prototype asked it of sixteen
/// places 1.4 radii from the centre, which lets the ring (out to 1.46 radii)
/// reach the sea, or an inland one.
const RING_LAND_MARGIN: f64 = 0.06;
/// How many directions the ring is tried in.
const RING_TRIES: usize = 32;
/// The directions, as unit vectors (a table: no trigonometry in this module).
const RING_DIRECTIONS: [(f64, f64); RING_TRIES] = [
    (1.0, 0.0),
    (0.980785280403, 0.195090322016),
    (0.923879532511, 0.382683432365),
    (0.831469612303, 0.55557023302),
    (
        std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
    ),
    (0.55557023302, 0.831469612303),
    (0.382683432365, 0.923879532511),
    (0.195090322016, 0.980785280403),
    (0.0, 1.0),
    (-0.195090322016, 0.980785280403),
    (-0.382683432365, 0.923879532511),
    (-0.55557023302, 0.831469612303),
    (
        -std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
    ),
    (-0.831469612303, 0.55557023302),
    (-0.923879532511, 0.382683432365),
    (-0.980785280403, 0.195090322016),
    (-1.0, 0.0),
    (-0.980785280403, -0.195090322016),
    (-0.923879532511, -0.382683432365),
    (-0.831469612303, -0.55557023302),
    (
        -std::f64::consts::FRAC_1_SQRT_2,
        -std::f64::consts::FRAC_1_SQRT_2,
    ),
    (-0.55557023302, -0.831469612303),
    (-0.382683432365, -0.923879532511),
    (-0.195090322016, -0.980785280403),
    (-0.0, -1.0),
    (0.195090322016, -0.980785280403),
    (0.382683432365, -0.923879532511),
    (0.55557023302, -0.831469612303),
    (
        std::f64::consts::FRAC_1_SQRT_2,
        -std::f64::consts::FRAC_1_SQRT_2,
    ),
    (0.831469612303, -0.55557023302),
    (0.923879532511, -0.382683432365),
    (0.980785280403, -0.195090322016),
];
/// How far beyond the ring's band (km) land is asked for: the ring's foot.
const RING_FOOT_KM: f64 = 8.0;
/// The step (km) the rays that look for the sea are walked in: less than the
/// ring's half-width, so no stretch of the band is jumped over.
const RING_STEP_KM: f64 = 3.0;

/// A plateau: centre and radius in km. A function of its 230 km cell and the
/// land field alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plateau {
    pub cx: f64,
    pub cz: f64,
    pub radius: f64,
}

/// What a computation remembers of what stands round an area. A place outside the area
/// takes the shared path; the answer is the same bit for bit.
pub struct RangeNear {
    /// Per plateau cell the area touches, the candidates of the nine cells around it
    /// ([`RangeSteepness::nine`]).
    plateaus: Slots<[Option<Plateau>; 9]>,
    /// The summits that can cover a place of the area ([`RangeSteepness::summit`]).
    summits: Slots<Option<Summit>>,
}

/// One slot per cell round an area, filled the first time a sample asks.
struct Slots<T> {
    /// The cell of the first slot, and the slots across and down.
    first: (i64, i64),
    size: (i64, i64),
    slots: Vec<OnceLock<T>>,
}

/// The most cells one area's [`Slots`] cover; a larger area is left to the shared path.
const NEAR_CELLS: i64 = 4096;

impl<T: Copy> Slots<T> {
    /// The cells from `first` to `last`, both in; none if this land has no such thing.
    fn over(on: bool, first: (i64, i64), last: (i64, i64)) -> Self {
        let size = (last.0 - first.0 + 1, last.1 - first.1 + 1);
        let covered = on && size.0 > 0 && size.1 > 0 && size.0 * size.1 <= NEAR_CELLS;
        let size = if covered { size } else { (0, 0) };
        Self {
            first,
            size,
            slots: (0..size.0 * size.1).map(|_| OnceLock::new()).collect(),
        }
    }

    /// What cell `(i, j)` holds, which `make` finds.
    fn get(&self, i: i64, j: i64, make: impl FnOnce() -> T) -> T {
        self.read(i, j, make, |held| *held)
    }

    /// `of` what cell `(i, j)` holds, read where it lies.
    fn read<R>(&self, i: i64, j: i64, make: impl FnOnce() -> T, of: impl FnOnce(&T) -> R) -> R {
        let (di, dj) = (i - self.first.0, j - self.first.1);
        if di >= 0 && dj >= 0 && di < self.size.0 && dj < self.size.1 {
            of(self.slots[(dj * self.size.0 + di) as usize].get_or_init(make))
        } else {
            of(&make())
        }
    }
}

/// What the decisions share between workers: the land field they read and the cells
/// decided so far, of the plateaus and of the summits.
struct Shared {
    land: LandField,
    known: BTreeMap<(i64, i64), Option<Plateau>>,
    summits: BTreeMap<(i64, i64), Option<Summit>>,
}

impl Shared {
    fn on(land: LandField) -> Self {
        Self {
            land,
            known: BTreeMap::new(),
            summits: BTreeMap::new(),
        }
    }
}

/// Ranges, plateau rings and plain land: the prototype's `relief` and `steep`.
///
/// - **Ranges** (decision 1 of #351): a ribbon where a warped, rotated noise is
///   near zero, from old (gentle) to young (steep) by age, with a local
///   variation. The steepness is `plain + m * (range - plain)`.
/// - **Plateaus** (decision 2): a steep ring with the plain value inside. One
///   candidate per 230 km cell; it is a plateau only if the whole ring lies on
///   land. Its height is what the climb reaches over the ring, not a number.
///
/// Shared between workers: the only thing behind a lock is the decided cells of the
/// plateaus and the summits (a few thousand samples of the land field for a plateau, at
/// most four for a summit), taken when a cell is new to a [`RangeNear`]; a sample takes
/// no lock.
pub struct RangeSteepness {
    seed: u64,
    plateaus: bool,
    /// The rock layers; `None` is the world without them.
    rock: Option<Stack>,
    /// Which of the rock's tilts are on, for the comparison with the prototype's
    /// modes: the folds, the faults. Both on is the rock.
    parts: (bool, bool),
    /// Whether summits stand alone and hills are steep in patches (`summits.rs`).
    summits: bool,
    /// The land field the islands are asked of, when the land has islands.
    isles: Option<LandField>,
    /// Whether a plateau is stretched and turned and its ring pulled at
    /// harder, as the decided land has it (`docs/LAND.md` §8.1): no plateau
    /// drawn with a compass.
    shaped: bool,
    shared: Mutex<Shared>,
}

impl RangeSteepness {
    /// The steepness of map level `level` at a place whose relief is `r`: the ranges,
    /// rings and plain land, and the summits and steep hills if this land has them.
    fn steep_at(
        &self,
        near: &RangeNear,
        level: usize,
        x: f64,
        z: f64,
        coast: f64,
        r: (f64, f64, f64, f64, f64),
    ) -> f64 {
        let s = Self::steep_of(level, coast, r);
        if !self.summits || level == 0 {
            return s;
        }
        let (shore, (lift, form)) = (shore(level, coast), self.summit_form(near, x, z));
        // (None inside a range: it has walls of its own, and an old one is gentle.)
        let hills = if HILLS[level] > 0.0 {
            summits::hills_weight(self.seed, x, z) * (1.0 - r.0)
        } else {
            0.0
        };
        let s = summits::raised(level, shore, s, hills);
        if form.0 > 0.0 {
            summits::on_the_flank(level, shore, s, lift / form.0, form)
        } else {
            s
        }
    }

    /// The summit of cell `(i, j)` of [`summits::CELL`]: the first of those it may have that
    /// has room there. A function of the seed, the cell and the land.
    pub fn summit(&self, i: i64, j: i64) -> Option<Summit> {
        if let Some(found) = self.shared.lock().unwrap().summits.get(&(i, j)) {
            return *found;
        }
        let found = Summit::tried(self.seed, i, j).find_map(|at| self.with_room(at));
        self.shared.lock().unwrap().summits.insert((i, j), found);
        found
    }

    /// The summit at `at` if one may stand there: on land all round, on a range's crest or off
    /// the ranges, off the plateaus, and not where a world starts.
    fn with_room(&self, at: summits::Place) -> Option<Summit> {
        let (x, z) = (at.x, at.z);
        let near = self.near([x, z], [x, z]);
        let range = self.relief(&near, x, z).0;
        let on_a_crest = self.on_a_crest(x, z);
        if (x * x + z * z).sqrt() < summits::OFF_THE_START
            || (range > summits::OFF_RANGES && !on_a_crest)
            || self.on_a_plateau(&near, x, z)
        {
            return None;
        }
        let summit = Summit::at(self.seed, at, if on_a_crest { range } else { 0.0 });
        let shared = self.shared.lock().unwrap();
        let dry = |x: f64, z: f64, least: f64| shared.land.seas(x, z).0 >= least;
        let round = RING_DIRECTIONS.iter().step_by(4);
        let on_land = dry(x, z, summits::ON_LAND)
            && round
                .map(|(gx, gz)| (x + summit.foot * gx, z + summit.foot * gz))
                .all(|(x, z)| dry(x, z, 0.0));
        on_land.then_some(summit)
    }

    /// Whether a place lies on a plateau or on the ring of mountains round it.
    pub(super) fn on_a_plateau(&self, near: &RangeNear, x: f64, z: f64) -> bool {
        self.ring(near, x / 1000.0, z / 1000.0) != (0.0, 0.0)
    }

    /// Whether a place lies along the middle of a range.
    pub(super) fn on_a_crest(&self, x: f64, z: f64) -> bool {
        ribbon(self.seed, warped(self.seed, x, z)).0 >= summits::ON_A_CREST
    }

    /// `each` of the summits that may carry a place within `within` blocks of `(x, z)`.
    fn summits_by(
        &self,
        near: &RangeNear,
        (x, z): (f64, f64),
        within: f64,
        mut each: impl FnMut(&Summit),
    ) {
        if !self.summits {
            return;
        }
        let (i0, j0) = (summits::first_cell(x), summits::first_cell(z));
        for (i, j) in [(i0, j0), (i0 + 1, j0), (i0, j0 + 1), (i0 + 1, j0 + 1)] {
            let make = || self.summit(i, j);
            near.summits.read(i, j, make, |held| {
                if let Some(s) = held.as_ref().filter(|s| s.reaches(x, z, within)) {
                    each(s);
                }
            });
        }
    }

    /// How high a summit carries the land at a place, blocks, and its [`form`](Summit::form)
    /// there: the highest, where two meet.
    fn summit_form(&self, near: &RangeNear, x: f64, z: f64) -> (f64, (f64, f64)) {
        let mut most = (0.0, (0.0, 0.0));
        self.summits_by(near, (x, z), 0.0, |s| {
            let form = s.form(self.seed, x, z);
            if s.high * form.0 > most.0 {
                most = (s.high * form.0, form);
            }
        });
        most
    }

    /// How far up a summit a place lies, 0 off it to 1 at its top.
    pub fn summit_weight(&self, near: &RangeNear, x: f64, z: f64) -> f64 {
        self.summit_form(near, x, z).1 .0
    }

    /// The steepness from a place's relief `(m, age, band, hill, v)`.
    fn steep_of(level: usize, coast: f64, r: (f64, f64, f64, f64, f64)) -> f64 {
        let (m, age, band, hill, v) = r;
        let plain = PLAIN[level] * hill;
        let range = (OLD[level] + age * (YOUNG[level] - OLD[level])) * v;
        let s = (plain + m * (range - plain).max(0.0)).max(band * BAND[level] * v);
        s * shore(level, coast)
    }

    /// Ranges and plateaus, for `seed`.
    pub fn new(seed: u64) -> Self {
        Self::build(seed, true)
    }

    /// Ranges alone: what the prototype's `relief` gives with its plateau table
    /// empty. The comparison with the prototype runs on this, because plateaus
    /// are a function of their cell here and a table there.
    pub fn ranges_only(seed: u64) -> Self {
        Self::build(seed, false)
    }

    /// The same relief on the land of `rules`: the plateaus ask that land
    /// whether their ring stands dry.
    pub fn with_rules(mut self, rules: LandRules) -> Self {
        *self.shared.lock().unwrap() = Shared::on(LandField::with_rules(self.seed, rules));
        self.shaped = rules.field == Field::Arms;
        self.isles = rules
            .islands
            .then(|| LandField::with_rules(self.seed, rules));
        self
    }

    /// On an island the land is at least [`ISLAND_STEEP`], so that it stands
    /// high enough over the water to show (`docs/LAND.md` §4.2).
    fn on_an_island(&self, level: usize, x: f64, z: f64, steep: f64) -> f64 {
        let Some(land) = &self.isles else {
            return steep;
        };
        if steep >= ISLAND_STEEP[level].max(GROUP_STEEP[level]) {
            return steep;
        }
        match land.on_island(level, x, z) {
            Some(IslandKind::Lone) => steep.max(ISLAND_STEEP[level]),
            Some(IslandKind::Group) => steep.max(GROUP_STEEP[level]),
            None => steep,
        }
    }

    /// The same land with rock layers (§12.15). Nothing in the game asks for
    /// this yet.
    pub fn with_rock(mut self) -> Self {
        self.rock = Some(Stack::with_top(self.seed, false, CLIMB_TOP));
        self
    }

    /// The same land with summits that stand alone and patches of steep hills.
    pub fn with_summits(mut self) -> Self {
        self.summits = true;
        self
    }

    /// The same steepness again, for other maps of this land.
    pub fn anew(&self) -> Self {
        let fresh = Self {
            rock: self.rock.clone(),
            parts: self.parts,
            summits: self.summits,
            ..Self::build(self.seed, self.plateaus)
        };
        // On the same land: the plateaus ask it, and the islands' floor.
        let rules = self.shared.lock().unwrap().land.rules();
        if rules == LandRules::AS_BUILT {
            fresh
        } else {
            fresh.with_rules(rules)
        }
    }

    /// The layers with only some of the tilts (the prototype's `ROCK` modes 1, 5
    /// and 9): `folds`, `faults`. For the comparison and nothing else.
    pub fn with_rock_parts(mut self, folds: bool, faults: bool) -> Self {
        self.rock = Some(Stack::new(self.seed, false));
        self.parts = (folds, faults);
        self
    }

    /// The same land with rock layers all of hardness 1: the proof that the rock's
    /// machinery adds nothing of its own (the maps equal the plain ones).
    pub fn with_uniform_rock(mut self) -> Self {
        self.rock = Some(Stack::new(self.seed, true));
        self
    }

    fn fold_of(&self, x: f64, z: f64, r: (f64, f64, f64, f64, f64)) -> f64 {
        if self.parts.0 {
            fold_tilt(self.seed, x, z, r.0, r.1)
        } else {
            0.0
        }
    }

    fn build(seed: u64, plateaus: bool) -> Self {
        Self {
            seed,
            plateaus,
            rock: None,
            parts: (true, true),
            summits: false,
            isles: None,
            shaped: false,
            shared: Mutex::new(Shared::on(LandField::new(seed))),
        }
    }

    /// The plateau of cell `(i, j)`, if the rule puts one there: a centre
    /// jittered inside the cell, a radius of 23 to 50 km, and the whole ring on
    /// land. A function of the seed and the cell alone.
    pub fn plateau(&self, i: i64, j: i64) -> Option<Plateau> {
        let mut shared = self.shared.lock().unwrap();
        self.decided(&mut shared, i, j)
    }

    fn decided(&self, shared: &mut Shared, i: i64, j: i64) -> Option<Plateau> {
        if let Some(found) = shared.known.get(&(i, j)) {
            return *found;
        }
        let found = self.decide(&shared.land, i, j);
        shared.known.insert((i, j), found);
        found
    }

    fn decide(&self, land: &LandField, i: i64, j: i64) -> Option<Plateau> {
        let h = hash(self.seed + 97, i, j);
        let (cx, cz, radius) = (
            (i as f64 + 0.2 + 0.6 * lo01(h)) * PLATEAU_CELL_KM,
            (j as f64 + 0.2 + 0.6 * hi01(h)) * PLATEAU_CELL_KM,
            23.0 + 27.0 * lo01(h >> 11),
        );
        let accepted = lo01(h >> 23) < PLATEAU_CHANCE && {
            let p = Plateau { cx, cz, radius };
            // Every place within reach of the ring (its band, and the outer foot)
            // along 32 rays must be land: walk each ray out in steps and
            // test the places the ring's weight is not zero at, or within the foot.
            RING_DIRECTIONS.iter().all(|&(gx, gz)| {
                let (mut d, end) = if self.shaped {
                    (0.3 * radius, 2.6 * radius)
                } else {
                    (0.5 * radius, 1.6 * radius)
                };
                while d < end {
                    let (qx, qz) = (cx + d * gx, cz + d * gz);
                    let from = if self.shaped {
                        self.ring_distance(&p, qx, qz)
                    } else {
                        d
                    };
                    let off = (from - self.ring_edge(&p, qx, qz)).abs();
                    if off < RING_HALF_WIDTH_KM + RING_FOOT_KM
                        && land.sample(qx * 1000.0, qz * 1000.0).0 <= RING_LAND_MARGIN
                    {
                        return false;
                    }
                    d += RING_STEP_KM;
                }
                true
            })
        };
        accepted.then_some(Plateau { cx, cz, radius })
    }

    /// How far from the centre of `p` the ring's edge runs at `(qx, qz)` km: the
    /// radius, wobbled by two noises (up to 1.46 radii).
    pub fn ring_edge(&self, p: &Plateau, qx: f64, qz: f64) -> f64 {
        let (s, r) = (self.seed, p.radius);
        if self.shaped {
            return r
                * (1.0
                    + 0.36 * gradient_noise(s + 39, qx / r, qz / r)
                    + 0.16 * gradient_noise(s + 40, qx / r * 3.1, qz / r * 3.1)
                    + 0.08 * gradient_noise(s + 44, qx / r * 8.3, qz / r * 8.3));
        }
        r * (1.0
            + 0.34 * gradient_noise(s + 39, qx / r, qz / r)
            + 0.12 * gradient_noise(s + 40, qx / r * 3.1, qz / r * 3.1))
    }

    /// How far `(qx, qz)` km is from the centre of `p`, as its ring measures
    /// it: the plain distance, and on the decided land a shorter one along
    /// the plateau's long axis, which a hash of its place turns.
    fn ring_distance(&self, p: &Plateau, qx: f64, qz: f64) -> f64 {
        let (dx, dz) = (qx - p.cx, qz - p.cz);
        if !self.shaped {
            return (dx * dx + dz * dz).sqrt();
        }
        let h = hash(self.seed + 96, p.cx.floor() as i64, p.cz.floor() as i64);
        let (ax, az) = (lo01(h) - 0.5, hi01(h) - 0.5);
        let l = (ax * ax + az * az).sqrt().max(1e-6);
        let (ax, az) = (ax / l, az / l);
        // 1.3 to 2.1 times as long as wide.
        let stretch = (1.3 + 0.8 * lo01(h >> 21)).sqrt();
        let along = (dx * ax + dz * az) / stretch;
        let across = (dz * ax - dx * az) * stretch;
        (along * along + across * across).sqrt()
    }

    /// The candidates of the nine cells around `(i, j)`, in the order of rows
    /// from the one before to the one after: all under one lock.
    fn nine(&self, i: i64, j: i64) -> [Option<Plateau>; 9] {
        let mut shared = self.shared.lock().unwrap();
        let mut out = [None; 9];
        for (k, slot) in out.iter_mut().enumerate() {
            *slot = self.decided(&mut shared, i + k as i64 % 3 - 1, j + k as i64 / 3 - 1);
        }
        out
    }

    /// The ring's weight, and how far inside a plateau the place is, both 0 to 1:
    /// the ring's weight is 1 on its edge, the inside weight is 0 on the edge and
    /// 1 from one ring-half-width in.
    pub(super) fn ring(&self, near: &RangeNear, qx: f64, qz: f64) -> (f64, f64) {
        if !self.plateaus {
            return (0.0, 0.0);
        }
        let (i, j) = (
            (qx / PLATEAU_CELL_KM).floor() as i64,
            (qz / PLATEAU_CELL_KM).floor() as i64,
        );
        let candidates = near.plateaus.get(i, j, || self.nine(i, j));
        let (mut band, mut inside) = (0.0f64, 0.0f64);
        for p in candidates.iter().flatten() {
            let d = self.ring_distance(p, qx, qz);
            if d > RING_REACH * p.radius * if self.shaped { 1.12 } else { 1.0 } + 10.0 {
                continue;
            }
            let e = self.ring_edge(p, qx, qz);
            band = band.max(smooth(1.0 - (d - e).abs() / RING_HALF_WIDTH_KM));
            inside = inside.max(smooth((e - d) / RING_HALF_WIDTH_KM));
        }
        (band, inside)
    }

    /// The prototype's `relief` at a place in blocks: `(range weight, age, ring
    /// weight, plain roughness, local variation)`.
    fn relief(&self, near: &RangeNear, x: f64, z: f64) -> (f64, f64, f64, f64, f64) {
        let s = self.seed;
        let (wx, wz, rx, rz) = warped(s, x, z);
        let (middle, strong) = ribbon(s, (wx, wz, rx, rz));
        let m = middle * strong;
        let (band, inside) = self.ring(near, x / 1000.0, z / 1000.0);
        // Inside a plateau the land is plain: a range does not cross it.
        let m = if self.shaped {
            // On the decided land a range that would cross shows as low rises
            // on the floor: a plateau is not one flat field.
            let calm = 0.55 + 0.45 * (0.5 + 0.5 * gradient_noise(s + 45, rx / 31.0, rz / 31.0));
            m * (1.0 - inside * calm)
        } else {
            m * (1.0 - inside)
        };
        let age = smooth((gradient_noise(s + 38, rx / 520.0, rz / 520.0) + 0.28) / 0.5);
        let v = 0.72 + 0.56 * (0.5 + 0.5 * gradient_noise(s + 42, wx / 26.0, wz / 26.0));
        (m, age, band, roughness(s, rx, rz), v)
    }

    /// The folds' tilt at a place, blocks, whether or not this land climbs with
    /// the rock: what [`fold`](Steepness::fold) gives with the rock on. The
    /// canyons' walls show the layers either way (§12.21.8).
    pub(crate) fn rock_fold(&self, near: &RangeNear, x: f64, z: f64) -> f64 {
        self.folds(near, x, z)
    }

    /// What the tilt of map level 3 is read from over the columns `[min, max]`
    /// ([`tilt_over`](Self::tilt_over)); `None` for a land without rock.
    pub(crate) fn tilts(&self, min: [i32; 2], max: [i32; 2]) -> Option<Tilts> {
        let rock = self.rock.as_ref();
        rock.map(|_| Tilts::over(self.seed, min, max, self.parts.1))
    }

    /// The faults of the rock this land climbs through, to find by the side of any column of
    /// `[min, max]` for places at most `reach` blocks away.
    pub(crate) fn faults(&self, min: [i32; 2], max: [i32; 2], reach: f64) -> Vec<(FaultLine, f64)> {
        match self.rock {
            Some(_) if self.parts.1 => Side::faults(self.seed, min, max, reach),
            _ => Vec::new(),
        }
    }

    /// The seed the faults bend by.
    pub(crate) fn seed(&self) -> u64 {
        self.seed
    }

    /// The tilt of the rock at a column of map level 3, 1/256 block, by `tilts`.
    pub(crate) fn tilt_over(&self, tilts: &Tilts, near: &RangeNear, x: i32, z: i32) -> i32 {
        tilts.at(x, z, |x, z| self.fold(near, 3, x, z))
    }

    /// The folds' tilt at a place, blocks. Beside every range there is none, and the
    /// ribbon alone says so: the rest of the relief is not asked for there.
    fn folds(&self, near: &RangeNear, x: f64, z: f64) -> f64 {
        #[cfg(test)]
        FOLDS.set(FOLDS.get() + 1);
        let (middle, strong) = ribbon(self.seed, warped(self.seed, x, z));
        if middle * strong == 0.0 {
            return 0.0;
        }
        let r = self.relief(near, x, z);
        fold_tilt(self.seed, x, z, r.0, r.1)
    }

    /// The range weight and the age at a place (the comparison with the prototype
    /// reads both).
    pub fn range_and_age(&self, near: &RangeNear, x: f64, z: f64) -> (f64, f64) {
        let r = self.relief(near, x, z);
        (r.0, r.1)
    }

    /// The range weight at a place, 0 to 1: a test reads where the ranges are.
    pub fn range_weight(&self, near: &RangeNear, x: f64, z: f64) -> f64 {
        self.relief(near, x, z).0
    }

    /// The ring weight at a place, 0 to 1.
    pub fn ring_weight(&self, near: &RangeNear, x: f64, z: f64) -> f64 {
        self.ring(near, x / 1000.0, z / 1000.0).0
    }
}

#[cfg(test)]
thread_local! {
    /// How many times this thread worked out the folds at a place.
    pub(crate) static FOLDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl Steepness for RangeSteepness {
    type Near = RangeNear;

    fn near(&self, min: [f64; 2], max: [f64; 2]) -> RangeNear {
        let plateau = |at: [f64; 2]| {
            let cell = |v: f64| (v / 1000.0 / PLATEAU_CELL_KM).floor() as i64;
            (cell(at[0]), cell(at[1]))
        };
        let summit = |at: [f64; 2], by: i64| {
            let cell = |v: f64| summits::first_cell(v) + by;
            (cell(at[0]), cell(at[1]))
        };
        RangeNear {
            plateaus: Slots::over(self.plateaus, plateau(min), plateau(max)),
            summits: Slots::over(self.summits, summit(min, 0), summit(max, 1)),
        }
    }

    fn steep(&self, near: &RangeNear, level: usize, x: f64, z: f64, coast: f64) -> f64 {
        let r = self.relief(near, x, z);
        self.on_an_island(level, x, z, self.steep_at(near, level, x, z, coast, r))
    }

    fn node(&self, near: &RangeNear, level: usize, x: f64, z: f64, coast: f64) -> (f64, i32) {
        let r = self.relief(near, x, z);
        let steep = self.on_an_island(level, x, z, self.steep_at(near, level, x, z, coast, r));
        match self.rock {
            Some(ref stack) if level >= 2 => {
                let (fac, throw) = fault(self.seed, x, z, super::SPACING[level]);
                // (The proof stack leaves the steepness alone: it proves the
                // machinery, and a fault's factor is not machinery.)
                let fac = if stack.is_uniform() || !self.parts.1 {
                    1.0
                } else {
                    fac
                };
                let tilt = self.fold_of(x, z, r) + if self.parts.1 { throw } else { 0.0 };
                (steep * fac, (tilt * 256.0).floor() as i32)
            }
            _ => (steep, 0),
        }
    }

    fn tilt(&self, near: &RangeNear, level: usize, x: f64, z: f64) -> i32 {
        match self.rock {
            Some(_) if level >= 2 => {
                let fold = self.fold(near, level, x, z);
                self.tilt_with_fold(near, level, x, z, fold)
            }
            _ => 0,
        }
    }

    fn fold(&self, near: &RangeNear, level: usize, x: f64, z: f64) -> f64 {
        match self.rock {
            Some(_) if level >= 2 && self.parts.0 => self.folds(near, x, z),
            _ => 0.0,
        }
    }

    fn tilt_with_fold(&self, _near: &RangeNear, level: usize, x: f64, z: f64, fold: f64) -> i32 {
        match self.rock {
            Some(_) if level >= 2 => {
                let throw = if self.parts.1 {
                    fault(self.seed, x, z, super::SPACING[level]).1
                } else {
                    0.0
                };
                ((fold + throw) * 256.0).floor() as i32
            }
            _ => 0,
        }
    }

    fn rock(&self) -> Option<&Stack> {
        self.rock.as_ref()
    }

    fn allows_basin(&self, near: &RangeNear, x: f64, z: f64) -> bool {
        let (m, _, band, _, _) = self.relief(near, x, z);
        m <= 0.12 && band <= 0.05 && !self.lifts_within(near, x, z, 0.0)
    }

    /// Map level 0 has none: a summit is smaller than one of its nodes.
    fn lift(&self, near: &RangeNear, level: usize, x: f64, z: f64) -> f64 {
        if level == 0 {
            return 0.0;
        }
        self.summit_form(near, x, z).0
    }

    fn lifts_within(&self, near: &RangeNear, x: f64, z: f64, within: f64) -> bool {
        debug_assert!(within <= LIFTS_WITHIN);
        let mut any = false;
        self.summits_by(near, (x, z), within, |_| any = true);
        any
    }

    fn round_a_mountain(&self, near: &RangeNear, x: f64, z: f64) -> (f64, f64) {
        let mut at = (x, z);
        self.summits_by(near, (x, z), summits::ROUND_WITHIN, |s| {
            at = s.round(at.0, at.1)
        });
        at
    }

    /// A summit's top is a node of map level 1, so nothing stands higher over that level than
    /// its nodes say. Between the nodes of a finer level its form still rises.
    fn lift_above(&self, near: &RangeNear, level: usize, x: f64, z: f64) -> f64 {
        let (within, mut rises) = (1.5 * SPACING[level], 0.0f64);
        if level >= 2 {
            self.summits_by(near, (x, z), within, |s| {
                let up = s.high * s.form(self.seed, x, z).0;
                rises = rises.max((s.high - up).min(STEEPEST * within));
            });
        }
        rises
    }
}
