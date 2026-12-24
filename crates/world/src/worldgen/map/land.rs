//! The land field: where the sea is and where the land is.
//!
//! One smooth field, positive on land and negative at sea
//! (`docs/PHASE3_ARCHITECTURE.md` §12.4): warped gradient noise of eleven
//! octaves, with **inland seas** cut into it. The field is a function of the
//! seed and the place alone; the sea's share of the world is the constant
//! [`SEA_BIAS`](super::provisional::SEA_BIAS), not something found by sampling
//! the world.
//!
//! An inland sea is a function of its own 196 km cell (§12.8, #350 decision 1):
//! the cell's hash gives a jittered centre and a radius, and the sea exists only
//! if the whole disc around the centre is land, so it never cuts a coast. A cell
//! is decided once per [`LandField`] and remembered, because the decision costs
//! a few hundred samples of the field.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use super::gradient::{clamp01, gradient_noise};
use super::hashing::{hash, hi01, lo01};
use super::lakes::Lake;
use super::provisional::{
    ARM_DEPTH, ARM_FLOOR, ARM_KM, ARM_ROUGH, ARM_SHARE, ARM_SHORE, ARM_SPREAD, ARM_STRIP_KM,
    ARM_WIDTH, ARM_WIDTH_KM, INLAND_DISC_STEPS, INLAND_DISC_STEPS_DECIDED, SEA_BIAS,
    SEA_BIAS_DECIDED,
};
use super::provisional::{
    GROUP_KM, GROUP_LEVEL, INLAND_KEEP_DECIDED, ISLAND_CELL, ISLAND_CLEAR, ISLAND_PEAK,
    ISLAND_RADIUS, ISLAND_WOBBLE, LAKE_ISLAND_RADIUS,
};

/// Blocks per kilometre: positions are in blocks, the field is written in km.
const KM: f64 = 1000.0;
/// One inland-sea candidate per cell of this many km.
const CELL_KM: f64 = 196.0;
/// Octave gain of the base field.
const GAIN: f64 = 0.48;

/// How far from zero the field is always the exact sum of its octaves, and so
/// continuous: beyond it a sample may stop early ([`LandField::base`]). The
/// ramp from a shore, the lattice's coast zone and the edges that are sampled
/// for a coast all read the field under this.
const EXACT: f64 = 0.12;
/// The most the octaves an early stop leaves out can add up to.
const REST: f64 = GAIN / (1.0 - GAIN);
/// How much of an arm's half width is its flat core (`docs/LAND.md` §3.1): the
/// arm is at its full depth over the inner 45%, so its head is blunt.
const ARM_CORE: f64 = 0.45;

/// The octaves of the base field that are its broad shape; the rest is the
/// fine part a coast is ragged by, 32 km and under.
const BROAD_OCTAVES: u64 = 3;
/// Over how much of the field an arm gives way at its end, where the land's
/// broad shape comes up to its depth.
const ARM_TAIL: f64 = 0.2;
/// The most of the fine octaves that moves an arm's shore: they add up to
/// twice this at the very most, and hardly ever to this.
const FINE_MOST: f64 = 0.10;
/// The least an arm's shore rises, as a share of [`ARM_SHORE`]: the flattest
/// strip. The steepest is as much over it as this is under.
const SHORE_LEAST: f64 = 0.4;

/// A sum of the base field.
#[derive(Clone, Copy, Debug)]
struct Base {
    sum: f64,
    /// The fine octaves' part of it, if the sum is the whole one.
    fine: Option<f64>,
}

/// Which field says land or sea (`docs/LAND.md` §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// The field the game has: 45% sea, closed continents.
    AsBuilt,
    /// The owner's division (#569): 25 to 30% sea, with arms of the sea that
    /// wind into the land.
    Arms,
}

/// **The one switch that says which land** (`docs/LAND.md` §7, issue #569).
/// [`AS_BUILT`](Self::AS_BUILT) is the land the game has and stays so until
/// the design's last step; each step fills in a part of
/// [`DECIDED`](Self::DECIDED), which is tried through
/// [`Maps::with_rules`](super::maps::Maps::with_rules).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LandRules {
    /// The sea's share and its arms (step 1).
    pub field: Field,
    /// An island in every cell of open sea and in a large lake (step 2).
    pub islands: bool,
    /// The climate at half its scale (step 3, `docs/BIOMES.md`); not built yet.
    pub climate: bool,
    /// Many pans that the climate fills (step 4); not built yet.
    pub pans: bool,
    /// The rock in the climb, passes, hills and deltas (step 5); not built yet.
    pub ranges: bool,
}

impl LandRules {
    /// The land as the game has it.
    pub const AS_BUILT: Self = Self {
        field: Field::AsBuilt,
        islands: false,
        climate: false,
        pans: false,
        ranges: false,
    };
    /// The land as the owner decided it, as far as it is built.
    pub const DECIDED: Self = Self {
        field: Field::Arms,
        islands: true,
        climate: false,
        pans: false,
        ranges: false,
    };
}

/// The coarsest map level that sees the groups of islands: one of them may be
/// some km wide, more than the finest level's window reaches from a shore.
pub const GROUP_LEVEL_SEEN: usize = 2;
/// The land field at a group's island rises by this for each unit its noise
/// stands over the water's edge.
const GROUP_PEAK: f64 = 0.5;
/// The least an island of a group stands over the water's edge, in the units
/// of of the field (`group`): what is lower is a shoal, so that no island is a
/// few blocks on a spike (#614). The field there is zero, so it is continuous.
const GROUP_LEAST: f64 = 0.01;
/// Half the least width of an island of a group, in blocks.
const GROUP_WIDE: f64 = 16.0;
/// The side, in blocks, of the world-aligned cells in which an island of a
/// group is let stand or refused for the land near it, as a whole.
const CLEAR_CELL: f64 = 32.0;

/// A lone island with its shape: see [`LandField::lone`].
struct Lone {
    /// The island: its middle and its half width.
    isle: Island,
    /// Its long axis, a unit vector.
    axis: (f64, f64),
    /// How many times as long as wide it is.
    long: f64,
    /// The smaller ones beside it: middle and radius.
    beside: [(f64, f64, f64); 2],
    /// How many of those there are.
    count: usize,
    /// How far from its middle its land reaches at most.
    reach: f64,
}

