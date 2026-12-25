//! The climate as data: temperature and humidity at every column, as integers
//! (`docs/PHASE3_ARCHITECTURE.md` §12.16, issue #361).
//!
//! > Humidity, temperature and height together decide what grows and how it
//! > looks. Less rain means smaller rivers and lower lakes.
//!
//! A [`Climate`] is four integers: the annual mean temperature at sea level, its
//! seasonal half-swing, the humidity and its seasonal half-swing. It is made at
//! the points of a **lattice every 256 blocks** and interpolated bilinearly in
//! integers, so any column has it from four reads, exactly the same on every
//! machine and continuous by construction.
//!
//! **What it reads, and what reads it.** The land field ([`LandField`]: land or
//! sea, how far from a coast) and the heights of **map level 0 only**: the ground
//! of its nodes, as the plane the view fits between them (§12.4: the height never
//! reads the climate, so the climate may read the height; reading level 0 alone
//! means the water of every map level can be made from this one climate with no
//! loop between levels). It reads no river, lake or network, and a check in
//! `scripts/check-architecture.sh` fails if this file starts to. Read by the
//! water of the maps (#353) and by the search for where a world starts
//! (`Server::world_spawn`: [`Climate::is_temperate`], decision 5); nothing a
//! frame draws reads it yet.
//!
//! A [`ClimateView`] makes the lattice points of an area once; a chunk needs four
//! points, a map region of 16 km 65 x 65. Whoever asks one column at a time goes
//! through [`KeptClimate`], which keeps the views of the last squares. What a
//! point costs is measured by `examples/climate_map.rs -- time`.
//!
//! **Floats.** The noise is the maps' own [`gradient_noise`] (Rule 5: one
//! noise), in `f64`, with only `+ - * /`, `floor` and exact min and max. A field
//! is quantised to an integer once, at the lattice point; from there on it is
//! integers. Nothing here depends on `x` or `z` except through noise: there are
//! no hemispheres and no latitude.

use super::map::gradient::gradient_noise;
use super::map::land::{LandSampler, NearSeas};
use super::map::maps::Maps;
use super::SEA_LEVEL;
use std::sync::{Arc, Mutex};

/// Centi-degrees colder for every 100 blocks above the sea, in a world with
/// biomes (`docs/BIOMES.md` §4.2). PROVISIONAL.
pub const LAPSE: i32 = 150;
/// The same in the world the game has, until the biomes go on (BIOMES.md §15,
/// step 8): the real world's 0.65 °C.
pub const LAPSE_AS_BUILT: i32 = 65;

/// The numbers of the climate that differ between the world the game has
/// ([`AS_BUILT`](Self::AS_BUILT)) and a world with biomes
/// ([`BIOMES`](Self::BIOMES)). Which of the two a world has is the maps' to say
/// ([`Maps::climate_rules`]); a tool that draws the question for the owner makes
/// others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClimateRules {
    /// How many times smaller the two maps are than as built.
    pub shrink: f64,
    /// Centi-degrees colder for every 100 blocks up.
    pub lapse: i32,
    /// What a block of ground adds to the seasons' half-swing, centi-°C.
    pub swing_per_block: f64,
}

impl ClimateRules {
    pub const AS_BUILT: Self = Self {
        shrink: 1.0,
        lapse: LAPSE_AS_BUILT,
        swing_per_block: 0.15,
    };
    /// Half the scale, the steeper fall, one swing at every height (BIOMES.md
    /// §4.1, §4.2). PROVISIONAL.
    pub const BIOMES: Self = Self {
        shrink: 2.0,
        lapse: LAPSE,
        swing_per_block: 0.0,
    };

    pub fn of(biomes: bool) -> Self {
        if biomes {
            Self::BIOMES
        } else {
            Self::AS_BUILT
        }
    }

