//! From climate to biome (`docs/BIOMES.md` §6): the nearest point of the table,
//! two rules where trees end, and a border bent by a slow noise.
//!
//! **One answer for everything that asks.** A column's biome is a function of
//! the [`Air`] at its place and of nothing else: the climate at the height of the
//! land there, with the bend in it. It is made at the points of a lattice of
//! [`NODE`] blocks and mixed in between, the same from a chunk, from one column and
//! from a far quad.
//!
//! **It has no steps**, so a border has none. In whole centi-degrees and per-mille the
//! climate is a stair whose steps lie twenty to eighty blocks apart, and in whole blocks
//! the ground is another: a border drawn by them runs along the edge of a step like a
//! ruler and frays where two of them cross. A river's bed and a sunken cave are no
//! other land either: the height is that of the land before they were cut into it.
//!
//! Integers in every decision. The bend's noise is made in `f64` and rounded once, at the
//! points; what a column gets of them is exact ([`FINE`]).

use std::path::Path;
use std::sync::OnceLock;

use cubara_voxel::biome::{BiomeError, BiomePoint, BiomeRegistry, SurfaceRules};
use cubara_voxel::rock::LOOSE;
use cubara_voxel::{BlockId, BlockRegistry, Face, StructureRegistry};

use super::climate::Climate;
use super::map::gradient::gradient_noise;
use super::salts::{BEND_T_SALT, BEND_WET_SALT};
use super::{Cover, GroundLayer, TerrainBlocks, SEA_LEVEL, SOIL_DEPTH};

/// The most the bend moves the temperature, centi-°C. PROVISIONAL.
pub const BEND_T: i32 = 48;
/// The most the bend moves the wetness, per-mille. PROVISIONAL.
pub const BEND_WET: i32 = 12;
/// How many times as much the bend counts in the warmth at the sea's level, as far as the
/// land is high enough for it ([`Air::bent`]). That warmth alone parts the two lands without
/// trees ([`Biomes::pick`]): neither the height of the land nor the wetness moves their
/// border, and counted once it was the straightest of all over 700 blocks, with bays 41 deep
/// against 99 for the others; now 93 (§6.3). PROVISIONAL.
pub const BEND_SEA: i32 = 3;
/// Blocks between two points the air is made at.
pub const NODE: i32 = 8;
/// Trees need this in the warmest time of the year, centi-°C.
pub const TREES_NEED: i32 = 1_000;
/// How much one per-mille of wetness counts against one centi-degree, squared:
/// one degree weighs as much as 25 per-mille.
const WET_WEIGHT: i64 = 16;
/// The bend's octaves: wavelength in blocks and weight. The first moves a border as a
/// whole, the two in the middle are twice as steep and give it its bays and tongues, the
/// last roughens its edge by a block or two. PROVISIONAL.
const OCTAVES: [(i32, i32); 4] = [(1024, 32), (256, 16), (64, 4), (24, 1)];
/// How much each octave of the temperature's bend counts for where a land's patches lie
/// ([`Air::patch`]): bare stretches between them, and an edge that is no circle.
const PATCH: [i32; 4] = [0, 3, 3, 1];
/// What the patches' value is counted in.
const PATCH_UNIT: f64 = 1024.0;
/// **Over which value a share of the ground is a patch**: the value that a twentieth,
/// two twentieths ... ten twentieths of all columns lie over, measured over 700,000 of
/// them; over a half it is the same table upside down.
const PATCH_OVER: [i32; 11] = [722, 315, 248, 201, 164, 131, 102, 75, 49, 24, 0];
/// The unit the air is weighed in: so many in a centi-degree, and in a per-mille.
///
/// A point of the lattice has whole [`SIXTEENTH`]s, and a column gets of the four points
/// round it so many 64ths of the lattice's cell: that is **exact**. Rounded after the mix,
/// the warmth and the wetness would each jump at places of its own, and a border goes by
/// both: along its whole length single columns lay loose in the other land.
pub const FINE: i32 = 16 * NODE * NODE;
/// What the climate, the land's height and the bend are rounded to at a point.
const SIXTEENTH: i32 = FINE / 16;

/// Which biome: the place of its file in the registry, by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BiomeId(pub u8);

/// What the bend adds at a column ([`FINE`]), and where its patches lie ([`Air::patch`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bend {
    pub t: i32,
    pub wet: i32,
    pub patch: i32,
}