/// The land field over which land 9 km off is taken to stand high enough to
/// be in sight: no lone island is put in front of it.
const LAND_SEEN: f64 = 0.3;

/// Which kind of island a place stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandKind {
    /// One of a cell of its own, far from the others.
    Lone,
    /// One of a group or a chain.
    Group,
}

/// The coarsest map level that sees the lone islands: the finest one. An island
/// has no river of the coarser levels and may stand between their nodes.
pub const ISLAND_LEVEL: usize = 3;

/// An island: its middle and its radius, in blocks (`docs/LAND.md` §4.2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Island {
    pub x: f64,
    pub z: f64,
    pub radius: f64,
}

/// The island of a lake, if it has one (`docs/LAND.md` §4.2): a lake with a
/// radius over [`LAKE_ISLAND_RADIUS`] has one by its id, one time in three,
/// beside the line from its inflow to its outlet and wholly in its water. A
/// pure function of the lake's record.
///
/// The rule only: the ground of a lake does not read it yet (step 2's open
/// end, `docs/LAND.md` §8.1).
pub fn lake_island(lake: &Lake) -> Option<Island> {
    let h = hash(lake.id, 83, 0);
    if lake.r <= LAKE_ISLAND_RADIUS || !h.is_multiple_of(3) {
        return None;
    }
    // Across the lake's long axis, which its river runs along: 0.35 radii to
    // one side, and up to 0.4 along it either way.
    let side = if (h >> 8) & 1 == 0 { 1.0 } else { -1.0 };
    let along = (lo01(h >> 16) - 0.5) * 0.8 * lake.r;
    let across = side * 0.35 * lake.r;
    let isle = Island {
        x: lake.x + along * lake.ux - across * lake.uz,
        z: lake.z + along * lake.uz + across * lake.ux,
        radius: (0.10 + 0.06 * hi01(h >> 16)) * lake.r,
    };
    // Wholly in the water, a twentieth of the lake's radius clear of its
    // shore: eight places round the island's edge, the corners at 0.7.
    let reach = isle.radius + 0.05 * lake.r;
    let ring = [
        (1.0, 0.0),
        (0.7, 0.7),
        (0.0, 1.0),
        (-0.7, 0.7),
        (-1.0, 0.0),
        (-0.7, -0.7),
        (0.0, -1.0),
        (0.7, -0.7),
    ];
    ring.iter()
        .all(|&(a, b)| lake.sdf(isle.x + a * reach, isle.z + b * reach) < 0.0)
        .then_some(isle)
}

/// An arm of the sea at a place (`docs/LAND.md` §3.1): a band along the zero
/// line of a slow noise, which winds.
#[derive(Clone, Copy, Debug)]
struct Arm {
    /// How deep the arm cuts into the field at its core here: `ARM_DEPTH`
    /// times the mask that leaves a third of the world without arms.
    depth: f64,
    /// How far the place is from the arm's middle line, in the noise's own
    /// units, and the arm's half width there in the same units.
    off: f64,
    width: f64,
    /// How fast the field rises from the arm's shore here, per unit of the
    /// noise: [`ARM_SHORE`], less where the shore is a flat strip.
    shore: f64,
}

/// The ease of an arm's side, 0 to 1 on 0 to 1: two parabolas, so that its
/// inverse is a square root and the shore can be found exactly.
fn ease(c: f64) -> f64 {
    if c < 0.5 {
        2.0 * c * c
    } else {
        1.0 - 2.0 * (1.0 - c) * (1.0 - c)
    }
}

/// The inverse of [`ease`].
fn ease_inverse(y: f64) -> f64 {
    if y < 0.5 {
        (y / 2.0).sqrt()
    } else {
        1.0 - ((1.0 - y) / 2.0).sqrt()
    }
}

impl Arm {
    /// The arm at `(qx, qz)` km, or `None` where the mask leaves the world
    /// without arms. Six noise reads, one where there is none.
    fn at(seed: u64, qx: f64, qz: f64) -> Option<Self> {
        let k = ARM_KM;
        let mask =
            clamp01(1.5 * gradient_noise(seed + 76, qx / (2.2 * k), qz / (2.2 * k)) + ARM_SHARE);
        if mask <= 0.0 {
            return None;
        }
        let wx = qx + 0.35 * k * gradient_noise(seed + 71, qx / (0.9 * k), qz / (0.9 * k));
        let wz = qz + 0.35 * k * gradient_noise(seed + 72, qx / (0.9 * k), qz / (0.9 * k));
        let n = gradient_noise(seed + 73, wx / k, wz / k)
            + 0.35 * gradient_noise(seed + 74, wx / (0.37 * k) + 5.3, wz / (0.37 * k) - 2.1);
        // The width runs from a strait to a basin over some tens of km, and
        // the shore from a wide flat strip to land that stands up at once.
        let u =
            0.5 + 0.5 * gradient_noise(seed + 75, qx / ARM_WIDTH_KM + 1.7, qz / ARM_WIDTH_KM - 4.2);
        let v =
            0.5 + 0.5 * gradient_noise(seed + 77, qx / ARM_STRIP_KM - 3.1, qz / ARM_STRIP_KM + 0.6);
        Some(Self {
            depth: ARM_DEPTH * mask,
            off: n.abs(),
            width: ARM_WIDTH * (ARM_FLOOR + ARM_SPREAD * u * u * u),
            shore: ARM_SHORE * (SHORE_LEAST + (2.0 - 2.0 * SHORE_LEAST) * v),
        })
    }

    /// How much the arm takes off the field here: its depth in the core, easing
    /// to nothing at its edge.
    fn cut(&self) -> f64 {
        self.depth * ease(clamp01((1.0 - self.off / self.width) / (1.0 - ARM_CORE)))
    }

    /// Whether the place is so far from the arm that the field there is over
    /// [`EXACT`] whenever the base field is: the arm need not be looked at.
    /// Before the base's fine octaves have moved the arm's edge: they move it
    /// by [`FINE_MOST`] at most.
    fn far(&self) -> bool {
        (self.off - ARM_ROUGH * FINE_MOST / ARM_SHORE - self.width) * self.shore >= EXACT
    }