    /// The annual mean temperature at sea level at a place (centi-°C): the noise
    /// part of the climate and nothing else, so it needs no heights and no land
    /// field. What a lattice point stores in `t_sl`.
    pub fn t_sl(&self, seed: u64, x: f64, z: f64) -> i32 {
        round(table(&T_TABLE, t_field(seed, x, z, self.shrink)))
    }
}

/// How far inland a climate still counts, in blocks.
const INLAND_MOST: i32 = 30_000;
/// Blocks of distance from the coast for one of the land field.
const INLAND_PER_FIELD: f64 = 130_000.0;

/// Blocks between two points of the lattice.
pub const LATTICE: i32 = 256;
/// How far upwind the rain shadow looks, in blocks, and how far apart its eight
/// samples are: a multiple of [`LATTICE`], so the samples of one lattice point
/// are lattice points themselves and every height is read once.
pub(crate) const SHADOW_STEP: i32 = 4096;
pub(crate) const SHADOW_STEPS: i32 = 8;
/// How many quarters of a per-mille one block of shadow takes (3: three per-mille
/// for every four blocks). Measured on real ranges (602 crests along +x, 8 seeds;
/// a crest counts as drier behind when the humidity 20 km behind is 150 under the
/// one 20 km in front): 26% with no shadow at all, 43% at 1 quarter, 67% at 3.
/// The issue asked for 80%: not met (section 12.16). Chosen, not derived;
/// PROVISIONAL: how strong the rain shadow is, the owner's.
const SHADOW_QUARTERS: i32 = 3;

/// The wavelength of the temperature field, in blocks (chosen, not derived: the
/// issue's; `examples/climate_map.rs -- compare` sets it beside the prototype's).
const T_WAVELENGTH: f64 = 196_608.0;
/// The domain warp of the temperature field: its wavelength and amplitude.
const T_WARP_WAVELENGTH: f64 = 98_304.0;
const T_WARP_AMPLITUDE: f64 = 40_000.0;
/// The wavelength of the humidity field, in blocks.
const W_WAVELENGTH: f64 = 163_840.0;

// Salts of the noise, far from the maps' (their salts stay under 1,000).
const SALT_T_WARP: u64 = 1101;
const SALT_T: u64 = 1110;
const SALT_W_WARP: u64 = 1121;
const SALT_W: u64 = 1130;

/// Temperature at sea level, centi-°C, as a function of the temperature field
/// `v` (about -1 to 1): piecewise linear through the quantiles of the field, so
/// the shares do not depend on how the octaves add up.
///
/// PROVISIONAL: owner question in #361 (how much of the world is cold or hot):
/// option (a), about 15% polar (`t_sl < 0`) and 20% tropical (`t_sl > 2,200`).
/// The knots are chosen, not derived: the quantiles `climate_map -- quantiles`
/// prints, for the shares of option (a).
const T_TABLE: [(f64, f64); 8] = [
    (-0.75, -2500.0),
    (-0.45, -1700.0),
    (-0.33, -900.0),
    (-0.21, 0.0),
    (0.00, 1450.0),
    (0.174, 2200.0),
    (0.33, 2700.0),
    (0.80, 3000.0),
];
/// Humidity, per-mille, as a function of the humidity field: through the
/// quantiles, with the dry knot (250) at the 19th, which gives about 15% of the
/// land dry (`wet < 250`) once the coasts are wetter, before the rain shadow;
/// with the ranges and their shadow it is 21%. Chosen, not derived.
const W_TABLE: [(f64, f64); 7] = [
    (-0.70, 0.0),
    (-0.327, 110.0),
    (-0.178, 250.0),
    (0.00, 520.0),
    (0.209, 800.0),
    (0.328, 920.0),
    (0.80, 1000.0),
];

