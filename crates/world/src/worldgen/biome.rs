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

use std::path::Path;
use std::sync::OnceLock;

use cubara_voxel::biome::{BiomeError, BiomePoint, BiomeRegistry, SurfaceRules};
use cubara_voxel::rock::LOOSE;
use cubara_voxel::{BlockId, BlockRegistry, StructureRegistry};

use super::climate::Climate;
use super::map::gradient::gradient_noise;
use super::salts::{BEND_T_SALT, BEND_WET_SALT};
use super::{Cover, GroundLayer, TerrainBlocks, SEA_LEVEL, SOIL_DEPTH};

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
        self.nearest(t, climate.wet * SIXTEEN + bend.wet)
    }

    /// [`pick`](Self::pick), the bend asked only where it can turn the answer.
    pub fn pick_asking(&self, climate: &Climate, y: i32, bend: impl FnOnce() -> Bend) -> BiomeId {
        self.certain(climate, climate, y, y)
            .unwrap_or_else(|| self.pick(climate, y, bend()))
    }

    /// The nearest of the points, `t` and `wet` in sixteenths.
    fn nearest(&self, t: i32, wet: i32) -> BiomeId {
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

    /// **The biome of everything within bounds**, or `None` where the bounds do
    /// not settle it (§6.3, "a chunk asks once"): every column whose climate
    /// lies field by field between `lo` and `hi`, whose ground stands between
    /// `y_lo` and `y_hi`, with whatever bend. Where it answers, [`pick`](Self::pick)
    /// gives that biome for each of them: the cells round the points are convex, so
    /// one nearest point at the four corners of the box is one inside it.
    pub fn certain(&self, lo: &Climate, hi: &Climate, y_lo: i32, y_hi: i32) -> Option<BiomeId> {
        let (most_t, most_wet) = (BEND_T * SIXTEEN, BEND_WET * SIXTEEN);
        let need = TREES_NEED * SIXTEEN;
        // Colder going up, so the coldest stands highest.
        let t_lo = lo.t_at(y_hi.max(SEA_LEVEL)) * SIXTEEN - most_t;
        let t_hi = hi.t_at(y_lo.max(SEA_LEVEL)) * SIXTEEN + most_t;
        if t_hi + hi.amp * SIXTEEN < need {
            let sea_lo = (lo.t_sl + lo.amp) * SIXTEEN - most_t;
            let sea_hi = (hi.t_sl + hi.amp) * SIXTEEN + most_t;
            return if sea_lo >= need {
                Some(self.above_the_trees)
            } else if sea_hi < need {
                Some(self.too_cold_for_trees)
            } else {
                None
            };
        }
        if t_lo + lo.amp * SIXTEEN < need {
            return None;
        }
        let (w_lo, w_hi) = (lo.wet * SIXTEEN - most_wet, hi.wet * SIXTEEN + most_wet);
        let one = self.nearest(t_lo, w_lo);
        [(t_hi, w_lo), (t_lo, w_hi), (t_hi, w_hi)]
            .into_iter()
            .all(|(t, w)| self.nearest(t, w) == one)
            .then_some(one)
    }
}

/// Which of the world's grounds a column wears (§7.3), and which a far face names
/// (`crate::far::Face::surface`). Never saved. Under [`MAX_SURFACES`].
///
/// The first are the grounds **every world has** (`docs/PHASE3_ARCHITECTURE.md`
/// §12.21.13): the land's own, then what lies loose on a canyon's floor, one for each
/// of `cubara_voxel::rock::LOOSE`, then its lush grass. From [`COMMON`](Self::COMMON) on
/// they are those of a world with biomes, worked out from the files at load
/// ([`Surfaces`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SurfaceId(pub u8);

impl SurfaceId {
    /// The land's own ground in a world without biomes: grass, soil and stone.
    pub const PLAIN: SurfaceId = SurfaceId(0);
    /// The same on a canyon's lush floor, where [`LUSH_TREES`](crate::LUSH_TREES)
    /// times as many trees stand.
    pub const LUSH: SurfaceId = SurfaceId(LOOSE.len() as u8 + 1);
    /// The first that not every world has.
    pub const COMMON: SurfaceId = SurfaceId(Self::LUSH.0 + 1);