/// **What the biome of a place goes by**: its climate at the height of the land, the bend
/// in it ([`FINE`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Air {
    /// The year's mean at the land's height, and at the sea's level.
    pub t: i32,
    pub t_sl: i32,
    /// Half the difference between summer and winter.
    pub swing: i32,
    pub wet: i32,
    /// Where a land wears its patches: over the value that gives their share
    /// ([`patch_over`]).
    pub patch: i32,
}

impl Air {
    /// The air over land that stands `land` 256ths of a block above the sea, with the
    /// climate there in sixteenths ([`ClimateRow::fine`](super::climate::ClimateRow::fine))
    /// and the climate's `lapse`; no bend in it. Under the sea's level the climate is the
    /// sea's: a deep bed is not warmer for lying low.
    pub fn over([t_sl, swing, wet]: [i32; 3], lapse: i32, land: i32) -> Self {
        let up = i64::from(land.max(0));
        let colder = (i64::from(lapse) * up * 16).div_euclid(100 * 256) as i32;
        let [t, t_sl, swing, wet] = [t_sl - colder, t_sl, swing, wet].map(|v| v * SIXTEENTH);
        Self {
            t,
            t_sl,
            swing,
            wet,
            patch: 0,
        }
    }

    /// The air of a `climate` in whole units, over a column whose ground stands at `y`.
    pub fn at_height(climate: &Climate, y: i32) -> Self {
        let fine = [climate.t_sl, climate.amp, climate.wet].map(|v| v * 16);
        Self::over(fine, climate.lapse, (y - SEA_LEVEL) * 256)
    }

    /// The same air with the bend in it. In the warmth at the sea's level it counts
    /// [`BEND_SEA`] times, but what that adds goes no further than half of what the height
    /// of the land makes colder. So the belt of meadow between the last trees and the tundra
    /// is nowhere shut, and there is none by the sea, where the two warmths are one. In
    /// whole [`SIXTEENTH`]s, as everything at a point of the lattice.
    pub fn bent(self, bend: Bend) -> Self {
        let most = (self.t_sl - self.t).max(0) / (2 * SIXTEENTH) * SIXTEENTH;
        let more = ((BEND_SEA - 1) * bend.t).clamp(-most, most);
        Self {
            t: self.t + bend.t,
            t_sl: self.t_sl + bend.t + more,
            swing: self.swing,
            wet: self.wet + bend.wet,
            patch: self.patch + bend.patch,
        }
    }

    /// The air over ground that the water beside it soaks by `soak` and that lies as `flat`
    /// as [`flats`](super::flats) says: the humidity is then the ground's
    /// ([`soaked`](super::soak::soaked)).
    pub fn soaked(self, soak: i32, flat: impl FnOnce() -> i32) -> Self {
        let wet = super::soak::soaked(self.wet, soak, flat, FINE);
        Self { wet, ..self }
    }

    /// The lowest and the highest of each, `of` among them.
    pub fn bounds([lo, hi]: [Self; 2], of: Self) -> [Self; 2] {
        let each = |f: fn(i32, i32) -> i32, a: Self| Self {
            t: f(a.t, of.t),
            t_sl: f(a.t_sl, of.t_sl),
            swing: f(a.swing, of.swing),
            wet: f(a.wet, of.wet),
            patch: f(a.patch, of.patch),
        };
        [each(i32::min, lo), each(i32::max, hi)]
    }

    /// Bounds of air without its bend, widened by the most a bend can do to the biome.
    pub fn whatever_the_bend([lo, hi]: [Self; 2]) -> [Self; 2] {
        let [t, t_sl, wet] = [BEND_T, BEND_SEA * BEND_T, BEND_WET].map(|v| v * FINE);
        let by = |of: Self, way: i32| Self {
            t: of.t + way * t,
            t_sl: of.t_sl + way * t_sl,
            wet: of.wet + way * wet,
            ..of
        };
        [by(lo, -1), by(hi, 1)]
    }

    fn values(self) -> [i32; 5] {
        [self.t, self.t_sl, self.swing, self.wet, self.patch]
    }

    fn of_values([t, t_sl, swing, wet, patch]: [i32; 5]) -> Self {
        Self {
            t,
            t_sl,
            swing,
            wet,
            patch,
        }
    }
}