/// The climate of a column. Integers throughout, so every machine agrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Climate {
    /// Annual mean temperature at sea level, centi-°C.
    pub t_sl: i32,
    /// Seasonal half-swing of the temperature, centi-°C.
    pub amp: i32,
    /// Humidity, per-mille (0..=1000).
    pub wet: i32,
    /// Seasonal half-swing of the humidity, per-mille (the tropics' wet and dry
    /// seasons).
    pub wet_amp: i32,
    /// How far inland, in blocks: 0 at sea and on the coast, at most 30,000.
    pub inland: i32,
    /// Centi-degrees colder for every 100 blocks up, by the rules the climate
    /// was made with.
    pub lapse: i32,
}

/// The annual mean a world may start in, at the ground it stands on, centi-°C
/// (#361 decision 5: 8 to 20 °C). Chosen, not derived: the issue's numbers.
pub const TEMPERATE_T: std::ops::RangeInclusive<i32> = 800..=2000;
/// The least humidity a world may start in, per-mille (#361 decision 5).
/// Chosen, not derived: the issue's number.
pub const TEMPERATE_WET: i32 = 350;

impl Climate {
    /// **The real temperature**: the annual mean at height `y`, centi-°C,
    /// `lapse` colder per 100 blocks above sea level (and warmer below). The
    /// only place the fall with height is worked out.
    pub fn t_at(&self, y: i32) -> i32 {
        self.t_sl - (self.lapse * (y - SEA_LEVEL)).div_euclid(100)
    }

    /// Whether a world may start here, standing at height `y` (#361 decision 5;
    /// #356 adds "near water"): not cold, not hot, not dry ([`TEMPERATE_T`],
    /// [`TEMPERATE_WET`]).
    pub fn is_temperate(&self, y: i32) -> bool {
        self.is_temperate_between(y, y)
    }

    /// Whether [`is_temperate`](Self::is_temperate) holds at some height in
    /// `lo..=hi`: what a search that knows the ground only to within a margin
    /// can ask before it asks the ground itself, and be told no only where no
    /// height in the margin would do.
    ///
    /// Exact, not an estimate: `t_at` falls by at most 2 centi-degrees a block,
    /// far less than the band is wide, so between `hi` and `lo` it steps over no
    /// part of the band, and one of its values is in the band exactly when the
    /// band reaches both ends.
    pub fn is_temperate_between(&self, lo: i32, hi: i32) -> bool {
        debug_assert!(lo <= hi, "an empty range of heights: {lo} > {hi}");
        self.wet >= TEMPERATE_WET
            && self.t_at(lo) >= *TEMPERATE_T.start()
            && self.t_at(hi) <= *TEMPERATE_T.end()
    }
}

fn smoothstep(lo: f64, hi: f64, x: f64) -> f64 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `v` through the piecewise-linear table, held at the first and last value
/// outside it.
fn table(knots: &[(f64, f64)], v: f64) -> f64 {
    if v <= knots[0].0 {
        return knots[0].1;
    }
    for w in knots.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if v <= x1 {
            return y0 + (y1 - y0) * ((v - x0) / (x1 - x0));
        }
    }
    knots[knots.len() - 1].1
}

/// Three octaves of gradient noise, each the last one turned and doubled, at
/// half the weight; about -1 to 1. `u`, `v` are in units of the wavelength.
fn fbm3(salt: u64, mut u: f64, mut v: f64) -> f64 {
    let (mut sum, mut a) = (0.0, 1.0);
    for o in 0..3 {
        sum += a * gradient_noise(salt + o, u, v);
        a *= 0.5;
        let t = (0.8 * u - 0.6 * v) * 2.0 + 7.7;
        v = (0.6 * u + 0.8 * v) * 2.0 - 3.1;
        u = t;
    }
    sum / 1.75
}

/// The temperature field at a place, before the table: domain-warped fbm, about
/// -1 to 1. Everything that makes `t_sl` is this and [`T_TABLE`]; the lattice
/// point and a test of the zones' size read it through [`t_sl_at`].
fn t_field(seed: u64, x: f64, z: f64, shrink: f64) -> f64 {
    let s = seed;
    let (warp, amp) = (T_WARP_WAVELENGTH / shrink, T_WARP_AMPLITUDE / shrink);
    let wave = T_WAVELENGTH / shrink;
    let wx = x + amp * gradient_noise(s + SALT_T_WARP, x / warp, z / warp);
    let wz = z + amp * gradient_noise(s + SALT_T_WARP + 1, x / warp, z / warp);
    fbm3(s + SALT_T, wx / wave, wz / wave)
}