    /// **What a canyon's own floor wears, whatever the climate**; `None` on all other
    /// ground.
    pub fn of_floor(cover: Cover) -> Option<Self> {
        match cover {
            Cover::Lush => Some(Self::LUSH),
            cover => cover.loose().map(|k| Self(k as u8 + 1)),
        }
    }

    /// What a column covered by `cover` wears in a world without biomes.
    pub fn of_cover(cover: Cover) -> Self {
        Self::of_floor(cover).unwrap_or(Self::PLAIN)
    }

    /// Which of `cubara_voxel::rock::LOOSE` it is, if it is one of them.
    pub fn loose(self) -> Option<usize> {
        (1..Self::LUSH.0)
            .contains(&self.0)
            .then(|| usize::from(self.0) - 1)
    }
}

/// How many grounds there may be: 5 bits of a far face (§10).
pub const MAX_SURFACES: usize = 32;

/// One ground: the block on top, and `sub_depth` blocks of `sub` under it; under
/// that, the rock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surface {
    pub top: BlockId,
    pub sub: BlockId,
    pub sub_depth: u8,
    /// Bare rock from the surface down: `top` and `sub` are not read.
    pub rock: bool,
    /// Grass or soil on top: under water its top row is soil, for no grass grows
    /// there. Any other ground lies the same under water as above it.
    pub turf: bool,
    /// Trees may stand on it.
    pub grows: bool,
}

impl Surface {
    /// What it is made of `depth` blocks under its surface. A ground that is one
    /// block all the way down, sand say, is its surface layer that deep: it has no
    /// soil under it to show.
    pub fn layer(&self, depth: i32) -> GroundLayer {
        if self.rock || depth > i32::from(self.sub_depth) {
            GroundLayer::Stone
        } else if depth <= 0 || (self.top == self.sub && !self.turf) {
            GroundLayer::Surface
        } else {
            GroundLayer::Soil
        }
    }
}

/// The column the rules of [`Surfaces::pick`] are asked about.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    /// The `y` of its surface block.
    pub surface: i32,
    /// The `y` of its highest block of water, if it holds water.
    pub water: Option<i32>,
    /// What a giant canyon makes of it.
    pub cover: Cover,
}

/// **The table of grounds** of a world with biomes, and the rules that go before
/// the biome (§7.2). Built once from the registries.
#[derive(Clone, Debug)]
pub struct Surfaces {
    biomes: Biomes,
    /// By [`SurfaceId`]: those of every world, the biomes' own in the order of their
    /// ids, the beds and beaches that are none of these, and bare rock.
    list: Vec<Surface>,
    /// By [`BiomeId`]: the ground under water, and whether its shore is its own.
    beds: Vec<SurfaceId>,
    no_beach: Vec<bool>,
    beach: SurfaceId,
    cold_beach: SurfaceId,
    rock: SurfaceId,
    above: i32,
    inland: i32,
    gravel_under: i32,
    shallows: i32,
    step: i32,
}

