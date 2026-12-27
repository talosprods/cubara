//! **Where a new player begins**, in a world with lands (`docs/BIOMES.md` §12): a place
//! that is beautiful at first sight, and which way they look.
//!
//! The search walks square rings of places round the origin, [`STEP`] blocks apart, as the
//! start of a world without lands does (`Server::world_spawn`). Every place must first pass
//! the hard rules that no block is needed for; what passes is **scored by the view it
//! has**, read off the nodes of the map. Only the best of a batch are asked for their
//! blocks: a dry, level column in the open with trees and water a walk away.
//!
//! Everything compared is an integer, and the places are taken in one order, so the start is
//! the same on every system (Rule 1). Heights are 1/256 block above the sea unless a name
//! says blocks.

use cubara_voxel::{Angle, BiomeRegistry};

use super::map::maps::View;
use super::{TerrainBlocks, WorldGen, SEA_LEVEL};
use crate::climate::Climate;
use crate::world::World;

/// How far apart the places of the rings are, and how far out the rings go.
/// **Chosen, not derived**: the first is the distance of the start of a world without
/// lands, a multiple of the climate's lattice.
const STEP: i32 = 256;
const REACH: i32 = 131_072;
const _: () = assert!(STEP % crate::climate::LATTICE == 0);
/// How many places that pass the rules without blocks are scored before the best of them
/// are asked for their blocks, and how many such batches there are before the search
/// takes what it has. **Chosen, not derived.**
const BATCH: usize = 48;
const BATCHES: usize = 8;
/// Of a batch, how many places are asked for their blocks at most, and after how many that
/// hold the search stops.
const ASKED: usize = 16;
const ENOUGH: usize = 4;
/// How many batches the search goes on for the kind of start its world wants, before it
/// takes the best it has.
const FOR_ITS_KIND: usize = 2;
/// How many rings past the first place that passes a batch is waited for, before what
/// there is is asked: a long walk over land that seldom passes makes many regions.
const WAIT_RINGS: i32 = 6;

/// **The search has a budget**, so that a world never waits long to open: after this many
/// squares of the fine map, or this many places asked for their blocks, it takes the best
/// it has. Counted, never timed: every machine stops at the same place. **Chosen, not
/// derived.**
pub const REGIONS_MOST: usize = 40;
pub const ASKED_MOST: usize = 32;
/// The side of a region of the fine map, in blocks.
const REGION: i32 = 2048;

/// What a search has cost: the regions of the fine map its places read, and the places it
/// asked for their blocks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spent {
    regions: std::collections::BTreeSet<(i32, i32)>,
    pub asked: usize,
}

impl Spent {
    pub fn regions(&self) -> usize {
        self.regions.len()
    }

    /// Whether the budget is at its end for a search that holds `held`: twice as much is
    /// spent while nothing held has trees and water near.
    fn all(&self, held: &Held) -> bool {
        let times = if held.other.is_some() { 1 } else { 2 };
        self.regions.len() >= times * REGIONS_MOST || self.asked >= times * ASKED_MOST
    }
}

/// The least a start stands above the sea, in blocks.
const ABOVE_SEA: i32 = 2;
/// **The search goes over the coarse ground first** (#350): asking a column's
/// ground makes its level-3 region (2,048 blocks), and with the origin at sea
/// the rings go out to the coast -- 140 regions at the median distance, 1,040
/// at 33 km, 3,900 at 84 km. A column whose ground on map level 1 (a quad of
/// `COARSE_QUAD` blocks, one region of it 131 km) is more than
/// `COARSE_MARGIN` blocks under the land bar is not asked about on the
/// fine ground. **Measured, not derived**: over 12 seeds and 25,921 columns of
/// 256 apart each (311,000 in all, out to 20 km), no column with fine ground at the bar or
/// above had coarse ground under the bar at all (the largest shortfall was 0);
/// 16 blocks is room to spare on that.
const COARSE_QUAD: i32 = 2048;
pub const COARSE_MARGIN: i32 = 16;