/// The humidity field at a place, before the table: warped by a field of its own.
fn w_field(seed: u64, x: f64, z: f64, shrink: f64) -> f64 {
    let s = seed;
    let (warp, amp) = (T_WARP_WAVELENGTH / shrink, T_WARP_AMPLITUDE / shrink);
    let wave = W_WAVELENGTH / shrink;
    let wx = x + amp * gradient_noise(s + SALT_W_WARP, x / warp, z / warp);
    let wz = z + amp * gradient_noise(s + SALT_W_WARP + 1, x / warp, z / warp);
    fbm3(s + SALT_W, wx / wave, wz / wave)
}

/// The two raw fields at a place, for the tool that finds the table's knots.
pub fn raw_fields(seed: u64, x: f64, z: f64) -> (f64, f64) {
    (t_field(seed, x, z, 1.0), w_field(seed, x, z, 1.0))
}

fn round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

/// The most the coasts add to the humidity, per-mille: all of it over the sea and
/// on the coast, nothing from a land field of 0.2 inland.
const COAST_WET: f64 = 200.0;

/// The humidity of a place from its noise alone, per-mille: before the coasts add
/// to it and the rain shadow takes from it.
fn wet_of_noise(seed: u64, x: f64, z: f64, shrink: f64) -> i32 {
    round(table(&W_TABLE, w_field(seed, x, z, shrink)))
}

/// [`ClimateRules::t_sl`] in the world the game has.
pub fn t_sl_at(seed: u64, x: f64, z: f64) -> i32 {
    ClimateRules::AS_BUILT.t_sl(seed, x, z)
}

/// Whether the lattice point at `(x, z)` blocks may be temperate
/// ([`Climate::is_temperate`]) at some height at or above sea level, from its
/// noise alone: no land field, no height, no region of the maps.
///
/// Exact as a no, never as a yes: at or above sea level the annual mean is at
/// most `t_sl` (it only cools going up), and the humidity at most its noise's
/// plus the most the coasts add (the rain shadow only takes away). What the
/// spawn search asks first, so a walk across a desert or an ice field to the
/// nearest temperate land costs a few noise samples a point.
pub fn may_be_temperate_above_sea(rules: ClimateRules, seed: u64, x: i32, z: i32) -> bool {
    debug_assert!(
        x.rem_euclid(LATTICE) == 0 && z.rem_euclid(LATTICE) == 0,
        "({x}, {z}) is not a lattice point: its climate is mixed from four"
    );
    let (fx, fz) = (x as f64, z as f64);
    rules.t_sl(seed, fx, fz) >= *TEMPERATE_T.start()
        && wet_of_noise(seed, fx, fz, rules.shrink) + round(COAST_WET) >= TEMPERATE_WET
}