/// The value of [`Air::patch`] over which `share` per-mille of all ground lies.
pub fn patch_over(share: u32) -> i32 {
    let share = share.min(1000) as i32;
    let upper = share.min(1000 - share);
    let (k, rest) = (upper / 50, upper % 50);
    let [a, b] = [k, (k + 1).min(10)].map(|k| PATCH_OVER[k as usize]);
    let over = a + (b - a) * rest / 50;
    if share > 500 {
        -over
    } else {
        over
    }
}

/// How far from a border the trees of both lands stand together, on either side of it, and
/// over how much warmth they thin out below the line where trees end ([`FINE`]).
/// PROVISIONAL.
const BELT: i32 = 240 * FINE;
/// Over that line some low ones stand yet, fewer and fewer over so much colder air: 80
/// blocks up. PROVISIONAL.
const LAST_TREES: i32 = 120 * FINE;
/// How many of a land's trees are left at that line, in 1,000. PROVISIONAL.
const AT_THE_LINE: i32 = 150;

/// What part of the `whole` it is, in 1,000.
fn in_1000(of: i32, whole: i32) -> i32 {
    (i64::from(of) * 1000 / i64::from(whole)) as i32
}

/// How many of a land's trees are left, in 1,000, where the warmest time of the year is
/// `warm` over the line where trees end.
fn left_below_the_line(warm: i32) -> i32 {
    AT_THE_LINE + in_1000(warm.min(BELT), BELT) * (1000 - AT_THE_LINE) / 1000
}

/// ...and of the land above the trees where it is under that line: `warm` is below 0.
fn left_over_the_line(warm: i32) -> i32 {
    1000 - in_1000((-warm).min(LAST_TREES), LAST_TREES)
}

/// How far two of the [`Biomes`]' points lie apart, as [`WET_WEIGHT`] weighs it.
fn apart(a: &(i32, i32, BiomeId), b: &(i32, i32, BiomeId)) -> i64 {
    let (dt, dw) = (i64::from(a.0 - b.0), i64::from(a.1 - b.1));
    (dt * dt + WET_WEIGHT * dw * dw).isqrt().max(1)
}

/// Whose trees stand at a place ([`Biomes::among`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Among {
    pub own: BiomeId,
    /// The land across the nearest border, and how many of 1,000 squares are its.
    pub across: BiomeId,
    pub strays: i32,
    /// How many of a land's trees there are, in 1,000 of them.
    pub thin: i32,
    /// Over the line where trees end.
    pub stunted: bool,
    /// Set where water has made the place another land than its air is ([`own`](Self::own)).
    pub by_water: Option<ByWater>,
}

/// How a place lies to the water that has made it the land it is ([`Biomes::among_by_water`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByWater {
    /// The land of its air: that beyond the water's reach.
    pub land: BiomeId,
    /// How soaked its ground is, in 1,000: all of that at the water's edge.
    pub soak: i32,
    /// Whether the water is a lake's or a pond's.
    pub lake: bool,
}

/// The table a column is looked up in.
#[derive(Clone, Debug)]
pub struct Biomes {
    /// `(t, wet, id)` of the biomes that have a climate, in the order of their
    /// names ([`FINE`]).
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
                BiomePoint::Climate { t, wet } => points.push((t * FINE, wet * FINE, id)),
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

    /// The biome of a place.
    pub fn pick(&self, air: &Air) -> BiomeId {
        let need = TREES_NEED * FINE;
        if air.t + air.swing < need {
            return if air.t_sl + air.swing >= need {
                self.above_the_trees
            } else {
                self.too_cold_for_trees
            };
        }
        self.nearest(air.t, air.wet)
    }