/// **The climate is asked before the fine ground too** (#361 decision 5): a
/// land point is a candidate only where it is temperate at the ground it
/// stands on, and the walk across a desert or an ice field to the nearest
/// temperate land must not make a level-3 region for every land point on the
/// way. So a point is asked about on the fine ground only if it could be
/// temperate at a height within `TEMPERATE_MARGIN` blocks of its coarse
/// ground (`Climate::is_temperate_between`, exact for that range); the fine
/// ground then decides. **Measured, not derived**: over 17 seeds and 206,000
/// land points 256 apart out to 16 km, the fine ground stood between 200
/// blocks under and 305 over the coarse one (p99.9: 205 over); 512 is room to
/// spare. A margin too small would only pass over a temperate point the fine
/// ground would have taken, never let a cold or hot one in: the fine ground
/// is asked before anything is chosen.
pub const TEMPERATE_MARGIN: i32 = 512;

/// Blocks above the surface that must be free of solids for a start to count as open:
/// the tallest tree and then some.
const CLEARANCE: i32 = 32;
/// The warmest midwinter a start may have, and the warmest and coldest midsummer,
/// centi-°C. The first is the design's (§12); **the others are chosen, not derived**.
pub const MIDWINTER_MOST: i32 = 100;
pub const MIDSUMMER_MOST: i32 = 2600;
pub const MIDSUMMER_LEAST: i32 = 1400;
/// The most the ground round a place may rise and fall (within [`ROUND`] blocks) for it
/// to be level enough to set out from. **Chosen, not derived.**
const RELIEF_MOST: i32 = 90;
const ROUND: i32 = 128;
/// How far from a place the standing spot may be, on the nodes of the map.
const HILL: i32 = 128;
/// The most the ground may differ from the spot's, in blocks, this many blocks off in
/// each of eight directions: nowhere a cliff to fall off or a wall to run into.
const LEVEL: [(i32, i32); 3] = [(4, 2), (8, 4), (24, 10)];
/// No trunk of the wood within this of where a player stands: in the open.
pub const CLEARING: i32 = 6;
/// A tree, and water, within this: a minute's walk at 4.3 blocks a second, about.
pub const TREE_REACH: i32 = 240;
pub const WATER_REACH: i32 = 260;
/// ... and the second step, two minutes' walk, where no start is found with water in the
/// first: a start is always near water (`PROPOSAL_CLIMATE.md` §2.2).
pub const WATER_FARTHEST: i32 = 520;
/// How far apart the columns asked for water are.
const WATER_STEP: i32 = 16;
/// How far the spot may be searched round the column the map names.
const SPOT_REACH: i32 = 48;

/// The lands a player is not set down in.
const NOT_IN: [&str; 2] = ["cubara:desert", "cubara:swamp"];
/// A land with at most this share of trees (per-mille) is open land, one with at least
/// the other stands closed overhead.
const OPEN_SHARE: u32 = 250;
const CLOSED_SHARE: u32 = 600;

/// The sixteen ways a player may look, from `-z` turning to `+x`: the steps of a unit
/// of 256 along `x` and `z`.
const WAYS: [[i32; 2]; 16] = [
    [0, -256],
    [98, -237],
    [181, -181],
    [237, -98],
    [256, 0],
    [237, 98],
    [181, 181],
    [98, 237],
    [0, 256],
    [-98, 237],
    [-181, 181],
    [-237, 98],
    [-256, 0],
    [-237, -98],
    [-181, -181],
    [-98, -237],
];
/// How far along a way the view is read, in blocks.
const SAMPLES: [i32; 11] = [24, 48, 80, 128, 192, 256, 384, 512, 768, 1024, 1536];
/// The samples at which the land itself is asked too, to see a border.
const LAND_AT: [usize; 2] = [4, 7];
/// The nodes of map level 3 are read this far; farther off the coarser map, which is
/// made already, so that the search makes few regions of its own.
const NEAR: i32 = 512;
/// The quad of that coarser map.
const FAR_QUAD: i32 = 512;
/// By how much the fine ground is taken to differ from that of the coarser map at most,
/// in blocks, where the seasons are asked before the fine map is read. **Chosen, not
/// derived**: a margin too small only passes over a place.
const SEASON_MARGIN: i32 = 128;