    /// The field at a place whose base field is `base`, with the arm in.
    ///
    /// The arm takes its [`cut`](Self::cut) off the base, and that says where
    /// the shore is. But an arm's side is some eight times as steep in the
    /// field as an open coast, and everything that reads the field as a
    /// distance from the shore (the gentle ramp of a coast, the sea floor, the
    /// edges sampled for a coast, the far terrain's lattice) would see a fjord.
    /// So beside the shore the field is the arm's own distance from it, at an
    /// open coast's rate, where that is nearer zero: an arm has the shore of
    /// any other sea (`docs/LAND.md` §3.5).
    fn carve(&self, base: f64) -> f64 {
        let raw = base - self.cut();
        if base <= 0.0 {
            // Already sea: the arm deepens it a little way out and no further.
            let own = (self.off - self.width).min(0.0) * self.shore + base;
            return base + clamp01((base + EXACT) / EXACT) * (raw.max(own) - base);
        }
        let floor = base - self.depth;
        if floor >= 0.0 {
            // Too high for the arm to reach the sea: a valley that goes on
            // from its head.
            let own = (self.off - ARM_CORE * self.width).max(0.0) * self.shore + floor;
            return raw.min(own);
        }
        // The shore lies where the cut equals the base.
        let shore = 1.0 - (1.0 - ARM_CORE) * ease_inverse(base / self.depth);
        let own = (self.off - shore * self.width) * self.shore;
        if raw >= 0.0 {
            raw.min(own.max(0.0))
        } else {
            raw.max(own.min(0.0))
        }
    }
}

/// The land field of one seed, with the inland-sea cells it has decided so far.
///
/// The remembered cells are a private accelerator behind a mutex (§3): it could
/// be empty at any time and every answer would be the same, so any number of
/// threads may share one field.
pub struct LandField {
    seed: u64,
    rules: LandRules,
    /// The offset the field starts from: the sea's share.
    bias: f64,
    /// The rule's disc: how many 16.4 km steps (a circle of this many) must lie
    /// on land around an inland sea's centre.
    disc_steps: i64,
    inland: Mutex<BTreeMap<(i64, i64), Option<InlandSea>>>,
    /// Whether the island candidate of a cell stands, once asked: a pure
    /// function of the seed and the cell, kept so that it is worked out once.
    isles: Mutex<BTreeMap<(i64, i64), bool>>,
    /// Whether no land lies near the middle of each world-aligned cell of
    /// [`CLEAR_CELL`] blocks, as [`clear_of_land`](Self::clear_of_land) asks.
    clears: Mutex<BTreeMap<(i64, i64), bool>>,
}

/// An inland sea: centre and radius in km.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InlandSea {
    pub cx: f64,
    pub cz: f64,
    pub radius: f64,
    /// The unit vector its long axis lies along and how much longer than wide
    /// it is, as the square root: `(1, 0)` and 1 for the round sea the game
    /// has, turned and stretched on the decided land.
    pub axis: (f64, f64),
    pub stretch: f64,
}

impl InlandSea {
    /// How far `(qx, qz)` km is from the centre, measured along the sea's own
    /// axes: shorter along its long one.
    fn distance(&self, qx: f64, qz: f64) -> f64 {
        let (dx, dz) = (qx - self.cx, qz - self.cz);
        if self.stretch == 1.0 {
            return (dx * dx + dz * dz).sqrt();
        }
        let along = (dx * self.axis.0 + dz * self.axis.1) / self.stretch;
        let across = (dz * self.axis.0 - dx * self.axis.1) * self.stretch;
        (along * along + across * across).sqrt()
    }
}

impl LandField {
    /// The field the game has ([`LandRules::AS_BUILT`]).
    pub fn new(seed: u64) -> Self {
        Self::with_rules(seed, LandRules::AS_BUILT)
    }

    /// The field of `rules`.
    pub fn with_rules(seed: u64, rules: LandRules) -> Self {
        let steps = match rules.field {
            Field::AsBuilt => INLAND_DISC_STEPS,
            Field::Arms => INLAND_DISC_STEPS_DECIDED,
        };
        Self::with_rules_and_disc(seed, rules, steps)
    }

    /// A field whose inland-sea rule asks for a disc of `steps` steps of 16.4 km
    /// instead of [`INLAND_DISC_STEPS`]; a test uses it to see how the rule
    /// reacts to the disc.
    pub fn with_inland_disc(seed: u64, steps: i64) -> Self {
        Self::with_rules_and_disc(seed, LandRules::AS_BUILT, steps)
    }

    /// The field of `rules` with a disc of `steps` steps.
    pub fn with_rules_and_disc(seed: u64, rules: LandRules, steps: i64) -> Self {
        Self {
            seed,
            rules,
            bias: match rules.field {
                Field::Arms => SEA_BIAS_DECIDED,
                _ => SEA_BIAS,
            },
            disc_steps: steps,
            inland: Mutex::new(BTreeMap::new()),
            isles: Mutex::new(BTreeMap::new()),
            clears: Mutex::new(BTreeMap::new()),
        }
    }

    /// This field with another offset than its rules give: how the constant for
    /// a share of sea is found (the `land_map` example, `bias`).
    pub fn with_bias(mut self, bias: f64) -> Self {
        self.bias = bias;
        self
    }

    /// The rules this field was made for.
    pub fn rules(&self) -> LandRules {
        self.rules
    }

    /// The base field at `(qx, qz)` km, summed over `octaves`.
    ///
    /// With `cut`, the sum stops as soon as the octaves still to come can no
    /// longer change its sign by more than a margin: far from a coast the
    /// field is cheap.
    pub fn base(&self, qx: f64, qz: f64, octaves: u64, cut: bool) -> f64 {
        let top = if cut { 0.0 } else { f64::INFINITY };
        self.base_up_to(qx, qz, octaves, top).sum
    }

    /// The base field, summed until it can no longer come within [`EXACT`] of
    /// the span from zero to `top`: under zero by more than that, or over `top`
    /// by more than that. Inside the span, and that far round it, the sum is the
    /// whole one. `top` 0 is the early stop the field always had.
    fn base_up_to(&self, qx: f64, qz: f64, octaves: u64, top: f64) -> Base {
        let s = self.seed;
        let wx = qx
            + 75.0 * gradient_noise(s + 1, qx / 310.0, qz / 310.0)
            + 16.0 * gradient_noise(s + 2, qx / 75.0, qz / 75.0);
        let wz = qz
            + 75.0 * gradient_noise(s + 3, qx / 310.0, qz / 310.0)
            + 16.0 * gradient_noise(s + 4, qx / 75.0, qz / 75.0);
        let (mut u, mut v, mut a, mut c) = (wx / 260.0, wz / 260.0, 1.0, self.bias);
        let mut broad = c;
        for i in 0..octaves {
            c += a * gradient_noise(s + 10 + i, u, v);
            a *= GAIN;
            if i < BROAD_OCTAVES {
                broad = c;
            }
            let rest = a / (1.0 - GAIN) + EXACT;
            if c < -rest || c > top + rest {
                return Base {
                    sum: c,
                    fine: (i + 1 == octaves).then_some(c - broad),
                };
            }
            // Each octave is the last one, turned and doubled.
            let t = (0.8 * u - 0.6 * v) * 2.0 + 17.3;
            v = (0.6 * u + 0.8 * v) * 2.0 - 9.1;
            u = t;
        }
        Base {
            sum: c,
            fine: Some(c - broad),
        }
    }