    /// **Whose trees stand at a place** (§6.3): its own land's, and now and then those of
    /// the land across the nearest border, more often the nearer that is. Below the line
    /// where trees end they thin out, and a few low ones stand over it.
    pub fn among(&self, air: &Air) -> Among {
        let own = self.pick(air);
        let warm = air.t + air.swing - TREES_NEED * FINE;
        if warm < 0 {
            return Among {
                own,
                across: own,
                strays: 0,
                thin: if own == self.above_the_trees {
                    left_over_the_line(warm)
                } else {
                    1000
                },
                stunted: true,
                by_water: None,
            };
        }
        let thin = left_below_the_line(warm);
        let distance = |&(pt, pw, _): &(i32, i32, BiomeId)| {
            let (dt, dw) = (i64::from(air.t - pt), i64::from(air.wet - pw));
            dt * dt + WET_WEIGHT * dw * dw
        };
        let of = |id: BiomeId| self.points.iter().find(|p| p.2 == id);
        let others = self.points.iter().filter(|p| p.2 != own);
        let (mut across, mut strays) = (own, 0);
        if let (Some(near), Some(next)) = (of(own), others.min_by_key(|p| distance(p))) {
            let margin = (distance(next) - distance(near)) / (2 * apart(near, next));
            let margin = margin.min(i64::from(BELT)) as i32;
            (across, strays) = (next.2, 500 - in_1000(margin, BELT) / 2);
        }
        Among {
            own,
            across,
            strays,
            thin,
            stunted: false,
            by_water: None,
        }
    }

    /// [`among`](Self::among) of a place whose ground is as `wet` as water makes it, and whose
    /// `air` alone would be drier. Where that makes no other land of it, its trees are those
    /// of its air: beside a river's green the desert is as bare as everywhere.
    pub fn among_by_water(&self, air: &Air, wet: &Air, soak: i32, lake: bool) -> Among {
        let land = self.pick(air);
        if self.pick(wet) == land {
            return self.among(air);
        }
        Among {
            by_water: Some(ByWater { land, soak, lake }),
            ..self.among(wet)
        }
    }

    /// **Whose trees may stand where the air lies field by field between `lo` and `hi`**, and
    /// how many are left of them at most, in 1,000: every land [`among`](Self::among) can
    /// give a tree of for such air, as its own or as the one across. It may name a land too
    /// many, and never one too few.
    ///
    /// The difference between the squares of the distances to two points is a plane over the
    /// box, so it is least at a corner. A land that some other one beats at all four by as
    /// much as the belt is wide has no tree in the box: where the other is the place's own the
    /// belt ends before it, and where that is a third the other is the nearer across.
    pub fn may_stand(&self, [lo, hi]: &[Air; 2], mut each: impl FnMut(BiomeId, i32)) {
        let need = TREES_NEED * FINE;
        let [coldest, warmest] = [lo, hi].map(|air| air.t + air.swing - need);
        if coldest < 0 {
            if hi.t_sl + hi.swing >= need {
                each(self.above_the_trees, left_over_the_line(warmest.min(-1)));
            }
            if lo.t_sl + lo.swing < need {
                each(self.too_cold_for_trees, 1000);
            }
        }
        if warmest < 0 {
            return;
        }
        let corners = [
            (lo.t, lo.wet),
            (hi.t, lo.wet),
            (lo.t, hi.wet),
            (hi.t, hi.wet),
        ];
        let distance = |p: &(i32, i32, BiomeId), (t, wet): (i32, i32)| {
            let (dt, dw) = (i64::from(t - p.0), i64::from(wet - p.1));
            dt * dt + WET_WEIGHT * dw * dw
        };
        for own in &self.points {
            let beats = |other: &&(i32, i32, BiomeId)| {
                let belt = 2 * i64::from(BELT);
                let by = |at| distance(own, at) - distance(other, at);
                corners.iter().all(|&at| by(at) > 0)
                    && corners.iter().all(|&at| by(at) >= belt * apart(own, other))
            };
            if !self.points.iter().any(|other| beats(&other)) {
                each(own.2, left_below_the_line(warmest));
            }
        }
    }

    /// The nearest of the points to `t` and `wet` ([`FINE`]).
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