/// Where a new player begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    /// The column, and the `y` of its surface block.
    pub at: [i32; 2],
    pub surface: i32,
    /// Where they look: toward the best view, a little down.
    pub yaw: Angle,
    pub pitch: Angle,
}

/// What a start is held to beyond its column, as [`check`] finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Near {
    /// The nearest trunk and the nearest water column, in blocks along the longer axis,
    /// if within reach.
    pub tree: Option<i32>,
    pub water: Option<i32>,
}

/// The place of a standing spot, before its blocks are asked.
#[derive(Clone, Copy)]
struct Place {
    spot: [i32; 2],
    score: i32,
}

/// **What kind of start a world wants**, drawn from its seed, so that worlds do not all
/// open on one land: open grassland, the edge between grassland and forest, or a clearing
/// in the forest. Under the climate of a start no other land holds more than its rim.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Grass,
    Edge,
    Forest,
}

impl Kind {
    fn of(seed: u64) -> Self {
        match (seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) % 10 {
            0..=3 => Self::Grass,
            4..=6 => Self::Edge,
            _ => Self::Forest,
        }
    }

    /// The score of standing in a land with this share of trees.
    fn stands(self, share: u32) -> i32 {
        let closed = share >= CLOSED_SHARE;
        match self {
            Self::Grass | Self::Edge if closed => -90,
            Self::Grass | Self::Edge if share <= OPEN_SHARE => 70,
            Self::Forest if share > OPEN_SHARE => 70,
            _ => 0,
        }
    }

    fn held_by(self, share: u32, border: bool) -> bool {
        match self {
            Self::Grass => share <= OPEN_SHARE,
            Self::Edge => share <= OPEN_SHARE && border,
            Self::Forest => share > OPEN_SHARE,
        }
    }
}

struct Lands<'a> {
    registry: &'a BiomeRegistry,
}

impl Lands<'_> {
    fn name_at(&self, world: &World, [x, z]: [i32; 2]) -> Option<(&str, u32)> {
        let id = world.worldgen().biome_at(x, z)?;
        let land = &self.registry.all()[usize::from(id.0)];
        Some((land.name.as_str(), land.trees.share))
    }
}

/// Whether the column `(x, z)` may be temperate land, asked without the fine ground: the
/// climate's noise, the coarse ground, then the climate at any height near that.
pub fn may_be_temperate_land(world: &World, x: i32, z: i32) -> Option<Climate> {
    let maps = world.maps();
    if !crate::climate::may_be_temperate_above_sea(maps.climate_rules(), maps.seed(), x, z) {
        return None;
    }
    let coarse = coarse_ground(world, x, z);
    if coarse < SEA_LEVEL + ABOVE_SEA - COARSE_MARGIN {
        return None;
    }
    let climate = crate::climate::climate(maps, x, z);
    let (low, high) = (coarse - TEMPERATE_MARGIN, coarse + TEMPERATE_MARGIN);
    climate.is_temperate_between(low, high).then_some(climate)
}

/// The coarse ground at `(x, z)`, in blocks: what a search reads before the fine ground.
pub fn coarse_ground(world: &World, x: i32, z: i32) -> i32 {
    SEA_LEVEL + world.maps().ground_lod(x, z, COARSE_QUAD).div_euclid(256)
}

/// Whether a start may be had at this climate, standing at `y`: temperate, a winter at
/// midwinter and a pleasant summer.
pub fn season_fits(climate: &Climate, y: i32) -> bool {
    let t = climate.t_at(y);
    climate.is_temperate(y)
        && t - climate.amp <= MIDWINTER_MOST
        && (MIDSUMMER_LEAST..=MIDSUMMER_MOST).contains(&(t + climate.amp))
}

