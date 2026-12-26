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
use super::{TerrainBlocks, SEA_LEVEL};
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
/// How far apart the columns asked for water are.
const WATER_STEP: i32 = 8;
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
const FAR: i32 = 1536;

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
        let ground = view.ground(at[0], at[1]);
        if d <= 80 && ground > eye + 4 * 256 {
            wall += 1;
        }
        let surface = i64::from(ground.max(0) - eye);
        if surface * run <= rise * i64::from(d) {
            continue;
        }
        (rise, run) = (surface, i64::from(d));
        farthest = k as i32 + 1;
        if ground < 0 {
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
    farthest * 3
        + water.min(3) * 14
        + peaks.min(3) * 10
        + if border { 14 } else { 0 }
        + if overlook { 10 } else { 0 }
        - wall * 30
}

/// The eye over the ground it stands on: two blocks, about.
const EYE: i32 = 2 * 256;

/// The best way to look from `from`, standing at `ground`, and its score: each way with
/// half of the two beside it, for a player sees wider than one way.
fn best_way(
    world: &World,
    lands: &Lands,
    view: &View,
    from: [i32; 2],
    ground: i32,
) -> (i32, usize) {
    let here = lands.name_at(world, from).map(|(name, _)| name);
    let eye = ground + EYE;
    let scores = WAYS.map(|way| way_score(world, lands, view, from, eye, here, way));
    (0..WAYS.len())
        .map(|k| {
            let beside = scores[(k + 15) % 16] + scores[(k + 1) % 16];
            (2 * scores[k] + beside, k)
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
        )
}

/// The place `(x, z)` of the rings scored, if it passes the rules that need no block.
fn place(world: &World, lands: &Lands, x: i32, z: i32) -> Option<Place> {
    let climate = may_be_temperate_land(world, x, z)?;
    let maps = world.maps();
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
    let reach = FAR + HILL + 64;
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
    let (sight, _) = best_way(world, lands, &view, spot, ground);
    let open = match share {
        0..=OPEN_SHARE => 40,
        _ if share >= CLOSED_SHARE => -60,
        _ => 0,
    };
    Some(Place {
        spot,
        score: sight + open,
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

/// The nearest column of water to `(x, z)` within [`WATER_REACH`], in rings.
fn water_within(world: &World, x: i32, z: i32) -> Option<i32> {
    let gen = world.worldgen();
    let rings = WATER_REACH / WATER_STEP;
    (0..=rings)
        .find(|&ring| {
            (-ring..=ring).any(|d| {
                [[d, -ring], [d, ring], [-ring, d], [ring, d]]
                    .iter()
                    .any(|[i, j]| {
                        let column = [x + i * WATER_STEP, z + j * WATER_STEP];
                        gen.ground_at(column[0], column[1]).water.is_some()
                    })
            })
        })
        .map(|ring| ring * WATER_STEP)
}

/// What of the rules that need blocks holds at the column `(x, z)` with the surface
/// `surface`: `None` where no player is set down at all.
pub fn check(world: &World, x: i32, z: i32, terrain: TerrainBlocks) -> Option<(i32, Near)> {
    let surface = open_surface_at(world, x, z, terrain)?;
    let gen = world.worldgen();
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
            water: water_within(world, x, z),
        },
    ))
}

/// The column near `spot` a player is set down on, the first of the rings that passes
/// [`check`].
fn column_near(
    world: &World,
    spot: [i32; 2],
    terrain: TerrainBlocks,
) -> Option<([i32; 2], i32, Near)> {
    const BY: i32 = 6;
    for ring in 0..=SPOT_REACH / BY {
        for dz in -ring..=ring {
            for dx in -ring..=ring {
                if dx.abs().max(dz.abs()) != ring {
                    continue;
                }
                let [x, z] = [spot[0] + dx * BY, spot[1] + dz * BY];
                if let Some((surface, near)) = check(world, x, z, terrain) {
                    return Some(([x, z], surface, near));
                }
            }
        }
    }
    None
}

/// The start of a new player looking from `at`, whose surface is `surface`.
fn looking(world: &World, lands: &Lands, at: [i32; 2], surface: i32) -> (i32, Start) {
    let [x, z] = at;
    let view = world.maps().view(3, [x - FAR, z - FAR], [x + FAR, z + FAR]);
    let (sight, way) = best_way(world, lands, &view, at, (surface - SEA_LEVEL) * 256);
    // Sixteen ways to the turn; down by six degrees, or by twelve where the ground falls
    // away ahead.
    let ahead = [x + WAYS[way][0] / 4, z + WAYS[way][1] / 4];
    let falls = world.surface_height(ahead[0], ahead[1]) < surface - 10;
    let down = if falls { 12 } else { 6 };
    let start = Start {
        at,
        surface,
        yaw: Angle::from_raw((way as u32).wrapping_mul(1 << 28) as i32),
        pitch: Angle::from_raw(-down * DEGREE),
    };
    (sight, start)
}

const DEGREE: i32 = (u32::MAX / 360) as i32;

/// **Where a new player of `world` begins**, or `None` in a world without lands, and
/// where no place within [`REACH`] of the origin will do.
pub fn find(world: &World, registry: &BiomeRegistry, terrain: TerrainBlocks) -> Option<Start> {
    world.worldgen().surfaces()?;
    let lands = Lands { registry };
    // The best that lacks only trees or water near, in case nothing has both.
    let mut lacking: Option<(i32, Start)> = None;
    let mut places: Vec<Place> = Vec::with_capacity(BATCH);
    let mut batches = 0;
    for ring in 0..=REACH / STEP {
        for lz in -ring..=ring {
            for lx in -ring..=ring {
                if lx.abs().max(lz.abs()) != ring {
                    continue;
                }
                places.extend(place(world, &lands, lx * STEP, lz * STEP));
                if places.len() < BATCH {
                    continue;
                }
                // The best first; a stable sort keeps the order of the rings on a tie.
                places.sort_by_key(|p| std::cmp::Reverse(p.score));
                if let Some(start) = best_of(world, &lands, &places, terrain, &mut lacking) {
                    return Some(start);
                }
                places.clear();
                batches += 1;
                if batches == BATCHES && lacking.is_some() {
                    return lacking.map(|(_, start)| start);
                }
            }
        }
    }
    places.sort_by_key(|p| std::cmp::Reverse(p.score));
    best_of(world, &lands, &places, terrain, &mut lacking).or(lacking.map(|(_, start)| start))
}

/// The best of a batch whose blocks hold, with trees and water near.
fn best_of(
    world: &World,
    lands: &Lands,
    places: &[Place],
    terrain: TerrainBlocks,
    lacking: &mut Option<(i32, Start)>,
) -> Option<Start> {
    let mut best: Option<(i32, Start)> = None;
    let mut held = 0;
    for p in places.iter().take(ASKED) {
        let Some((at, surface, near)) = column_near(world, p.spot, terrain) else {
            continue;
        };
        let (sight, start) = looking(world, lands, at, surface);
        // Its own look, and water close by counts for more the closer it is.
        let water = near.water.map_or(0, |d| 40 + (WATER_REACH - d) / 4);
        let score = p.score + sight + water;
        if near.tree.is_some() && near.water.is_some() {
            if best.is_none_or(|(b, _)| score > b) {
                best = Some((score, start));
            }
            held += 1;
            if held == ENOUGH {
                break;
            }
        } else {
            let score = score + if near.tree.is_some() { 1000 } else { 0 };
            if lacking.is_none_or(|(b, _)| score > b) {
                *lacking = Some((score, start));
            }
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
        (1, [0, 0], 0, 0, 0),
        (2, [0, 0], 0, 0, 0),
        (7, [0, 0], 0, 0, 0),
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
        let wood =
            Wood::of_the_lands(&blocks, &lands, &trees.clone().in_a_wood()).expect("the trees");
        let terrain =
            TerrainBlocks::from_registry(&blocks).with_oak(&trees.clone().in_a_wood(), &blocks);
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
}
