//! From climate to biome (`docs/BIOMES.md` §6): the nearest point of the table,
//! two rules where trees end, and a border bent by a slow noise.
//!
//! **One answer for everything that asks.** A column's biome is a function of
//! its [`Climate`], its height and the bend at its place, and of nothing else:
//! the same from a chunk, from one column and from a far quad that stands at the
//! same height.
//!
//! Integers in every decision. The bend's noise is made in `f64` at the points
//! of a lattice of [`BEND_NODE`] blocks, rounded once to sixteenths, and mixed
//! in integers, as the climate is.

use cubara_voxel::biome::{BiomePoint, BiomeRegistry};

use super::climate::Climate;
use super::map::gradient::gradient_noise;
use super::salts::{BEND_T_SALT, BEND_WET_SALT};
use super::SEA_LEVEL;

/// The most the bend moves the temperature, centi-°C. PROVISIONAL.
pub const BEND_T: i32 = 40;
/// The most the bend moves the wetness, per-mille. PROVISIONAL.
pub const BEND_WET: i32 = 10;
/// Blocks between two points the bend is made at.
pub const BEND_NODE: i32 = 8;
/// Trees need this in the warmest time of the year, centi-°C.
pub const TREES_NEED: i32 = 1_000;
/// How much one per-mille of wetness counts against one centi-degree, squared:
/// one degree weighs as much as 25 per-mille.
const WET_WEIGHT: i64 = 16;
/// The bend's octaves: wavelength in blocks and weight. Each is a quarter as
/// strong as the one before, so all are equally steep.
const OCTAVES: [(i32, i32); 3] = [(1024, 16), (256, 4), (64, 1)];
/// The bend and the climate are compared in sixteenths.
const SIXTEEN: i32 = 16;

/// Which biome: the place of its file in the registry, by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BiomeId(pub u8);

/// What the bend adds at a column, in sixteenths of a centi-degree and of a
/// per-mille.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bend {
    pub t: i32,
    pub wet: i32,
}

/// The table a column is looked up in.
#[derive(Clone, Debug)]
pub struct Biomes {
    /// `(t, wet, id)` of the biomes that have a climate, in the order of their
    /// names, in sixteenths.
    points: Vec<(i32, i32, BiomeId)>,
    above_the_trees: BiomeId,
    too_cold_for_trees: BiomeId,
}

impl Biomes {
    pub fn new(registry: &BiomeRegistry) -> Self {
        let mut points = Vec::new();
        let (mut above, mut cold) = (BiomeId(0), BiomeId(0));
        for (i, biome) in registry.all().iter().enumerate() {
            let id = BiomeId(i as u8);
            match biome.at {
                BiomePoint::Climate { t, wet } => points.push((t * SIXTEEN, wet * SIXTEEN, id)),
                BiomePoint::AboveTheTrees => above = id,
                BiomePoint::TooColdForTrees => cold = id,
            }
        }
        Self {
            points,
            above_the_trees: above,
            too_cold_for_trees: cold,
        }
    }

    /// The biome of a column whose ground stands at `y`. Under the sea's level
    /// the climate is the sea's: a deep bed is not warmer for lying low.
    pub fn pick(&self, climate: &Climate, y: i32, bend: Bend) -> BiomeId {
        let swing = climate.amp * SIXTEEN;
        let t = climate.t_at(y.max(SEA_LEVEL)) * SIXTEEN + bend.t;
        let need = TREES_NEED * SIXTEEN;
        if t + swing < need {
            return if climate.t_sl * SIXTEEN + bend.t + swing >= need {
                self.above_the_trees
            } else {
                self.too_cold_for_trees
            };
        }
        let wet = climate.wet * SIXTEEN + bend.wet;
        let distance = |&(pt, pw, _): &(i32, i32, BiomeId)| {
            let (dt, dw) = ((t - pt) as i64, (wet - pw) as i64);
            dt * dt + WET_WEIGHT * dw * dw
        };
        // `min_by_key` keeps the first of equals: the first by name. A registry
        // has at least one point.
        self.points
            .iter()
            .min_by_key(|p| distance(p))
            .map_or(self.too_cold_for_trees, |p| p.2)
    }
}

/// The bend at a point of its lattice, in sixteenths.
fn bend_node(seed: u64, x: i32, z: i32) -> Bend {
    let total: i32 = OCTAVES.iter().map(|o| o.1).sum();
    let noise = |salt: u64| {
        let mut sum = 0.0;
        for (o, &(wave, weight)) in OCTAVES.iter().enumerate() {
            let (u, v) = (x as f64 / wave as f64, z as f64 / wave as f64);
            sum += weight as f64 * gradient_noise(seed + salt + o as u64, u, v);
        }
        sum / total as f64
    };
    let sixteenths = |most: i32, v: f64| {
        let most = most * SIXTEEN;
        ((v * most as f64 + 0.5).floor() as i32).clamp(-most, most)
    };
    Bend {
        t: sixteenths(BEND_T, noise(BEND_T_SALT)),
        wet: sixteenths(BEND_WET, noise(BEND_WET_SALT)),
    }
}

/// The bend at a column of the maps' seed: the four points round it, mixed in
/// integers.
pub fn bend_at(seed: u64, x: i32, z: i32) -> Bend {
    let n = BEND_NODE;
    let (i, j) = (x.div_euclid(n), z.div_euclid(n));
    let (u, v) = (x - i * n, z - j * n);
    let p =
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| bend_node(seed, (i + a) * n, (j + b) * n));
    let mix = |f: fn(&Bend) -> i32| {
        let s = (n - u) * (n - v) * f(&p[0])
            + u * (n - v) * f(&p[1])
            + (n - u) * v * f(&p[2])
            + u * v * f(&p[3]);
        (s + n * n / 2).div_euclid(n * n)
    };
    Bend {
        t: mix(|b| b.t),
        wet: mix(|b| b.wet),
    }
}