/// The score of looking one way from `eye` (1/256 block above the sea) over `from`:
/// what is seen of water, of high ground far off, of another land, and how far.
fn way_score(
    world: &World,
    lands: &Lands,
    view: &View,
    from: [i32; 2],
    eye: i32,
    here: Option<&str>,
    way: [i32; 2],
) -> i32 {
    // The steepest slope seen so far, as a rise over a run: what is under it is hidden.
    let (mut rise, mut run) = (-4i64, 1i64);
    let (mut water, mut peaks, mut border, mut wall) = (0, 0, false, 0);
    let mut farthest = 0;
    let spot = eye - EYE;
    for (k, &d) in SAMPLES.iter().enumerate() {
        let at = [from[0] + way[0] * d / 256, from[1] + way[1] * d / 256];
        let ground = if d <= NEAR {
            view.ground(at[0], at[1])
        } else {
            world.maps().ground_lod(at[0], at[1], FAR_QUAD)
        };
        if d <= 80 && ground > eye + 4 * 256 {
            wall += 1;
        }
        let surface = i64::from(ground.max(0) - eye);
        if surface * run <= rise * i64::from(d) {
            continue;
        }
        (rise, run) = (surface, i64::from(d));
        farthest = k as i32 + 1;
        // Water at one's feet is no view; water one looks out over is.
        if ground < 0 && d >= 80 {
            water += 1;
        }
        if d >= 256 && ground - spot > 60 * 256 {
            peaks += 1;
        }
        if LAND_AT.contains(&k) {
            let there = lands.name_at(world, at).map(|(name, _)| name);
            border |= there.is_some() && there != here;
        }
    }
    let overlook = view.ground(from[0] + way[0] / 2, from[1] + way[1] / 2) < spot - 6 * 256;
    // The horizon higher than about ten degrees leaves no sky over it.
    let walled = rise * 100 > run * 18 * 256;
    farthest * 3
        + water.min(3) * 14
        + peaks.min(3) * 10
        + if border { 14 } else { 0 }
        + if overlook { 10 } else { 0 }
        - wall * 30
        - if walled { 40 } else { 0 }
}

/// The eye over the ground it stands on: two blocks, about.
const EYE: i32 = 2 * 256;

/// The score of each way to look from `from`, standing at `ground`: each with half of the
/// two beside it, for a player sees wider than one way.
fn way_scores(world: &World, lands: &Lands, view: &View, from: [i32; 2], ground: i32) -> [i32; 16] {
    let here = lands.name_at(world, from).map(|(name, _)| name);
    let eye = ground + EYE;
    let scores = WAYS.map(|way| way_score(world, lands, view, from, eye, here, way));
    std::array::from_fn(|k| 2 * scores[k] + scores[(k + 15) % 16] + scores[(k + 1) % 16])
}

/// The place `(x, z)` of the rings scored, if it passes the rules that need no block.
fn place(
    world: &World,
    lands: &Lands,
    kind: Kind,
    spent: &mut Spent,
    [x, z]: [i32; 2],
) -> Option<Place> {
    let climate = may_be_temperate_land(world, x, z)?;
    let maps = world.maps();
    // The seasons at any height near that of the coarser map, before a region of the
    // fine map is made: most places a long walk crosses have no winter.
    let about = SEA_LEVEL + maps.ground_lod(x, z, FAR_QUAD).div_euclid(256);
    let (low, high) = (about - SEASON_MARGIN, about + SEASON_MARGIN);
    if climate.t_at(high) - climate.amp > MIDWINTER_MOST
        || climate.t_at(low) + climate.amp < MIDSUMMER_LEAST
        || !climate.is_temperate_between(low, high)
    {
        return None;
    }
    let reach = NEAR + HILL + 64;
    for [i, j] in [[-1, -1], [1, -1], [-1, 1], [1, 1]] {
        let corner = [x + i * reach, z + j * reach].map(|v| v.div_euclid(REGION));
        spent.regions.insert((corner[0], corner[1]));
    }
    let (own, low, high) = maps.nodes_round(x, z, ROUND);
    let blocks = SEA_LEVEL + own.div_euclid(256);
    let relief = (high - low).div_euclid(256);
    if blocks < SEA_LEVEL + ABOVE_SEA || relief > RELIEF_MOST || !season_fits(&climate, blocks) {
        return None;
    }
    let (name, share) = lands.name_at(world, [x, z])?;
    if NOT_IN.contains(&name) {
        return None;
    }
    let view = maps.view(3, [x - reach, z - reach], [x + reach, z + reach]);
    // The highest ground near that is level: a view from a little higher up. The nearest
    // and then the first of the highest.
    let mut spot = ([x, z], view.ground(x, z), 0);
    for j in -HILL / 32..=HILL / 32 {
        for i in -HILL / 32..=HILL / 32 {
            let at = [x + i * 32, z + j * 32];
            let ground = view.ground(at[0], at[1]);
            let near = i.abs() + j.abs();
            if (ground, -near) <= (spot.1, -spot.2) {
                continue;
            }
            let level = [[-32, 0], [32, 0], [0, -32], [0, 32]]
                .iter()
                .all(|[dx, dz]| (view.ground(at[0] + dx, at[1] + dz) - ground).abs() <= 8 * 256);
            if level {
                spot = (at, ground, near);
            }
        }
    }
    let (spot, ground, _) = spot;
    if ground < ABOVE_SEA * 256 {
        return None;
    }
    let sight = way_scores(world, lands, &view, spot, ground)
        .into_iter()
        .max()
        .unwrap_or(0);
    let share = lands.name_at(world, spot).map_or(share, |(_, share)| share);
    Some(Place {
        spot,
        score: sight + kind.stands(share) * 4,
    })
}