/// The climate at the lattice point at `(x, z)` blocks.
///
/// `c` is the land field there (positive land, negative sea), `ground` the
/// ground of map level 0 in 1/256 block above sea level, `shadow` how much
/// higher the highest ground within 32 km upwind is, in the same unit (never
/// negative). Pure: the same arguments give the same integers.
pub fn at_point(
    rules: ClimateRules,
    seed: u64,
    x: i32,
    z: i32,
    c: f64,
    ground: i32,
    shadow: i32,
) -> Climate {
    let (fx, fz) = (x as f64, z as f64);
    let t_sl = rules.t_sl(seed, fx, fz);

    let mut wet = wet_of_noise(seed, fx, fz, rules.shrink);
    // Near coasts, and over the sea, it is wetter.
    wet += round(COAST_WET * (1.0 - smoothstep(0.0, 0.2, c)));
    // The rain shadow: wind from -x, so a range dries the land behind it. Three
    // per-mille for every four blocks the range is higher, at most 600.
    wet -= (shadow * SHADOW_QUARTERS / (4 * 256)).min(600);
    let wet = wet.clamp(0, 1000);

    let above = ground.max(0) as f64 / 256.0;
    let tropic = smoothstep(1800.0, 2500.0, t_sl as f64);
    // Inland swings more, dry places swing more, the tropics swing little, and
    // as built high ground swings more. (Chosen, not derived: the issue's
    // numbers.)
    let amp = (400.0
        + 1200.0 * smoothstep(0.0, 0.4, c)
        + (1000 - wet) as f64 * 0.6
        + rules.swing_per_block * above)
        * (1.0 - 0.6 * tropic);
    Climate {
        t_sl,
        amp: round(amp),
        wet,
        wet_amp: round(300.0 * tropic),
        inland: round(c * INLAND_PER_FIELD).clamp(0, INLAND_MOST),
        lapse: rules.lapse,
    }
}

/// The climate along one row of columns of a lattice cell
/// ([`ClimateView::row`]): **bilinear in integers**, weights from a column's place in
/// its cell out of the cell's columns, rounded half up. Exact where the four points
/// round it agree. Along a row that is a line, so a column costs an addition and a
/// shift a field.
#[derive(Clone, Copy, Debug)]
pub struct ClimateRow {
    /// The first column of the cell.
    x0: i32,
    /// Of each field, in the order of [`ClimateRow::at`], what it is at `x0` and what
    /// it changes by with every column, times the columns of a cell.
    from: [i64; 5],
    by: [i64; 5],
    /// The columns of a cell, as a power of two.
    shift: u32,
    lapse: i32,
}

impl ClimateRow {
    /// The climate at column `x`, one of the cell's.
    #[inline]
    pub fn at(&self, x: i32) -> Climate {
        let dx = i64::from(x - self.x0);
        debug_assert!((0..1 << (self.shift / 2)).contains(&dx), "{x} in this row");
        let f = |k: usize| ((self.from[k] + dx * self.by[k]) >> self.shift) as i32;
        Climate {
            t_sl: f(0),
            amp: f(1),
            wet: f(2),
            wet_amp: f(3),
            inland: f(4),
            lapse: self.lapse,
        }
    }
}

/// The climate of an area, made once: the lattice points of the area's cells.
/// `at(x, z)` is four reads and a few integer operations.
pub struct ClimateView {
    /// Lattice index of the first column and row of points.
    i0: i64,
    j0: i64,
    /// Points per row, and rows.
    n: usize,
    m: usize,
    points: Vec<Climate>,
    lapse: i32,
    /// Blocks between two points: [`LATTICE`], doubled some times.
    step: i64,
}

impl ClimateView {
    /// The climate of every column in `[min, max]` (blocks, inclusive) of the
    /// maps' seed: the land field from `maps`, the heights from map level 0.
    ///
    /// Cost: one land field sample and one level-0 height per lattice point (the
    /// shadow's eight upwind heights are the heights of lattice points 16, 32,
    /// ... columns west, taken once), plus the noise. A chunk is 2 x 2 points, a
    /// map region of map level 2 (16 km) 65 x 65.
    pub fn over(maps: &Maps, min: [i32; 2], max: [i32; 2]) -> Self {
        Self::stepped(maps, min, max, LATTICE)
    }

    /// [`over`](Self::over) with its points `apart` blocks apart, rounded down
    /// to a doubling of [`LATTICE`] and never under it: what a far patch of
    /// wide quads takes (`docs/BIOMES.md` §10). At [`LATTICE`] it is `over`.
    pub fn stepped(maps: &Maps, min: [i32; 2], max: [i32; 2], apart: i32) -> Self {
        let step = LATTICE << (apart / LATTICE).max(1).ilog2();
        let reach = SHADOW_STEP * SHADOW_STEPS + step;
        let heights = maps.view(
            0,
            [min[0] - reach, min[1] - step],
            [max[0] + step, max[1] + step],
        );
        let near = NearSeas::over(min, [max[0] + step, max[1] + step]);
        let sampler = LandSampler::new(maps.land(), &near);
        Self::made(
            step,
            maps.climate_rules(),
            maps.seed(),
            &|x, z| sampler.sample(x, z).0,
            &|x, z| heights.ground_lod(x, z),
            min,
            max,
        )
    }