    /// **The biome of everything within bounds**, or `None` where the bounds do not
    /// settle it (§6.3, "a chunk asks once"): of every place whose air lies field by field
    /// between `lo` and `hi`. Where it answers, [`pick`](Self::pick) gives that biome for
    /// each of them: the cells round the points are convex, so one nearest point at the
    /// four corners of the box is one inside it.
    pub fn certain(&self, [lo, hi]: &[Air; 2]) -> Option<BiomeId> {
        let need = TREES_NEED * FINE;
        if hi.t + hi.swing < need {
            return if lo.t_sl + lo.swing >= need {
                Some(self.above_the_trees)
            } else if hi.t_sl + hi.swing < need {
                Some(self.too_cold_for_trees)
            } else {
                None
            };
        }
        if lo.t + lo.swing < need {
            return None;
        }
        let one = self.nearest(lo.t, lo.wet);
        [(hi.t, lo.wet), (lo.t, hi.wet), (hi.t, hi.wet)]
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
    /// A land's ground **as it is seen from afar**, where its patches are too small to be
    /// told apart: in this share of it, per-mille, the top is this block. Only a far quad
    /// wider than [`PICKED_GROUND`](super::PICKED_GROUND) wears such a ground.
    pub mixed: Option<(BlockId, u32)>,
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

/// Whether the column `(x, z)` of a flower drift is one that has them: one of three, by a
/// hash of its place.
fn has_flowers(x: i32, z: i32) -> bool {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9) ^ (z as u32).wrapping_mul(0x85EB_CA6B);
    h = (h ^ (h >> 16)).wrapping_mul(0x2C1B_3C6D);
    (h ^ (h >> 13)).is_multiple_of(3)
}

/// **The table of grounds** of a world with biomes, and the rules that go before
/// the biome (§7.2). Built once from the registries.
#[derive(Clone, Debug)]
pub struct Surfaces {
    /// The ground with flowers and that of the meadow round them ([`Surfaces::strewn`]).
    flowers: Option<(SurfaceId, SurfaceId)>,
    biomes: Biomes,
    /// By [`BiomeId`].
    names: Vec<String>,
    /// By [`SurfaceId`]: those of every world, the biomes' own in the order of their
    /// ids, the beds and beaches that are none of these, and bare rock.
    list: Vec<Surface>,
    /// By [`BiomeId`]: the ground under water, and whether its shore is its own.
    beds: Vec<SurfaceId>,
    no_beach: Vec<bool>,
    /// By [`BiomeId`]: the ground of its patches and the value they lie over
    /// ([`Air::patch`]), and what its own ground is from afar.
    patches: Vec<Option<(SurfaceId, i32)>>,
    /// By [`BiomeId`]: the value its shallow pools lie over; `None` where it has none.
    pools: Vec<Option<i32>>,
    /// The driest air over which the wettest ground can lie in a land with pools ([`FINE`]).
    pools_from: i32,
    from_afar: Vec<SurfaceId>,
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
            turf: top != sub || [terrain.grass, terrain.soil].contains(&top),
            grows,
            mixed: None,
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
        // A patch, a bed or a beach is the ground of a canyon's floor where that is the
        // same block as deep: one block, one number. Trees stand on a patch of a kind of
        // its own if they stand in its land; under water none does.
        let loose = |list: &mut Vec<Surface>, block, depth, grows| {
            let same = |s: &Surface| [s.top, s.sub] == [block; 2] && s.sub_depth == depth;
            let at = list.iter().position(same).unwrap_or_else(|| {
                list.push(ground(block, block, depth, grows));
                list.len() - 1
            });
            SurfaceId(at as u8)
        };
        let patches: Vec<_> = registry
            .all()
            .iter()
            .map(|b| {
                let (block, share) = b.patch?;
                let grows = b.trees.share > 0;
                // A patch of another land's turf (the taiga's moss) is that land's ground,
                // the turf over its soil, and takes no number of its own.
                let turf = registry.all().iter().position(|of| {
                    of.top == block && of.sub != block && (of.trees.share > 0) == grows
                });
                // A turf that is no land's own (the heath, the flowers: its top is another
                // picture than its underside) lies over this land's soil.
                let face = |face| blocks.texture_for_face(block, face);
                let id = match turf {
                    Some(of) => SurfaceId(SurfaceId::COMMON.0 + of as u8),
                    None if face(Face::PosY) != face(Face::NegY) => {
                        list.push(ground(block, b.sub, b.sub_depth, grows));
                        SurfaceId(list.len() as u8 - 1)
                    }
                    None => loose(&mut list, block, DEEP, grows),
                };
                Some((id, patch_over(share)))
            })
            .collect();
        let beds = registry
            .all()
            .iter()
            .map(|b| loose(&mut list, b.bed, DEEP, false))
            .collect();
        let beach = loose(&mut list, rules.sand, rules.beach_depth, false);
        let cold_beach = loose(&mut list, rules.gravel, rules.beach_depth, false);
        let from_afar = (0..)
            .zip(registry.all())
            .map(|(i, b)| {
                let own = SurfaceId::COMMON.0 + i;
                if b.patch.is_none() {
                    return SurfaceId(own);
                }
                list.push(Surface {
                    mixed: b.patch,
                    ..list[usize::from(own)]
                });
                SurfaceId(list.len() as u8 - 1)
            })
            .collect();
        let rock = SurfaceId(list.len() as u8);
        list.push(Surface {
            top: BlockId::AIR,
            sub: BlockId::AIR,
            sub_depth: 0,
            rock: true,
            turf: false,
            grows: false,
            mixed: None,
        });
        assert!(
            list.len() <= MAX_SURFACES,
            "{} grounds, and a far face names {MAX_SURFACES}",
            list.len()
        );
        let flowers = blocks.id_of("cubara:alpine_flowers").and_then(|flowers| {
            let (land, (patch, _)) = (0..).zip(&patches).find_map(|(k, p)| {
                p.filter(|(id, _)| list[usize::from(id.0)].top == flowers)
                    .map(|p| (k, p))
            })?;
            Some((patch, SurfaceId(SurfaceId::COMMON.0 + land)))
        });
        let biomes = Biomes::new(registry);
        let pools: Vec<_> = (registry.all().iter())
            .map(|b| (b.pools > 0).then(|| patch_over(b.pools)))
            .collect();
        // (By steps of 10 per-mille and of half a degree: a land is far wider.)
        let has_pools = |wet: &i32| {
            let wettest = super::soak::wettest(*wet, FINE);
            let land = |t: i32| biomes.nearest(t * 50 * FINE, wettest);
            (-60..=80).any(|t| pools[usize::from(land(t).0)].is_some())
        };
        let pools_from = (0..=100).map(|k| k * 10 * FINE).find(has_pools);
        Self {
            flowers,
            biomes,
            pools_from: pools_from.map_or(i32::MAX, |wet| wet - 10 * FINE),
            names: registry.all().iter().map(|b| b.name.clone()).collect(),
            no_beach: registry
                .all()
                .iter()
                .map(|b| rules.beach_never.contains(&b.name))
                .collect(),
            pools,
            list,
            beds,
            patches,
            from_afar,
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

    /// What the biomes' files call them, by [`BiomeId`].
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The biome whose file is called `name`.
    pub fn named(&self, name: &str) -> Option<BiomeId> {
        let at = self.names.iter().position(|n| n == name)?;
        Some(BiomeId(at as u8))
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

    /// What the column `(x, z)` wears of what [`pick`](Self::pick) says. A drift of flowers
    /// has them in one column of three, strewn: with them on every block the one picture
    /// stood in rows. The other columns wear the meadow itself.
    pub fn strewn(&self, wears: SurfaceId, [x, z]: [i32; 2]) -> SurfaceId {
        match self.flowers {
            Some((flowers, meadow)) if wears == flowers && !has_flowers(x, z) => meadow,
            _ => wears,
        }
    }

    /// What the land `biome` wears at a place whose air is `air`: its own ground, or one
    /// of its patches.
    fn of_land(&self, biome: BiomeId, air: impl FnOnce() -> Air) -> SurfaceId {
        match self.patches[usize::from(biome.0)] {
            Some((patch, over)) if air().patch > over => patch,
            _ => self.of_biome(biome),
        }
    }

    /// Whether air with `wet` of humidity ([`FINE`]) is too dry for a land with pools, however
    /// soaked its ground and whatever the bend.
    pub fn too_dry_for_pools(&self, wet: i32) -> bool {
        wet + BEND_WET * FINE < self.pools_from
    }

    /// Whether `land` has pools.
    pub fn has_pools(&self, land: BiomeId) -> bool {
        self.pools[usize::from(land.0)].is_some()
    }

    /// Whether a place whose patches' value is `patch` lies as deep in one as the pools of any
    /// land do.
    pub fn is_deep_in_a_patch(&self, patch: i32) -> bool {
        self.pools.iter().flatten().any(|&over| patch > over)
    }

    /// Whether a place whose air (with what water gives its ground in it) is `air` may be a
    /// shallow pool: in the heart of a patch of a land that has them.
    pub fn is_pool(&self, air: &Air) -> bool {
        let land = self.biomes.pick(air);
        self.pools[usize::from(land.0)].is_some_and(|over| air.patch > over)
    }

    /// The ground of a land where its patches are not told apart ([`Surface::mixed`]).
    pub fn from_afar(&self, biome: BiomeId) -> SurfaceId {
        self.from_afar[usize::from(biome.0)]
    }

    /// **The first rule that holds** (§7.2): a canyon's own floor or bare wall, bed,
    /// beach, rock, the biome with its patches.
    ///
    /// The `biome`, the surfaces of the four columns `beside`, how far `inland` it is and
    /// the `air` are asked **only where a rule comes to them**, for each costs more than
    /// all the rules together: the columns beside a dry one that is no canyon's, how far
    /// inland on a shore, the air where the land has patches and where a shore's sand hangs
    /// on it (so that the border between sand and gravel winds as the biomes' do).
    pub fn pick(
        &self,
        at: Place,
        biome: impl FnOnce() -> BiomeId,
        beside: impl FnOnce() -> [i32; 4],
        inland: impl FnOnce() -> i32,
        air: impl Fn() -> Air,
    ) -> SurfaceId {
        self.rules(at, biome, beside, inland, &air)
            .unwrap_or_else(|biome| self.of_land(biome, air))
    }

    /// The rules that go before the biome, or the biome whose land the column is.
    fn rules(
        &self,
        at: Place,
        biome: impl FnOnce() -> BiomeId,
        beside: impl FnOnce() -> [i32; 4],
        inland: impl FnOnce() -> i32,
        air: impl FnOnce() -> Air,
    ) -> Result<SurfaceId, BiomeId> {
        if let Some(floor) = SurfaceId::of_floor(at.cover) {
            return Ok(floor);
        }
        if at.cover == Cover::Bare {
            return Ok(self.rock);
        }
        let over = at.surface - SEA_LEVEL;
        let on_a_shore = match at.water {
            Some(water) => water == SEA_LEVEL && (1..=self.shallows).contains(&-over),
            None => {
                if self.is_steep(at.surface, beside()) {
                    return Ok(self.rock);
                }
                (0..=self.above).contains(&over)
            }
        };
        // The volcano's rule (§7.2, rule 4) comes before the biome's, in step 7.
        let biome = biome();
        let is_wet = at.water.is_some();
        let has_beach = on_a_shore && !self.no_beach[usize::from(biome.0)];
        if has_beach && (is_wet || inland() < self.inland) {
            return Ok(if air().t < self.gravel_under * FINE {
                self.cold_beach
            } else {
                self.beach
            });
        }
        if is_wet {
            return Ok(self.beds[usize::from(biome.0)]);
        }
        Err(biome)
    }

    /// [`pick`](Self::pick) for the columns of a wide far quad that is all the land
    /// `biome`, on level ground.
    pub fn pick_from_afar(
        &self,
        at: Place,
        biome: BiomeId,
        inland: i32,
        air: impl FnOnce() -> Air,
    ) -> SurfaceId {
        self.rules(at, || biome, || [at.surface; 4], || inland, air)
            .unwrap_or_else(|biome| self.from_afar(biome))
    }

    /// Whether a column whose surface lies at `surface` stands
    /// [`step`](Self::step) blocks or more over or under one of those `beside` it:
    /// bare rock.
    pub fn is_steep(&self, surface: i32, beside: [i32; 4]) -> bool {
        beside.iter().any(|&n| (surface - n).abs() >= self.step)
    }
}

/// The air over an area: the points of its lattice, made as they are first asked and
/// kept. A chunk is 3 x 3 of them. An accelerator, never a source: a point outside it is
/// made each time.
pub struct AirView {
    i0: i32,
    j0: i32,
    n: usize,
    nodes: Vec<Kept>,
}

/// What is kept of a point: its air, its bend, and of the cell it is the lowest corner of the
/// one biome of all its columns, if there is one.
#[derive(Default)]
struct Kept {
    still: OnceLock<Air>,
    bend: OnceLock<Bend>,
    land: OnceLock<Option<BiomeId>>,
}

impl AirView {
    /// Of the columns `[min, max]` (blocks, inclusive).
    pub fn over(min: [i32; 2], max: [i32; 2]) -> Self {
        let [i0, j0] = min.map(|v| v.div_euclid(NODE));
        let [i1, j1] = max.map(|v| v.div_euclid(NODE) + 1);
        let (n, m) = ((i1 - i0 + 1) as usize, (j1 - j0 + 1) as usize);
        Self {
            i0,
            j0,
            n,
            nodes: std::iter::repeat_with(Default::default)
                .take(n * m)
                .collect(),
        }
    }

    fn kept(&self, i: i32, j: i32) -> Option<&Kept> {
        let (a, b) = (i - self.i0, j - self.j0);
        if a < 0 || b < 0 || a as usize >= self.n {
            return None;
        }
        self.nodes.get(b as usize * self.n + a as usize)
    }

    /// The air at the point `(i, j)`, its bend not in it.
    pub fn still(&self, i: i32, j: i32, make: impl Fn() -> Air) -> Air {
        self.kept(i, j)
            .map_or_else(&make, |kept| *kept.still.get_or_init(&make))
    }

    /// The bend at the point `(i, j)`.
    pub fn bend(&self, i: i32, j: i32, make: impl Fn() -> Bend) -> Bend {
        self.kept(i, j)
            .map_or_else(&make, |kept| *kept.bend.get_or_init(&make))
    }

    /// The one biome of every column of the cell whose lowest corner is `(i, j)`.
    pub fn land(&self, i: i32, j: i32, make: impl Fn() -> Option<BiomeId>) -> Option<BiomeId> {
        self.kept(i, j)
            .map_or_else(&make, |kept| *kept.land.get_or_init(&make))
    }
}

/// The air at a column: `node(i, j)` is that at the lattice's point `(i, j)`.
pub fn air_between(x: i32, z: i32, node: impl Fn(i32, i32) -> Air) -> Air {
    Air::of_values(mixed(NODE, x, z, |i, j| node(i, j).values()))
}

/// The bend at a point of the lattice.
pub fn bend_node(seed: u64, x: i32, z: i32) -> Bend {
    let octaves = |salt: u64| -> [f64; OCTAVES.len()] {
        std::array::from_fn(|o| {
            let wave = OCTAVES[o].0 as f64;
            let salt = seed + salt + o as u64;
            gradient_noise(salt, x as f64 / wave, z as f64 / wave)
        })
    };
    // The mean of the octaves by their weights, rounded to `unit`ths.
    let mean = |octaves: &[f64; OCTAVES.len()], weights: [i32; OCTAVES.len()], unit: f64| {
        let (mut sum, mut total) = (0.0, 0);
        for (v, weight) in octaves.iter().zip(weights) {
            sum += weight as f64 * v;
            total += weight;
        }
        (sum / total as f64 * unit + 0.5).floor() as i32
    };
    let weights = OCTAVES.map(|o| o.1);
    let bend = |octaves: &[f64; OCTAVES.len()], most: i32| {
        let most = most * 16;
        mean(octaves, weights, most as f64).clamp(-most, most) * SIXTEENTH
    };
    let (t, wet) = (octaves(BEND_T_SALT), octaves(BEND_WET_SALT));
    Bend {
        t: bend(&t, BEND_T),
        wet: bend(&wet, BEND_WET),
        patch: mean(&t, PATCH, PATCH_UNIT),
    }
}

/// The bend at a column of the maps' seed.
pub fn bend_at(seed: u64, x: i32, z: i32) -> Bend {
    let [t, wet, patch] = mixed(NODE, x, z, |i, j| {
        let b = bend_node(seed, i * NODE, j * NODE);
        [b.t, b.wet, b.patch]
    });
    Bend { t, wet, patch }
}

/// The one mix: `node(i, j)` is what lies at the point `(i, j)` of a lattice `n` blocks apart;
/// the four round a column by their share of its cell, which is a whole number of `n * n`ths
/// ([`FINE`]). A point that has no share in it is not asked.
pub(super) fn mixed<const N: usize>(
    n: i32,
    x: i32,
    z: i32,
    node: impl Fn(i32, i32) -> [i32; N],
) -> [i32; N] {
    let (i, j) = (x.div_euclid(n), z.div_euclid(n));
    let (u, v) = (x - i * n, z - j * n);
    let mut sum = [n * n / 2; N];
    for (a, b, weight) in [
        (0, 0, (n - u) * (n - v)),
        (1, 0, u * (n - v)),
        (0, 1, (n - u) * v),
        (1, 1, u * v),
    ] {
        if weight > 0 {
            let point = node(i + a, j + b);
            for (sum, v) in sum.iter_mut().zip(point) {
                *sum += weight * v;
            }
        }
    }
    sum.map(|sum| sum.div_euclid(n * n))
}