/// The `y` of the surface at `(x, z)` if it is somewhere to stand: the surface block is
/// solid, no water, and nothing solid within [`CLEARANCE`] above it.
pub fn open_surface_at(world: &World, x: i32, z: i32, terrain: TerrainBlocks) -> Option<i32> {
    let column = world.column(x, z);
    let surface = column.surface;
    let solid = |y| world.is_solid_at(x, y, z, terrain);
    (column.water_top.is_none()
        && solid(surface)
        && (surface + 1..=surface + CLEARANCE).all(|y| !solid(y)))
    .then_some(surface)
}

/// Whether the ground round `(x, z)`, whose surface is `surface`, is level enough to set
/// out from in every direction, and dry at the feet.
fn level_round(world: &World, x: i32, z: i32, surface: i32) -> bool {
    LEVEL.iter().all(|&(off, most)| {
        [-1, 0, 1].iter().all(|i| {
            [-1, 0, 1].iter().all(|j| {
                let there = world.column(x + i * off, z + j * off);
                (there.surface - surface).abs() <= most
                    && there.top == there.surface
                    && (off > 8 || there.water_top.is_none())
            })
        })
    })
}

/// The nearest column of water to `(x, z)` within [`WATER_FARTHEST`], in rings; the
/// columns past [`WATER_REACH`], rarely asked, of a wider tile of their own.
fn water_within(gen: &WorldGen, x: i32, z: i32) -> Option<i32> {
    let in_ring = |gen: &WorldGen, ring: i32| {
        (-ring..=ring).any(|d| {
            [[d, -ring], [d, ring], [-ring, d], [ring, d]]
                .iter()
                .any(|[i, j]| {
                    let column = [x + i * WATER_STEP, z + j * WATER_STEP];
                    gen.ground_at(column[0], column[1]).water.is_some()
                })
        })
    };
    let (near, far) = (WATER_REACH / WATER_STEP, WATER_FARTHEST / WATER_STEP);
    (0..=near)
        .find(|&ring| in_ring(gen, ring))
        .or_else(|| {
            let wide = gen.tiled(
                [x - WATER_FARTHEST, z - WATER_FARTHEST],
                [x + WATER_FARTHEST, z + WATER_FARTHEST],
            );
            (near + 1..=far).find(|&ring| in_ring(&wide, ring))
        })
        .map(|ring| ring * WATER_STEP)
}

/// What of the rules that need blocks holds at the column `(x, z)` with the surface
/// `surface`: `None` where no player is set down at all.
pub fn check(
    world: &World,
    gen: &WorldGen,
    x: i32,
    z: i32,
    terrain: TerrainBlocks,
) -> Option<(i32, Near)> {
    let surface = open_surface_at(world, x, z, terrain)?;
    let ground = gen.surfaces()?.get(gen.surface_at(x, z));
    let climate = crate::climate::climate(world.maps(), x, z);
    if ground.rock
        || !ground.turf
        || surface < SEA_LEVEL + ABOVE_SEA
        || !season_fits(&climate, surface)
        || gen.trunk_within(x, z, CLEARING).is_some()
        || !level_round(world, x, z, surface)
    {
        return None;
    }
    Some((
        surface,
        Near {
            tree: gen.trunk_within(x, z, TREE_REACH),
            water: water_within(gen, x, z),
        },
    ))
}