impl Surfaces {
    /// The table of the biomes of `registry`, over the blocks of the terrain.
    pub fn new(registry: &BiomeRegistry, blocks: &BlockRegistry, rules: &SurfaceRules) -> Self {
        let terrain = TerrainBlocks::from_registry(blocks);
        let ground = |top, sub, sub_depth, grows| Surface {
            top,
            sub,
            sub_depth,
            rock: false,
            turf: top == terrain.grass || top == terrain.soil,
            grows,
        };
        const DEEP: u8 = SOIL_DEPTH as u8;
        // Those of every world.
        let land = ground(terrain.grass, terrain.soil, DEEP, true);
        let mut list = vec![land];
        list.extend(terrain.loose.map(|block| ground(block, block, DEEP, false)));
        list.push(land);
        debug_assert_eq!(list.len(), usize::from(SurfaceId::COMMON.0));
        for b in registry.all() {
            list.push(ground(b.top, b.sub, b.sub_depth, b.trees.share > 0));
        }
        // A bed or a beach is the ground of a canyon's floor where that is the same
        // block as deep: one block, one number.
        let loose = |list: &mut Vec<Surface>, block, depth| {
            let surface = ground(block, block, depth, false);
            let at = list.iter().position(|s| *s == surface).unwrap_or_else(|| {
                list.push(surface);
                list.len() - 1
            });
            SurfaceId(at as u8)
        };
        let beds = registry
            .all()
            .iter()
            .map(|b| loose(&mut list, b.bed, DEEP))
            .collect();
        let beach = loose(&mut list, rules.sand, rules.beach_depth);
        let cold_beach = loose(&mut list, rules.gravel, rules.beach_depth);
        let rock = SurfaceId(list.len() as u8);
        list.push(Surface {
            top: BlockId::AIR,
            sub: BlockId::AIR,
            sub_depth: 0,
            rock: true,
            turf: false,
            grows: false,
        });
        assert!(
            list.len() <= MAX_SURFACES,
            "{} grounds, and a far face names {MAX_SURFACES}",
            list.len()
        );
        Self {
            biomes: Biomes::new(registry),
            no_beach: registry
                .all()
                .iter()
                .map(|b| rules.beach_never.contains(&b.name))
                .collect(),
            list,
            beds,
            beach,
            cold_beach,
            rock,
            above: rules.beach_above,
            inland: rules.beach_inland,
            gravel_under: rules.gravel_under,
            shallows: rules.shallows,
            step: rules.rock_step,
        }
    }

    /// The table of the files under `assets`: the biomes and the rules before
    /// them.
    pub fn load(assets: &Path, blocks: &BlockRegistry) -> Result<Self, BiomeError> {
        let trees = StructureRegistry::load(&assets.join("structures"))
            .map_err(|e| BiomeError::Set(e.to_string()))?;
        let biomes = BiomeRegistry::load(&assets.join("biomes"), blocks, &trees)?;
        let rules = SurfaceRules::load(&assets.join("worldgen").join("surfaces.ron"), blocks)?;
        Ok(Self::new(&biomes, blocks, &rules))
    }

    pub fn biomes(&self) -> &Biomes {
        &self.biomes
    }

    /// The ground `id` names.
    pub fn get(&self, id: SurfaceId) -> Surface {
        self.list[usize::from(id.0)]
    }

    /// Every ground, by its id.
    pub fn all(&self) -> &[Surface] {
        &self.list
    }