    /// The inland sea of cell `(i, j)`, if the rule puts one there.
    ///
    /// The rule: a centre jittered inside the cell, a radius of 22 to 38 km, and
    /// the whole disc of about 100 km (`INLAND_DISC_STEPS`) around the centre on land.
    pub fn inland_sea(&self, i: i64, j: i64) -> Option<InlandSea> {
        if let Some(found) = self.inland.lock().unwrap().get(&(i, j)) {
            return *found;
        }
        let h = hash(self.seed + 98, i, j);
        let (cx, cz) = (
            (i as f64 + 0.3 + 0.4 * lo01(h)) * CELL_KM,
            (j as f64 + 0.3 + 0.4 * hi01(h)) * CELL_KM,
        );
        let mut whole_disc_is_land = true;
        let steps = self.disc_steps;
        'disc: for a in -steps..=steps {
            for b in -steps..=steps {
                if a * a + b * b <= steps * steps
                    && self.coarse(cx + a as f64 * 16.4, cz + b as f64 * 16.4) < 0.0
                {
                    whole_disc_is_land = false;
                    break 'disc;
                }
            }
        }
        let (axis, stretch) = match self.rules.field {
            Field::AsBuilt => ((1.0, 0.0), 1.0),
            Field::Arms => {
                // A direction from two hashes (no sine), and a sea 1.4 to 2.6
                // times as long as it is wide.
                let (ax, az) = (lo01(h >> 19) - 0.5, hi01(h >> 3) - 0.5);
                let l = (ax * ax + az * az).sqrt().max(1e-6);
                ((ax / l, az / l), (1.4 + 1.2 * lo01(h >> 29)).sqrt())
            }
        };
        // The decided land has more land that is far from any sea: one in three
        // of its candidates is left out, so that inland seas stay as rare.
        let kept = match self.rules.field {
            Field::AsBuilt => true,
            Field::Arms => lo01(hash(self.seed + 99, i, j)) < INLAND_KEEP_DECIDED,
        };
        let found = (whole_disc_is_land && kept).then(|| InlandSea {
            cx,
            cz,
            radius: 22.0 + 16.0 * lo01(h >> 7),
            axis,
            stretch,
        });
        self.inland.lock().unwrap().insert((i, j), found);
        found
    }

    /// The field as the inland-sea rule asks it: five octaves, with the arms in,
    /// right in its sign and rough in its size.
    fn coarse(&self, qx: f64, qz: f64) -> f64 {
        let c = self.base(qx, qz, 5, true);
        if self.rules.field == Field::AsBuilt || c <= 0.0 {
            return c;
        }
        c - Arm::at(self.seed, qx, qz).map_or(0.0, |arm| arm.cut())
    }

    /// The base field with the arms of the sea in (`docs/LAND.md` §3.1): what
    /// the inland seas are then cut into. Exact, and so continuous, wherever it
    /// lies within [`EXACT`] of zero.
    /// What the arm is at a place in km, for a probe: the base field and its
    /// fine part, then the arm's depth, distance, width and shore rate.
    pub fn arm_probe(&self, qx: f64, qz: f64) -> Option<[f64; 6]> {
        let base = self.base_up_to(qx, qz, 11, f64::INFINITY);
        let arm = Arm::at(self.seed, qx, qz)?;
        Some([
            base.sum,
            base.fine.unwrap_or(0.0),
            arm.depth,
            arm.off,
            arm.width,
            arm.shore,
        ])
    }

    fn with_arms(&self, qx: f64, qz: f64) -> f64 {
        let first = self.base_up_to(qx, qz, 11, 0.0);
        let c = first.sum;
        // Sea too deep for an arm to change, or land too high for one to come
        // near, whatever the octaves an early stop left out.
        if c <= -EXACT || c >= ARM_DEPTH + REST + 2.0 * EXACT {
            return c;
        }
        let Some(mut arm) = Arm::at(self.seed, qx, qz) else {
            return c;
        };
        // Far from the arm the field is the base, and over `EXACT` where the
        // base is.
        if arm.far() {
            return c;
        }
        // The arm is near: the base has to be whole wherever the arm can bring
        // the field to within `EXACT` of zero, which is up to its depth.
        let base = match first.fine {
            Some(_) => first,
            None => self.base_up_to(qx, qz, 11, arm.depth),
        };
        // An arm ends where the land's broad shape rises to its depth. There it
        // gives way over a short stretch: with its full depth to the last it
        // ends in a trail of pools, one in every hollow of the fine octaves,
        // in a line across the plain.
        // (By the whole field, fine octaves and all: by the broad shape alone
        // the shore there was one smooth arc, 70 km without an inlet.)
        let tail = clamp01((arm.depth - base.sum) / ARM_TAIL);
        if tail <= 0.0 {
            return base.sum;
        }
        arm.depth *= tail;
        // The arm's shore takes the fine octaves of the base field, so that it
        // is as ragged as an open coast and not the smooth curve of its noise.
        if let Some(fine) = base.fine {
            let fine = fine.clamp(-FINE_MOST, FINE_MOST);
            arm.off = (arm.off + ARM_ROUGH * fine / ARM_SHORE).max(0.0);
        }
        arm.carve(base.sum)
    }

    /// The place nearest the origin, on a lattice of `step` blocks, whose field
    /// lies in `[lo, hi]`: a place a fixed distance inland (or at a coast), for
    /// the tests and the pictures to stand on. Rings of the lattice outward from
    /// the origin, each in a fixed order, so the answer is a function of the seed.
    pub fn find_place(&self, lo: f64, hi: f64, step: f64) -> Option<(f64, f64)> {
        for ring in 0..2000i64 {
            for k in -ring..=ring {
                for (i, j) in [(k, -ring), (k, ring), (-ring, k), (ring, k)] {
                    let (x, z) = (i as f64 * step, j as f64 * step);
                    let c = self.sample(x, z).0;
                    if c >= lo && c <= hi {
                        return Some((x, z));
                    }
                }
            }
        }
        None
    }

    /// The field at a place in blocks: land above zero, sea below, and whether
    /// the sea there is an inland one.
    pub fn sample(&self, x: f64, z: f64) -> (f64, bool) {
        self.sample_level(None, ISLAND_LEVEL, x, z)
    }

    /// The field without its islands: the seas an island may stand in. Map
    /// levels 0 to 2 read this (an island has no river of theirs, `docs/LAND.md`
    /// §4.2), and the rule that says whether an island stands.
    pub fn seas(&self, x: f64, z: f64) -> (f64, bool) {
        self.sample_with(x, z, |i, j| NearList::Nine(self.nine(i, j)))
    }

    /// The island candidate of cell `(i, j)` of [`ISLAND_CELL`] blocks: a pure
    /// function of the seed and the cell, whether or not an island stands there.
    /// Its middle lies in the middle 40% of the cell, and with its shelf it
    /// never leaves the cell, so a sample looks at one candidate.
    pub fn island_candidate(&self, i: i64, j: i64) -> Island {
        let h = hash(self.seed + 81, i, j);
        let u = lo01(h >> 9);
        Island {
            x: (i as f64 + 0.3 + 0.4 * lo01(h)) * ISLAND_CELL,
            z: (j as f64 + 0.3 + 0.4 * hi01(h)) * ISLAND_CELL,
            radius: ISLAND_RADIUS.0 + (ISLAND_RADIUS.1 - ISLAND_RADIUS.0) * u,
        }
    }

    /// The island of cell `(i, j)`, if one stands there: where the candidate
    /// lies in the sea with [`ISLAND_CLEAR`] blocks of water all round it.
    pub fn island(&self, i: i64, j: i64) -> Option<Island> {
        let lone = self.lone(i, j);
        (self.rules.islands && self.island_stands(i, j, &lone)).then_some(lone.isle)
    }

    /// Whether the candidate `c` of cell `(i, j)` stands: its middle is at
    /// sea, and so is the sea round it, from its widest edge to 2.4 km
    /// beyond, in sixteen directions. So no shore, and no river's mouth, lies
    /// within 2 km of an island. (The design's rule, the field at the middle
    /// under -0.03, left an island within 2 km of 116 mouths in 1,436: the
    /// field falls off a coast at very different rates.)
    fn island_stands(&self, i: i64, j: i64, lone: &Lone) -> bool {
        let c = &lone.isle;
        if let Some(&known) = self.isles.lock().unwrap().get(&(i, j)) {
            return known;
        }
        // Sixteen directions (unit vectors to two places) at six distances: a
        // straight shore cannot pass between them nearer than 2.3 km.
        const RING: [(f64, f64); 16] = [
            (1.0, 0.0),
            (0.92, 0.38),
            (0.71, 0.71),
            (0.38, 0.92),
            (0.0, 1.0),
            (-0.38, 0.92),
            (-0.71, 0.71),
            (-0.92, 0.38),
            (-1.0, 0.0),
            (-0.92, -0.38),
            (-0.71, -0.71),
            (-0.38, -0.92),
            (0.0, -1.0),
            (0.38, -0.92),
            (0.71, -0.71),
            (0.92, -0.38),
        ];
        let edge = lone.reach;
        let deep = self.seas(c.x, c.z).0;
        // One cell in four holds one, and a hash says which of each four, so
        // that they stand in no rows: a lone island is large and shows from
        // 16 km, so land stays in sight far out without a dot in every cell.
        let pick = hash(self.seed + 91, i.div_euclid(2), j.div_euclid(2)) % 4;
        let wanted = pick == (i.rem_euclid(2) + 2 * j.rem_euclid(2)) as u64;
        // And none where high land is in sight anyway: land within 5 km
        // whose field stands high 4 km further in.
        let seen = || {
            RING.iter().step_by(2).any(|&(a, b)| {
                self.seas(c.x + a * 5000.0, c.z + b * 5000.0).0 >= 0.0
                    && self.seas(c.x + a * 9000.0, c.z + b * 9000.0).0 > LAND_SEEN
            })
        };
        // Nor where an island of a group may lie within its reach: there the
        // ground is the group's, and low at its shore.
        let grouped = || {
            self.near_a_group(c.x, c.z)
                || RING.iter().any(|&(a, b)| {
                    self.near_a_group(c.x + 0.5 * a * edge, c.z + 0.5 * b * edge)
                        || self.near_a_group(c.x + a * edge, c.z + b * edge)
                })
        };
        let stands = deep < 0.0
            && wanted
            && !seen()
            && !grouped()
            && [0.0, 0.25, 0.5, 0.75, 1.0, 1.2].iter().all(|&s| {
                let d = edge + s * ISLAND_CLEAR;
                RING.iter()
                    .all(|&(a, b)| self.seas(c.x + a * d, c.z + b * d).0 < 0.0)
            });
        self.isles.lock().unwrap().insert((i, j), stands);
        stands
    }

    /// The shape of the island of cell `(i, j)`: its long axis, how many
    /// times as long as wide it is, and the one or two smaller ones beside it.
    fn lone(&self, i: i64, j: i64) -> Lone {
        let isle = self.island_candidate(i, j);
        let h = hash(self.seed + 94, i, j);
        let unit = |h: u64| {
            let (a, b) = (lo01(h) - 0.5, hi01(h) - 0.5);
            let l = (a * a + b * b).sqrt().max(1e-6);
            (a / l, b / l)
        };
        let axis = unit(h);
        let long = 1.0 + 0.6 * lo01(h >> 13);
        // Two cells in five stand alone, two have one beside them, one has two.
        let count = [0, 0, 1, 1, 2][(h >> 5) as usize % 5];
        let mut beside = [(0.0, 0.0, 0.0); 2];
        let mut reach = isle.radius * long * (1.0 + ISLAND_WOBBLE);
        for (k, slot) in beside.iter_mut().enumerate().take(count) {
            let g = hash(self.seed + 95, i * 2 + k as i64, j);
            let (a, b) = unit(g);
            // Off the main island's own edge, whichever way its axis lies.
            let away = isle.radius * (1.55 + 0.45 * lo01(g >> 17));
            let (along, across) = (a * away * long, b * away);
            let r = isle.radius * (0.25 + 0.25 * lo01(g >> 27));
            *slot = (
                isle.x + along * axis.0 - across * axis.1,
                isle.z + along * axis.1 + across * axis.0,
                r,
            );
            reach = reach.max(away * long + r * (1.0 + ISLAND_WOBBLE));
        }
        Lone {
            isle,
            axis,
            long,
            beside,
            count,
            reach,
        }
    }

    /// How far `(x, z)` is from the middle of the island of its cell, as a
    /// share of the island's edge there (under 1: on the island), if the place
    /// lies within the island's shelf, which ends at 2. The nearest of the
    /// island and the smaller ones beside it.
    fn island_near(&self, x: f64, z: f64) -> Option<f64> {
        if !self.rules.islands {
            return None;
        }
        let (i, j) = (
            (x / ISLAND_CELL).floor() as i64,
            (z / ISLAND_CELL).floor() as i64,
        );
        let lone = self.lone(i, j);
        let c = &lone.isle;
        let (dx, dz) = (x - c.x, z - c.z);
        if (dx * dx + dz * dz).sqrt() >= 2.0 * lone.reach {
            return None;
        }
        // The outline is pulled at by three noises, from the island's own
        // size down to a sixth of it: no island is round, and no two alike.
        let s = self.seed;
        let pulled = |r: f64| {
            let (w, v, u) = (1.2 * r, 0.45 * r, 0.17 * r);
            r * (1.0
                + ISLAND_WOBBLE
                    * (0.5 * gradient_noise(s + 82, x / w, z / w)
                        + 0.3 * gradient_noise(s + 90, x / v, z / v)
                        + 0.2 * gradient_noise(s + 96, x / u, z / u)))
        };
        let along = (dx * lone.axis.0 + dz * lone.axis.1) / lone.long;
        let across = dz * lone.axis.0 - dx * lone.axis.1;
        let mut t = (along * along + across * across).sqrt() / pulled(c.radius);
        for &(bx, bz, r) in &lone.beside[..lone.count] {
            let d = ((x - bx) * (x - bx) + (z - bz) * (z - bz)).sqrt();
            t = t.min(d / pulled(r));
        }
        (t < 2.0 && self.island_stands(i, j, &lone)).then_some(t)
    }

    /// Whether a lone island's land may lie in the blocks `[min, max]`: the
    /// cells whose island reaches the area, each asked whether it stands. For
    /// the bound of an area whose map level does not see the islands: over
    /// open sea with no island the bound stays the water's.
    pub fn lone_in(&self, min: [i32; 2], max: [i32; 2]) -> bool {
        if !self.rules.islands {
            return false;
        }
        // An island's land lies in its own cell (`island_near` reads no other).
        let cell = |v: i32| (f64::from(v) / ISLAND_CELL).floor() as i64;
        let (i0, i1) = (cell(min[0]), cell(max[0]));
        let (j0, j1) = (cell(min[1]), cell(max[1]));
        if (i1 - i0 + 1) * (j1 - j0 + 1) > 36 {
            return true;
        }
        (j0..=j1).any(|j| {
            (i0..=i1).any(|i| {
                let lone = self.lone(i, j);
                let c = &lone.isle;
                let dx = (f64::from(min[0]) - c.x)
                    .max(c.x - f64::from(max[0]))
                    .max(0.0);
                let dz = (f64::from(min[1]) - c.z)
                    .max(c.z - f64::from(max[1]))
                    .max(0.0);
                dx * dx + dz * dz <= lone.reach * lone.reach && self.island_stands(i, j, &lone)
            })
        })
    }

    /// Where the groups of islands are, 0 to 1 at a place in km: a slow noise
    /// that leaves two thirds of the world's water empty of them.
    fn group_mask(&self, qx: f64, qz: f64) -> f64 {
        if !self.rules.islands {
            return 0.0;
        }
        clamp01(2.5 * (gradient_noise(self.seed + 84, qx / GROUP_KM, qz / GROUP_KM) - 0.12))
    }

    /// The most [`group`](Self::group) can be at a place, whatever the sea
    /// there: under zero where no island of a group can stand.
    fn group_most(&self, x: f64, z: f64) -> f64 {
        let (qx, qz) = (x / KM, z / KM);
        let m = self.group_mask(qx, qz);
        if m <= 0.0 {
            return -1.0;
        }
        let s = self.seed;
        // A chain along the zero line of a slow noise: a drowned ridge.
        // The noise's own zero lines like to run along its lattice, so it is
        // read in a frame turned by 37 degrees, bent by a slower noise, with
        // a second one in a frame turned by 60: no chain runs along an axis.
        let (ux, uz) = (0.8 * qx - 0.6 * qz, 0.6 * qx + 0.8 * qz);
        let (vx, vz) = (0.5 * qx + 0.866 * qz, 0.5 * qz - 0.866 * qx);
        let bend = 0.4 * gradient_noise(s + 92, vx / 61.0 + 0.19, vz / 61.0 + 0.57);
        let line = gradient_noise(s + 85, ux / 38.0 + 0.37 + bend, uz / 38.0 + 0.61 - bend)
            + 0.4 * gradient_noise(s + 93, vx / 17.0 + 0.23, vz / 17.0 + 0.71);
        let chain = (1.0 - line.abs() / 0.12).max(0.0);
        // The islands themselves: the sizes of a field's octaves, from a rock
        // of tens of blocks to an island of some km, and outlines to match.
        // Each in one of the two turned frames, for the same reason.
        let blob = 0.55 * gradient_noise(s + 86, vx / 5.0 + 0.31, vz / 5.0 + 0.77)
            + 0.30 * gradient_noise(s + 87, ux / 1.7 + 0.13, uz / 1.7 + 0.59)
            + 0.16 * gradient_noise(s + 88, vx / 0.55 + 0.41, vz / 0.55 + 0.29)
            + 0.08 * gradient_noise(s + 89, ux / 0.18 + 0.67, uz / 0.18 + 0.43);
        m * (0.45 * chain + 0.20) + blob - GROUP_LEVEL
    }

    /// Whether an island of a group, or its shelf, may lie at `(x, z)`: there
    /// the far terrain's lattice reads the field itself.
    pub fn near_a_group(&self, x: f64, z: f64) -> bool {
        self.group_most(x, z) > -0.15
    }

    /// How far over the water's edge a group's island stands at `(x, z)`,
    /// where the sea without islands is `c` deep in the field: over zero on an
    /// island. Groups keep near the land and thin out in the open sea.
    fn group(&self, x: f64, z: f64, c: f64) -> f64 {
        let near = clamp01((-c - 0.04) / 0.05);
        if near <= 0.0 {
            return -1.0;
        }
        let most = self.group_most(x, z);
        if most <= -GROUP_LEVEL {
            return most;
        }
        let far = 1.0 - 0.7 * clamp01((-c - 0.30) / 0.30);
        // `most` is the boost and the blob less the level: the boost shrinks.
        most - (1.0 - near * far) * GROUP_LEVEL * 0.5
    }

    /// Whether an island of a group is at least [`GROUP_WIDE`] across in both
    /// directions at `(x, z)`: its least size. A sliver the field lets over
    /// the water's edge for a few blocks is a shoal; where it is, the field
    /// there is a few thousandths over zero, so nothing jumps.
    fn stands_wide(&self, x: f64, z: f64) -> bool {
        [
            (GROUP_WIDE, 0.0),
            (-GROUP_WIDE, 0.0),
            (0.0, GROUP_WIDE),
            (0.0, -GROUP_WIDE),
        ]
        .iter()
        .all(|&(a, b)| {
            let c = self.seas(x + a, z + b).0;
            c < 0.0 && self.group(x + a, z + b, c) > GROUP_LEAST
        })
    }

    /// Whether no land but islands lies within [`ISLAND_CLEAR`] of a place:
    /// sixteen directions at eight distances, a
    /// quarter further out than a lone island asks.
    fn clear_of_land(&self, x: f64, z: f64) -> bool {
        let cell = (
            (x / CLEAR_CELL).floor() as i64,
            (z / CLEAR_CELL).floor() as i64,
        );
        if let Some(&known) = self.clears.lock().unwrap().get(&cell) {
            return known;
        }
        // Decided at the middle of the cell, once: 128 reads of the field for
        // every place of an island's beach were 0.6 ms for a chunk column.
        let clear = self.clear_round(
            (cell.0 as f64 + 0.5) * CLEAR_CELL,
            (cell.1 as f64 + 0.5) * CLEAR_CELL,
        );
        self.clears.lock().unwrap().insert(cell, clear);
        clear
    }

    /// The number of cells [`clear_of_land`](Self::clear_of_land) has decided.
    #[cfg(test)]
    pub(super) fn cells_decided(&self) -> usize {
        self.clears.lock().unwrap().len()
    }

    fn clear_round(&self, x: f64, z: f64) -> bool {
        const QUARTER: [(f64, f64); 4] = [(1.0, 0.0), (0.92, 0.38), (0.71, 0.71), (0.38, 0.92)];
        (1..=8).all(|k| {
            let d = 0.15625 * f64::from(k) * ISLAND_CLEAR;
            QUARTER.iter().all(|&(a, b)| {
                // The direction and its three quarter turns.
                [(a, b), (-b, a), (-a, -b), (b, -a)]
                    .iter()
                    .all(|&(u, v)| self.seas(x + u * d, z + v * d).0 < 0.0)
            })
        })
    }

    /// What kind of island `(x, z)` stands on, if any, as map level `level`
    /// sees it: what the steepness asks, to keep an island high enough to show.
    pub fn on_island(&self, level: usize, x: f64, z: f64) -> Option<IslandKind> {
        if !self.rules.islands || level < GROUP_LEVEL_SEEN {
            return None;
        }
        if level >= ISLAND_LEVEL && self.island_near(x, z).is_some_and(|t| t < 1.0) {
            return Some(IslandKind::Lone);
        }
        if self.group_most(x, z) > 0.0 {
            let c = self.seas(x, z).0;
            if c < 0.0
                && self.group(x, z, c) > GROUP_LEAST
                && self.stands_wide(x, z)
                && self.clear_of_land(x, z)
            {
                return Some(IslandKind::Group);
            }
        }
        None
    }

    /// The field at a place as map level `level` sees it: the groups of
    /// islands from map level 2 on, the lone ones on map level 3.
    pub fn sample_level(
        &self,
        near: Option<&NearSeas>,
        level: usize,
        x: f64,
        z: f64,
    ) -> (f64, bool) {
        let (mut c, inland) = match near {
            Some(near) => self.seas_near(near, x, z),
            None => self.seas(x, z),
        };
        if !self.rules.islands || level < GROUP_LEVEL_SEEN || c >= 0.0 {
            return (c, inland);
        }
        let v = self.group(x, z, c);
        if v > GROUP_LEAST && self.stands_wide(x, z) && self.clear_of_land(x, z) {
            return (GROUP_PEAK * (v - GROUP_LEAST), false);
        }
        if v > -0.1 {
            // A shelf: the sea floor comes up towards the island. Where the
            // island itself may not stand, too near the land, a shoal is left.
            c *= (-v / 0.1).clamp(0.01, 1.0);
        }
        if level >= ISLAND_LEVEL {
            return self.islands_in(x, z, (c, inland));
        }
        (c, inland)
    }

    /// The field with the islands in, from the field of the seas there.
    fn islands_in(&self, x: f64, z: f64, (c, inland): (f64, bool)) -> (f64, bool) {
        let Some(t) = self.island_near(x, z) else {
            return (c, inland);
        };
        if t < 1.0 {
            // The island: `ISLAND_PEAK` in its middle, 0 at its edge.
            let k = ISLAND_PEAK * (1.0 - t);
            if k > c {
                return (k, false);
            }
            (c, inland)
        } else if c < 0.0 {
            // Its shelf: the sea floor comes up to the shore.
            (c * (t - 1.0), inland)
        } else {
            (c, inland)
        }
    }

    /// [`sample`](Self::sample) with the inland seas round the place taken from
    /// `near` when the place lies in the area it was made for: the same answer bit
    /// for bit, without the field's lock. A place outside the area takes the
    /// shared path, so the area is a speed and never a result.
    pub fn sample_near(&self, near: &NearSeas, x: f64, z: f64) -> (f64, bool) {
        self.sample_level(Some(near), ISLAND_LEVEL, x, z)
    }

    /// [`seas`](Self::seas) with the inland seas taken from `near`.
    pub fn seas_near(&self, near: &NearSeas, x: f64, z: f64) -> (f64, bool) {
        self.sample_with(x, z, |i, j| match near.get(self, i, j) {
            Some(list) => NearList::Kept(list),
            None => NearList::Nine(self.nine(i, j)),
        })
    }

    /// The inland seas of the nine cells round `(i, j)`, in the order the field
    /// looks at them: rows outer, columns inner.
    fn nine(&self, i: i64, j: i64) -> Vec<InlandSea> {
        let mut out = Vec::new();
        for b in j - 1..=j + 1 {
            for a in i - 1..=i + 1 {
                if let Some(sea) = self.inland_sea(a, b) {
                    out.push(sea);
                }
            }
        }
        out
    }

    fn sample_with<'s>(
        &'s self,
        x: f64,
        z: f64,
        near: impl FnOnce(i64, i64) -> NearList<'s>,
    ) -> (f64, bool) {
        let (qx, qz) = (x / KM, z / KM);
        let c = match self.rules.field {
            Field::AsBuilt => self.base(qx, qz, 11, true),
            Field::Arms => self.with_arms(qx, qz),
        };
        // Far enough inland that no inland sea can reach: skip the cells.
        if c < 0.12 {
            return (c, false);
        }
        let (i, j) = ((qx / CELL_KM).floor() as i64, (qz / CELL_KM).floor() as i64);
        for sea in near(i, j).as_slice() {
            let d = sea.distance(qx, qz);
            if d < 3.0 * sea.radius {
                let mut f = 0.0;
                // On the decided land its edge is pulled at half as hard again,
                // at half the wavelength: no sea drawn with a compass.
                let (first, km) = match self.rules.field {
                    Field::AsBuilt => (0.30, 44.0),
                    Field::Arms => (0.45, 22.0),
                };
                let (mut g, mut u, mut v) = (first, qx / km, qz / km);
                for o in 0..8 {
                    f += g * gradient_noise(self.seed + 60 + o, u, v);
                    g *= 0.5;
                    let t = (0.8 * u - 0.6 * v) * 2.0;
                    v = (0.6 * u + 0.8 * v) * 2.0;
                    u = t;
                }
                let k = (d / sea.radius - 1.0 + f) * 0.25;
                if k < c {
                    return (k, true);
                }
            }
        }
        (c, false)
    }
}