/// How far ahead of a new player the ground is no higher than their feet, in blocks.
pub const CLEAR_AHEAD: i32 = 20;

/// The column `d` blocks along `way` from `at`.
fn along([x, z]: [i32; 2], [dx, dz]: [i32; 2], d: i32) -> [i32; 2] {
    [x + dx * d / 256, z + dz * d / 256]
}

/// Whether nothing stands in the face of one who looks `way`: no step of the land within
/// [`CLEAR_AHEAD`], no trunk in the line.
fn clear_ahead(gen: &WorldGen, at: [i32; 2], surface: i32, way: [i32; 2]) -> bool {
    (1..=CLEAR_AHEAD).all(|d| {
        let [x, z] = along(at, way, d);
        gen.surface_height(x, z) <= surface
    }) && [6, 11, 16].iter().all(|&d| {
        let [x, z] = along(at, way, d);
        gen.trunk_within(x, z, 2).is_none()
    })
}

/// How much water one looks out over, `way`, on the columns themselves: the rivers and
/// lakes the nodes of the map do not know.
fn water_ahead(gen: &WorldGen, at: [i32; 2], surface: i32, way: [i32; 2]) -> i32 {
    // The eye, in tenths of a block.
    let eye = i64::from(surface) * 10 + 26;
    let (mut rise, mut run) = (-40i64, 1i64);
    let mut seen = 0;
    for d in (8..=320).step_by(8) {
        let [x, z] = along(at, way, d);
        let here = gen.ground_at(x, z);
        let top = i64::from(here.water.unwrap_or(here.surface).max(here.surface)) * 10 - eye;
        if top * run <= rise * i64::from(d) {
            continue;
        }
        (rise, run) = (top, i64::from(d));
        seen += i32::from(here.water.is_some() && d >= 32);
    }
    seen
}

/// The start of a new player at `at`, whose surface is `surface`, looking the best of the
/// ways that are clear ahead; `None` where none is.
fn looking(
    world: &World,
    gen: &WorldGen,
    lands: &Lands,
    at: [i32; 2],
    surface: i32,
) -> Option<(i32, bool, Start)> {
    let clear = WAYS.map(|way| clear_ahead(gen, at, surface, way));
    if !clear.contains(&true) {
        return None;
    }
    let [x, z] = at;
    let view = world
        .maps()
        .view(3, [x - NEAR, z - NEAR], [x + NEAR, z + NEAR]);
    let scores = way_scores(world, lands, &view, at, (surface - SEA_LEVEL) * 256);
    // Four times the score of one way, as `way_scores` sums it.
    let (sight, way) = (0..WAYS.len())
        .filter(|&k| clear[k])
        .map(|k| {
            let water = water_ahead(gen, at, surface, WAYS[k]).min(4);
            (scores[k] + water * 48, k)
        })
        // The first of the best.
        .fold(
            (i32::MIN, 0),
            |best, way| {
                if way.0 > best.0 {
                    way
                } else {
                    best
                }
            },
        );
    // Whether another land is in sight that way.
    let here = lands.name_at(world, at).map(|(name, _)| name);
    let border = [64, 160, 320].iter().any(|&d| {
        let there = lands.name_at(world, along(at, WAYS[way], d));
        there.is_some_and(|(name, _)| Some(name) != here)
    });
    // Level, so the horizon lies in the middle and the sky over it; a little more down
    // where the ground falls away ahead.
    let ahead = along(at, WAYS[way], 64);
    let falls = world.surface_height(ahead[0], ahead[1]) < surface - 10;
    let down = if falls { 7 } else { 3 };
    let start = Start {
        at,
        surface,
        yaw: Angle::from_raw((way as u32).wrapping_mul(1 << 28) as i32),
        pitch: Angle::from_raw(-down * DEGREE),
    };
    Some((sight, border, start))
}