    /// As [`over`](Self::over) with the land field and the ground given: the one
    /// implementation, which a test drives with a height function of its own (a
    /// ridge) and which `over` drives with the maps'. `ground` is in 1/256 block
    /// above sea level, as [`Maps::ground`]; the sea floor (below zero) counts as
    /// zero for the shadow, so a coast is not a cliff.
    pub fn over_with(
        rules: ClimateRules,
        seed: u64,
        land: &dyn Fn(f64, f64) -> f64,
        ground: &dyn Fn(i32, i32) -> i32,
        min: [i32; 2],
        max: [i32; 2],
    ) -> Self {
        Self::made(LATTICE, rules, seed, land, ground, min, max)
    }

    fn made(
        step: i32,
        rules: ClimateRules,
        seed: u64,
        land: &dyn Fn(f64, f64) -> f64,
        ground: &dyn Fn(i32, i32) -> i32,
        min: [i32; 2],
        max: [i32; 2],
    ) -> Self {
        let l = step as i64;
        let (i0, j0) = ((min[0] as i64).div_euclid(l), (min[1] as i64).div_euclid(l));
        let (i1, j1) = (
            (max[0] as i64).div_euclid(l) + 1,
            (max[1] as i64).div_euclid(l) + 1,
        );
        let (n, m) = ((i1 - i0 + 1) as usize, (j1 - j0 + 1) as usize);
        // Where the upwind steps fall on points of the view, each height of a
        // row is read once; wider apart than that they fall between them.
        let stride = if SHADOW_STEP as i64 % l == 0 {
            SHADOW_STEP as i64 / l
        } else {
            0
        };
        let reach = stride * SHADOW_STEPS as i64;
        let mut points = Vec::with_capacity(n * m);
        for j in j0..=j1 {
            // The ground of this row's points, from `reach` columns west of the
            // first: each is read once, and only if a point needs it.
            let mut row: Vec<Option<i32>> = vec![None; n + reach as usize];
            let read = |x: i64| ground(x as i32, (j * l) as i32).max(0);
            for i in i0..=i1 {
                let mut height = |i: i64| -> i32 {
                    let slot = &mut row[(i - (i0 - reach)) as usize];
                    *slot.get_or_insert_with(|| read(i * l))
                };
                let here = height(i);
                let mut shadow = 0;
                for k in 1..=SHADOW_STEPS as i64 {
                    let upwind = if stride > 0 {
                        height(i - stride * k)
                    } else {
                        read(i * l - SHADOW_STEP as i64 * k)
                    };
                    shadow = shadow.max(upwind - here);
                }
                let (x, z) = ((i * l) as i32, (j * l) as i32);
                let c = land(x as f64, z as f64);
                points.push(at_point(rules, seed, x, z, c, here, shadow));
            }
        }
        Self {
            i0,
            j0,
            n,
            m,
            points,
            lapse: rules.lapse,
            step: l,
        }
    }

    /// How many lattice points the view made.
    pub fn point_count(&self) -> usize {
        self.points.len()
    }

    /// Whether a column lies among the view's points.
    pub fn covers(&self, x: i32, z: i32) -> bool {
        let (a, b) = (
            (x as i64).div_euclid(self.step) - self.i0,
            (z as i64).div_euclid(self.step) - self.j0,
        );
        (0..self.n as i64 - 1).contains(&a) && (0..self.m as i64 - 1).contains(&b)
    }