    /// The grounds that not every world has, each with its id.
    pub fn own(&self) -> impl Iterator<Item = (SurfaceId, Surface)> + '_ {
        let numbered = (0..).map(SurfaceId).zip(self.list.iter().copied());
        numbered.skip(usize::from(SurfaceId::COMMON.0))
    }

    /// The block of a warm beach.
    pub fn sand(&self) -> BlockId {
        self.get(self.beach).top
    }

    /// The ground a biome has of its own.
    pub fn of_biome(&self, biome: BiomeId) -> SurfaceId {
        SurfaceId(SurfaceId::COMMON.0 + biome.0)
    }

    /// The most blocks of loose ground any of them has over its rock.
    pub fn deepest(&self) -> i32 {
        self.list
            .iter()
            .map(|s| i32::from(s.sub_depth))
            .max()
            .unwrap_or(0)
    }

    /// **The first rule that holds** (§7.2): a canyon's own floor or bare wall, bed,
    /// beach, rock, the biome.
    ///
    /// The four neighbours' surfaces, the climate and the bend are asked **only where
    /// a rule comes to them**, for each costs more than all the rules together: the
    /// neighbours of a dry column that is no canyon's, the climate at a shore or where
    /// the `biome` is not known, the bend where the biome or a shore's sand hangs on it
    /// (so that the border between sand and gravel winds as the biomes' do).
    pub fn pick(
        &self,
        at: Place,
        biome: Option<BiomeId>,
        beside: impl FnOnce() -> [i32; 4],
        climate: impl FnOnce() -> Climate,
        bend: impl Fn() -> Bend,
    ) -> SurfaceId {
        if let Some(floor) = SurfaceId::of_floor(at.cover) {
            return floor;
        }
        if at.cover == Cover::Bare {
            return self.rock;
        }
        let over = at.surface - SEA_LEVEL;
        let on_a_shore = match at.water {
            Some(water) => water == SEA_LEVEL && (1..=self.shallows).contains(&-over),
            None => {
                if self.is_steep(at.surface, beside()) {
                    return self.rock;
                }
                (0..=self.above).contains(&over)
            }
        };
        let has_beach = |biome: BiomeId| on_a_shore && !self.no_beach[usize::from(biome.0)];
        // The volcano's rule (§7.2, rule 4) comes before the biome's, in step 7.
        let of_the_land = |biome: BiomeId| match at.water {
            Some(_) => self.beds[usize::from(biome.0)],
            None => self.of_biome(biome),
        };
        if let Some(biome) = biome.filter(|&b| !has_beach(b)) {
            return of_the_land(biome);
        }
        let climate = climate();
        let biome = biome.unwrap_or_else(|| self.biomes.pick_asking(&climate, at.surface, &bend));
        if !has_beach(biome) || (at.water.is_none() && climate.inland >= self.inland) {
            return of_the_land(biome);
        }
        let t = climate.t_at(at.surface.max(SEA_LEVEL)) * SIXTEEN + bend().t;
        if t < self.gravel_under * SIXTEEN {
            self.cold_beach
        } else {
            self.beach
        }
    }

    /// Whether a column whose surface lies at `surface` stands
    /// [`step`](Self::step) blocks or more over or under one of those `beside` it:
    /// bare rock.
    pub fn is_steep(&self, surface: i32, beside: [i32; 4]) -> bool {
        beside.iter().any(|&n| (surface - n).abs() >= self.step)
    }

    /// The step to a neighbour, in blocks, from which on a column is bare rock.
    pub fn step(&self) -> i32 {
        self.step
    }
}

/// The bend over an area: the points of its lattice, made as they are first
/// asked and kept. A chunk is 3 x 3 of them.
pub struct BendView {
    seed: u64,
    i0: i32,
    j0: i32,
    n: usize,
    nodes: Vec<OnceLock<Bend>>,
}

impl BendView {
    /// Of the columns `[min, max]` (blocks, inclusive) of the maps' seed.
    pub fn over(seed: u64, min: [i32; 2], max: [i32; 2]) -> Self {
        let [i0, j0] = min.map(|v| v.div_euclid(BEND_NODE));
        let [i1, j1] = max.map(|v| v.div_euclid(BEND_NODE) + 1);
        let (n, m) = ((i1 - i0 + 1) as usize, (j1 - j0 + 1) as usize);
        Self {
            seed,
            i0,
            j0,
            n,
            nodes: std::iter::repeat_with(OnceLock::new).take(n * m).collect(),
        }
    }

    /// [`bend_at`] of a column, the points kept where it lies in the area.
    pub fn at(&self, x: i32, z: i32) -> Bend {
        mixed(x, z, |i, j| {
            let (a, b) = ((i - self.i0) as usize, (j - self.j0) as usize);
            let node = || bend_node(self.seed, i * BEND_NODE, j * BEND_NODE);
            match self.nodes.get(b.wrapping_mul(self.n).wrapping_add(a)) {
                Some(kept) if a < self.n => *kept.get_or_init(node),
                _ => node(),
            }
        })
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
    mixed(x, z, |i, j| bend_node(seed, i * BEND_NODE, j * BEND_NODE))
}

/// The one mix: `node(i, j)` is the bend at lattice point `(i, j)`.
fn mixed(x: i32, z: i32, node: impl Fn(i32, i32) -> Bend) -> Bend {
    let n = BEND_NODE;
    let (i, j) = (x.div_euclid(n), z.div_euclid(n));
    let (u, v) = (x - i * n, z - j * n);
    let p = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| node(i + a, j + b));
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