/// The column near `spot` a player is set down on, the first of the rings that passes
/// [`check`] and has a clear way to look.
fn column_near(
    world: &World,
    lands: &Lands,
    spot: [i32; 2],
    terrain: TerrainBlocks,
) -> Option<(i32, bool, Near, Start)> {
    const BY: i32 = 6;
    // Every column asked round this spot, out to the farthest water, of one tile.
    let round = SPOT_REACH + 320;
    let gen = world.worldgen().tiled(
        [spot[0] - round, spot[1] - round],
        [spot[0] + round, spot[1] + round],
    );
    for ring in 0..=SPOT_REACH / BY {
        for dz in -ring..=ring {
            for dx in -ring..=ring {
                if dx.abs().max(dz.abs()) != ring {
                    continue;
                }
                let [x, z] = [spot[0] + dx * BY, spot[1] + dz * BY];
                let Some((surface, near)) = check(world, &gen, x, z, terrain) else {
                    continue;
                };
                let found = looking(world, &gen, lands, [x, z], surface);
                if let Some((sight, border, start)) = found {
                    return Some((sight, border, near, start));
                }
            }
        }
    }
    None
}

const DEGREE: i32 = (u32::MAX / 360) as i32;

/// **Where a new player of `world` begins**, or `None` in a world without lands, and
/// where no place within [`REACH`] of the origin will do.
pub fn find(world: &World, registry: &BiomeRegistry, terrain: TerrainBlocks) -> Option<Start> {
    find_spending(world, registry, terrain, &mut Spent::default())
}

/// [`find`], saying what it cost.
pub fn find_spending(
    world: &World,
    registry: &BiomeRegistry,
    terrain: TerrainBlocks,
    spent: &mut Spent,
) -> Option<Start> {
    world.worldgen().surfaces()?;
    let lands = Lands { registry };
    let kind = Kind::of(world.seed());
    // The best that holds but is not of the world's kind, and the best that lacks trees or
    // water near, in case nothing has all.
    let mut held = Held::default();
    let mut places: Vec<Place> = Vec::with_capacity(BATCH);
    let mut batches = 0;
    let mut since = None;
    for ring in 0..=REACH / STEP {
        for lz in -ring..=ring {
            for lx in -ring..=ring {
                if lx.abs().max(lz.abs()) != ring {
                    continue;
                }
                places.extend(place(world, &lands, kind, spent, [lx * STEP, lz * STEP]));
                since = since.or((!places.is_empty()).then_some(ring));
                let waited = since.is_some_and(|first| ring > first + WAIT_RINGS);
                let over = spent.all(&held) && (!places.is_empty() || held.any());
                if places.len() < BATCH && !(waited && places.len() >= ENOUGH) && !over {
                    continue;
                }
                // The best first; a stable sort keeps the order of the rings on a tie.
                places.sort_by_key(|p| std::cmp::Reverse(p.score));
                let found = best_of(world, &lands, kind, &places, terrain, spent, &mut held);
                if found.is_some() {
                    return found;
                }
                places.clear();
                since = None;
                batches += 1;
                // At the budget's end the best there is, if there is any.
                let enough = (spent.all(&held) && held.any())
                    || (batches >= FOR_ITS_KIND && held.other.is_some())
                    || (batches >= BATCHES && held.any());
                if enough {
                    return held.best().map(|(_, start)| start);
                }
            }
        }
    }
    places.sort_by_key(|p| std::cmp::Reverse(p.score));
    let found = best_of(world, &lands, kind, &places, terrain, spent, &mut held);
    found.or(held.best().or(held.lacking).map(|(_, start)| start))
}

/// The best starts that are not all a world asks for: one that holds but is not of its
/// kind, one whose water is only within [`WATER_FARTHEST`], and one that lacks trees or
/// water altogether, the last resort: the search walks on rather than take it.
#[derive(Default)]
struct Held {
    other: Option<(i32, Start)>,
    farther: Option<(i32, Start)>,
    lacking: Option<(i32, Start)>,
}

impl Held {
    fn any(&self) -> bool {
        self.other.is_some() || self.farther.is_some()
    }

    fn best(&self) -> Option<(i32, Start)> {
        self.other.or(self.farther)
    }
}