    /// The view's point `(i, j)` (at `(256 i, 256 j)` blocks where its points
    /// lie a lattice cell apart).
    pub fn point(&self, i: i64, j: i64) -> Climate {
        let (a, b) = (i - self.i0, j - self.j0);
        assert!(
            (0..self.n as i64).contains(&a) && (0..self.m as i64).contains(&b),
            "a lattice point outside the area the view was taken for"
        );
        self.points[b as usize * self.n + a as usize]
    }

    /// The climate at a column: the four lattice points round it, bilinear in
    /// integers. For many columns of a row take the [`row`](Self::row) once.
    pub fn at(&self, x: i32, z: i32) -> Climate {
        self.row(x, z).at(x)
    }

    /// The row `z` of the lattice cell that holds column `(x, z)`: good for the columns
    /// of that cell and no others.
    pub fn row(&self, x: i32, z: i32) -> ClimateRow {
        let l = self.step;
        let (i, j) = ((x as i64).div_euclid(l), (z as i64).div_euclid(l));
        let w = z as i64 - j * l;
        let [a, b, c, d] = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(u, v)| {
            let p = self.point(i + u, j + v);
            [p.t_sl, p.amp, p.wet, p.wet_amp, p.inland].map(i64::from)
        });
        let first = |k: usize| (l - w) * a[k] + w * c[k];
        let last = |k: usize| (l - w) * b[k] + w * d[k];
        ClimateRow {
            x0: (i * l) as i32,
            from: std::array::from_fn(|k| l * first(k) + l * l / 2),
            by: std::array::from_fn(|k| last(k) - first(k)),
            shift: 2 * l.ilog2(),
            lapse: self.lapse,
        }
    }
}

/// The climate at one column. For many columns take a [`ClimateView`] once.
pub fn climate(maps: &Maps, x: i32, z: i32) -> Climate {
    ClimateView::over(maps, [x, z], [x, z]).at(x, z)
}

/// The side of a square whose climate is kept, in blocks.
pub const KEPT_SIDE: i32 = 4096;
/// How many squares are kept (17 x 17 points each).
const KEPT: usize = 64;

/// The views of the squares a column was last asked in, the newest last: what
/// makes a walk column by column cost a few integer operations a column. An
/// accelerator, never a source: a square that was thrown away comes back the
/// same, and the maps of a world own theirs.
#[derive(Default)]
pub struct KeptClimate {
    squares: Mutex<KeptSquares>,
}

type KeptSquares = Vec<([i32; 2], Arc<ClimateView>)>;

impl KeptClimate {
    /// The climate at a column of the maps' world.
    pub fn at(&self, maps: &Maps, x: i32, z: i32) -> Climate {
        self.square(maps, x, z).at(x, z)
    }

    /// The kept view of the square column `(x, z)` lies in: what a job holds
    /// for its columns.
    pub fn square(&self, maps: &Maps, x: i32, z: i32) -> Arc<ClimateView> {
        let key = [x.div_euclid(KEPT_SIDE), z.div_euclid(KEPT_SIDE)];
        let kept = {
            let mut squares = self.squares.lock().unwrap_or_else(|e| e.into_inner());
            squares.iter().position(|(k, _)| *k == key).map(|i| {
                let found = squares.remove(i);
                let view = Arc::clone(&found.1);
                squares.push(found);
                view
            })
        };
        let view = kept.unwrap_or_else(|| {
            // Made outside the lock: two threads may both make it, and both
            // make the same.
            let min = [key[0] * KEPT_SIDE, key[1] * KEPT_SIDE];
            let view = Arc::new(ClimateView::over(
                maps,
                min,
                [min[0] + KEPT_SIDE - 1, min[1] + KEPT_SIDE - 1],
            ));
            let mut squares = self.squares.lock().unwrap_or_else(|e| e.into_inner());
            if squares.len() >= KEPT {
                squares.remove(0);
            }
            squares.push((key, Arc::clone(&view)));
            view
        });
        view
    }
}