/// The seas a sample reads: kept in a [`NearSeas`], or looked up for this one.
enum NearList<'a> {
    Kept(&'a [InlandSea]),
    Nine(Vec<InlandSea>),
}

impl NearList<'_> {
    fn as_slice(&self) -> &[InlandSea] {
        match self {
            NearList::Kept(s) => s,
            NearList::Nine(v) => v,
        }
    }
}

/// What a computation remembers of the land field's inland seas, without a
/// reference to the field: for every 196 km cell an area touches, the seas of the
/// nine cells round it, filled when first asked. `Send + Sync`, so a view that
/// owns one can be kept and sent to workers; any number of threads may ask.
#[derive(Debug)]
pub struct NearSeas {
    i0: i64,
    j0: i64,
    nx: i64,
    nz: i64,
    cells: Vec<OnceLock<Vec<InlandSea>>>,
}

impl NearSeas {
    /// For the cells that the rectangle `[min, max]` (blocks) touches.
    pub fn over(min: [i32; 2], max: [i32; 2]) -> Self {
        let cell = |v: i32| (v as f64 / KM / CELL_KM).floor() as i64;
        let (i0, j0) = (cell(min[0]), cell(min[1]));
        let (nx, nz) = (cell(max[0]) - i0 + 1, cell(max[1]) - j0 + 1);
        Self {
            i0,
            j0,
            nx,
            nz,
            cells: (0..nx * nz).map(|_| OnceLock::new()).collect(),
        }
    }