/// The best of a batch whose blocks hold, with trees and water near, of the kind the
/// world wants.
fn best_of(
    world: &World,
    lands: &Lands,
    kind: Kind,
    places: &[Place],
    terrain: TerrainBlocks,
    spent: &mut Spent,
    held: &mut Held,
) -> Option<Start> {
    let mut best: Option<(i32, Start)> = None;
    let mut kept = 0;
    for p in places.iter().take(ASKED) {
        if spent.all(held) && (best.is_some() || held.any()) {
            break;
        }
        spent.asked += 1;
        let Some((sight, border, near, start)) = column_near(world, lands, p.spot, terrain) else {
            continue;
        };
        let share = lands.name_at(world, start.at).map_or(0, |(_, share)| share);
        let score = sight + kind.stands(share) * 4 + if border { 100 } else { 0 };
        let close = near.water.is_some_and(|d| d <= WATER_REACH);
        if near.tree.is_none() || near.water.is_none() {
            let score = score + if near.tree.is_some() { 1000 } else { 0 };
            if held.lacking.is_none_or(|(b, _)| score > b) {
                held.lacking = Some((score, start));
            }
        } else if !close {
            if held.farther.is_none_or(|(b, _)| score > b) {
                held.farther = Some((score, start));
            }
        } else if kind.held_by(share, border) {
            if best.is_none_or(|(b, _)| score > b) {
                best = Some((score, start));
            }
            kept += 1;
            if kept == ENOUGH {
                break;
            }
        } else if held.other.is_none_or(|(b, _)| score > b) {
            held.other = Some((score, start));
        }
    }
    best.map(|(_, start)| start)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cubara_voxel::{BiomeRegistry, BlockRegistry, StructureRegistry};

    use super::*;
    use crate::biome::Surfaces;
    use crate::wood::Wood;

    /// The starts of three worlds: the column, its surface, and the sixteenth of a turn
    /// and the degrees down a new player looks.
    const PIN: [(u64, [i32; 2], i32, i32, i32); 3] = [
        (1, [2944, -2432], 331, 0, 3),
        (2, [5504, 3072], 253, 10, 3),
        (7, [-6492, -2224], 582, 0, 7),
    ];

    /// **The same start on every system** (Rule 1): the rings, the scores and the look
    /// are whole numbers, and these worlds have this start on each of them.
    #[test]
    fn a_start_is_the_same_on_every_system_pinned() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let blocks = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
        let trees = StructureRegistry::load(&assets.join("structures")).expect("assets/structures");
        let lands =
            BiomeRegistry::load(&assets.join("biomes"), &blocks, &trees).expect("assets/biomes");
        let surfaces = Arc::new(Surfaces::load(&assets, &blocks).expect("surfaces"));
        let in_a_wood = StructureRegistry::load(&assets.join("structures"))
            .expect("assets/structures")
            .in_a_wood();
        let wood = Wood::of_the_lands(&blocks, &lands, &in_a_wood).expect("the trees");
        let terrain = TerrainBlocks::from_registry(&blocks).with_oak(&in_a_wood, &blocks);
        let found = PIN.map(|(seed, ..)| {
            let world = World::with_seed(seed)
                .with_biomes(surfaces.clone())
                .with_wood(wood.clone());
            let start = find(&world, &lands, terrain).expect("a start");
            let way = (start.yaw.raw() as u32 >> 28) as i32;
            (
                seed,
                start.at,
                start.surface,
                way,
                -start.pitch.raw() / DEGREE,
            )
        });
        assert_eq!(found, PIN);
    }

    /// A step of the land within [`CLEAR_AHEAD`] stands in the face of who looks that way,
    /// wherever it is: asked of the first columns with such a step to their east.
    #[test]
    fn a_step_ahead_is_not_clear() {
        let world = World::with_seed(1);
        let (gen, east) = (world.worldgen(), WAYS[4]);
        let surface = |x: i32| gen.surface_height(x, 0);
        let stepped = (0..4000)
            .filter(|&x| (1..=CLEAR_AHEAD).any(|d| surface(x + d) > surface(x)))
            .step_by(40)
            .take(5)
            .collect::<Vec<_>>();
        assert_eq!(stepped.len(), 5, "land that never rises");
        for x in stepped {
            assert!(
                !clear_ahead(gen, [x, 0], surface(x), east),
                "column {x}: a step ahead counted as clear"
            );
        }
    }
}