    fn get(&self, field: &LandField, i: i64, j: i64) -> Option<&[InlandSea]> {
        let (di, dj) = (i - self.i0, j - self.j0);
        if di < 0 || dj < 0 || di >= self.nx || dj >= self.nz {
            return None;
        }
        Some(self.cells[(dj * self.nx + di) as usize].get_or_init(|| field.nine(i, j)))
    }
}

/// A field and the seas kept for one computation: what the river lines ask the
/// land of.
pub struct LandSampler<'a> {
    field: &'a LandField,
    near: &'a NearSeas,
    /// The map level it samples for: the islands a level sees differ.
    level: usize,
}

impl<'a> LandSampler<'a> {
    pub fn new(field: &'a LandField, near: &'a NearSeas) -> Self {
        Self {
            field,
            near,
            level: ISLAND_LEVEL,
        }
    }

    /// The sampler of a window of map level `level`: levels 0 to 2 do not see
    /// the islands, which have no river of theirs and stand between their nodes
    /// (`docs/LAND.md` §4.2).
    pub fn for_level(mut self, level: usize) -> Self {
        self.level = level;
        self
    }

    /// The rules of the field.
    pub fn rules(&self) -> LandRules {
        self.field.rules()
    }

    /// As [`LandField::sample`], bit for bit.
    pub fn sample(&self, x: f64, z: f64) -> (f64, bool) {
        self.field.sample_level(Some(self.near), self.level, x, z)
    }

    /// How far along the edge from the land node `l` (field `cl`) to the sea
    /// node `w` (field `cw`) the shore lies, as a share of the edge. On land
    /// the field is smooth and its zero is found on the straight line between
    /// the two values; on an island the field is not (a group's island is a
    /// blob over a sea), so the edge is halved on the field itself.
    pub fn shore_along(&self, l: (f64, f64), w: (f64, f64), cl: f64, cw: f64) -> f64 {
        let straight = cl / (cl - cw);
        if self.field.seas_near(self.near, l.0, l.1).0 >= 0.0 {
            return straight;
        }
        let (mut dry, mut wet) = (0.0, 1.0);
        for _ in 0..12 {
            let mid = 0.5 * (dry + wet);
            let (x, z) = (l.0 + mid * (w.0 - l.0), l.1 + mid * (w.1 - l.1));
            if self.sample(x, z).0 >= 0.0 {
                dry = mid;
            } else {
                wet = mid;
            }
        }
        0.5 * (dry + wet)
    }
}
