//! One map level over one window of nodes: the whole computation.
//!
//! The steps, in the order the prototype took them (`docs/worldgen/worldmap.rs`,
//! `World::compute`):
//!
//! 1. every node of the window at its jittered place;
//! 2. the parent's river lines seed the cells they cross ([`Seeds`]);
//! 3. the land field and the steepness at every node, and which are sea;
//! 4. one diagonal per square, so no two rivers cross;
//! 5. the cost of climbing along every edge ([`edge_costs`]);
//! 6. a first climb, to learn the area every node drains;
//! 7. on the coarsest level, the closed basins;
//! 8. a second climb, with the steepness scaled by the area (`area^-0.406`);
//! 9. the basins' rims and floors, and each node's finished record.
//!
//! A window is a pure function of the seed, the steepness, and the nodes of the
//! parent level around it; what a region is, is cut from one in `region`.

use super::basin::{pass_height, Basin};
use super::climb::{climb, ClimbGraph, PlainRise, RockRise};
use super::edges::{edge_costs, NodeFacts};
use super::gradient::{clamp01, pow_m04};
use super::hashing::{hash, hi01, lo01};
use super::lakes::{cheaper, has_a_spring, lake_radii, Lake, LakeFacts, LAKE_LIFT_REACH};
use super::lattice::{edge, quad};
use super::node::{
    flag, wet_state, MapNode, NodeGrid, DX, DZ, KEY_MASK, KEY_SHIFT, NO_DIR, NO_KEY,
};
use super::provisional::BASIN_CHANCE;
use super::river_line::LineEnv;
use super::seeds::Seeds;
use super::steepness::{winding_yardstick, Steepness, LIFTS_WITHIN};
use super::water::{make_water, WaterIn};
use super::{Window, CELL_AREA, LOWEST_FACTOR, SPACING};

/// A closed basin starts only on land at least this far inland (the land field)...
const BASIN_MIN_COAST: f64 = 0.20;
/// ...and at least this high above the sea, in 1/256 block.
const BASIN_MIN_HEIGHT: i64 = 30 * 256;

/// The climb through the rock on map levels 2 and 3 when the land has rock, the
/// plain climb otherwise.
fn climb_with_rock<S: Steepness>(
    env: &LineEnv<S>,
    level: usize,
    tilt: &[i32],
    graph: &ClimbGraph,
    factor: &[f64],
    flags: &[u8],
    seed_key: &[i64],
) -> super::climb::Climb {
    match env.steep.rock() {
        Some(stack) if level >= 2 => {
            climb(graph, &RockRise { stack, tilt }, factor, flags, seed_key)
        }
        _ => climb(graph, &PlainRise, factor, flags, seed_key),
    }
}

/// Make the nodes of `window`. `parent` holds the nodes of the level above,
/// covering the window's cells with three nodes to spare (see
/// [`parent_rect`](super::parent_rect)); it is `None` on the coarsest level.
pub fn compute_window<S: Steepness>(
    env: &LineEnv<S>,
    window: &Window,
    parent: Option<&NodeGrid>,
) -> NodeGrid {
    let lv = window.level;
    let n = window.n;
    let nn = n * n;
    let sp = SPACING[lv];
    let cell = CELL_AREA[lv];
    let (x0, z0) = (window.x0, window.z0);

    // 1, 2: positions, and what the parent's lines seed.
    let mut basins: Vec<Basin> = Vec::new();
    let mut seeds = match parent {
        Some(p) => {
            basins = p.basins.clone();
            Seeds::from_parent(env, window, p)
        }
        None => Seeds::none(env.seed, window),
    };

    // The lakes of the levels above that can touch the window (§12.18).
    let inherited: Vec<Lake> = match parent {
        Some(p) if env.lakes => p
            .lakes
            .iter()
            .filter(|l| l.reaches(x0 as f64 * sp, z0 as f64 * sp, n as f64 * sp, true))
            .copied()
            .collect(),
        _ => Vec::new(),
    };
    let (mut lake_of, mut lake_sdf) = (Vec::new(), Vec::new());
    if !inherited.is_empty() {
        lake_of = vec![0u16; nn];
        lake_sdf = vec![0f32; nn];
    }

    // 3: land and steepness.
    let (mut flags, mut coast, mut steep) = (vec![0u8; nn], vec![0f64; nn], vec![0f64; nn]);
    let mut tilt = vec![0i32; nn];
    for v in 0..nn {
        let (cc, inland) = env.land.sample(seeds.x[v], seeds.z[v]);
        coast[v] = cc;
        if (cc < 0.0 && seeds.ended[v] != 2) || seeds.ended[v] == 1 {
            flags[v] = flag::SEA | if inland { flag::INLAND } else { 0 };
            coast[v] = cc.min(-1e-9);
            if env.steep.rock().is_some() {
                // A node at sea stands in the same rock as the land beside it. The
                // plane through the nodes of a coast is fitted in the layers
                // (§12.15): with no tilt of its own a sea node reads as if the
                // coast stood as high as the land's tilt.
                tilt[v] = env
                    .steep
                    .node(env.near, lv, seeds.x[v], seeds.z[v], coast[v])
                    .1;
            }
            continue;
        }
        if seeds.key[v] != NO_KEY {
            flags[v] = flag::SEED | if seeds.ended[v] == 2 { flag::SINK } else { 0 };
        }
        (steep[v], tilt[v]) = env.steep.node(env.near, lv, seeds.x[v], seeds.z[v], cc);
        // A lake of a level above that covers this node sets its flag; the nearest
        // shore wins (§12.18).
        let mut best = 1e30;
        for (i, l) in inherited.iter().enumerate() {
            if (l.x - seeds.x[v]).abs() > 2.5 * l.r + sp
                || (l.z - seeds.z[v]).abs() > 2.5 * l.r + sp
            {
                continue;
            }
            let d = l.sdf(seeds.x[v], seeds.z[v]);
            if d < best {
                best = d;
                lake_of[v] = i as u16 + 1;
                lake_sdf[v] = d as f32;
            }
        }
        if best < 0.0 {
            flags[v] |= flag::LAKE;
        }
    }
    // A parent's line that crosses the lake stands at the lake's water level there,
    // not above it, so that the climb from it keeps every node inside at the water
    // level or lower, whatever lines cross the window. The climb takes the rest of
    // a lowered line's course down with it (§12.12), so no cell downstream of it
    // stands higher.
    for v in 0..nn {
        if flags[v] & flag::LAKE != 0 && seeds.key[v] != NO_KEY {
            let h = inherited[lake_of[v] as usize - 1].h;
            if seeds.key[v] >> KEY_SHIFT > h {
                seeds.key[v] = (h << KEY_SHIFT) | (seeds.key[v] & KEY_MASK);
            }
        }
    }

    // What carries each node: nothing, on nearly all land.
    let middle = |a: i64| (a as f64 + 0.5 * n as f64) * sp;
    let wide = (n + 2) as f64 * sp;
    let may = lv > 0
        && (wide > LIFTS_WITHIN
            || env
                .steep
                .lifts_within(env.near, middle(x0), middle(z0), wide));
    let mut lift: Vec<i32> = Vec::new();
    if may {
        let at = |v: usize| env.steep.lift(env.near, lv, seeds.x[v], seeds.z[v]);
        lift.extend((0..nn).map(|v| (at(v) * 256.0).floor() as i32));
        if lift.iter().all(|&l| l == 0) {
            lift.clear();
        }
    }

    // 4: one diagonal per square, so no two rivers cross.
    let diagonal = choose_diagonals(&seeds, &flags, n);

    // 5: what an edge costs.
    let facts = NodeFacts {
        x: &seeds.x,
        z: &seeds.z,
        flags: &flags,
        coast: &coast,
        steep: &steep,
        lake: &lake_of,
        lake_sdf: &lake_sdf,
    };
    let costs = edge_costs(env, window, &facts, &diagonal);

    // 6: the first climb, with no area yet.
    let graph = ClimbGraph {
        seed: env.seed,
        n,
        spacing: sp,
        cell_area: cell,
        x0,
        z0,
        diagonal: &diagonal,
        costs: &costs,
        lift: &lift,
        seed_dir: &seeds.dir,
        seed_area: &seeds.area,
    };
    let unit = vec![1.0; nn];
    let first = climb_with_rock(env, lv, &tilt, &graph, &unit, &flags, &seeds.key);

    // 7: closed basins start inland on the coarsest level, at a height of their own.
    let mut seed_key = seeds.key.clone();
    if lv == 0 {
        for v in 0..nn {
            if flags[v] & flag::SEA != 0
                || first.key[v] == NO_KEY
                || first.down[v] >= 8
                || coast[v] < BASIN_MIN_COAST
                || (first.key[v] >> KEY_SHIFT) < BASIN_MIN_HEIGHT
            {
                continue;
            }
            let h = hash(env.seed + 860, x0 + (v % n) as i64, z0 + (v / n) as i64);
            if lo01(h) >= BASIN_CHANCE || !env.steep.allows_basin(env.near, seeds.x[v], seeds.z[v])
            {
                continue;
            }
            // A start at 15 to 35% of the height the climb gave it, so the land
            // around it is lower than the land that would have drained away.
            seed_key[v] = (((first.key[v] >> KEY_SHIFT) as f64 * (0.15 + 0.2 * hi01(h))) as i64)
                .max(4 * 256)
                << KEY_SHIFT
                | 1;
            flags[v] |= flag::SINK;
        }
    }

    // 8: the second climb, with the steepness scaled by the area drained.
    let factor: Vec<f64> = first
        .area
        .iter()
        .map(|&a| {
            pow_m04((a as f64 / cell as f64).max(1.0))
                .max(LOWEST_FACTOR[lv])
                .min(1.0)
        })
        .collect();
    // Lakes of this level: the halves of the edges next to them cost less, and the
    // climb is made with those costs (§12.18). Off, `costs` stay as they are.
    let mut lake_radii = if env.lakes {
        lake_radii(&LakeFacts {
            seed: env.seed,
            level: lv,
            n,
            x0,
            z0,
            cell_area: cell,
            flags: &flags,
            first_down: &first.down,
            first_area: &first.area,
            steep: &steep,
            factor: &factor,
            coast: &coast,
        })
    } else {
        Vec::new()
    };
    // No lake lies on a mountain's flank: its water would be level and the flank is not.
    for (v, r) in lake_radii.iter_mut().enumerate() {
        if *r > 0.0 {
            let (x, z, out) = (seeds.x[v], seeds.z[v], LAKE_LIFT_REACH * *r);
            if env.steep.lifts_within(env.near, x, z, out) {
                *r = 0.0;
            }
        }
    }
    let lake_costs = env
        .lakes
        .then(|| cheaper(&costs, &lake_radii, n, &diagonal));
    let costs = lake_costs.as_ref().unwrap_or(&costs);
    let graph = ClimbGraph { costs, ..graph };
    let done = climb_with_rock(env, lv, &tilt, &graph, &factor, &flags, &seed_key);
    let (key, dn, ar, ord) = (&done.key, &done.down, &done.area, &done.order);

    // 9: which basin each node drains to, and its rim and floor.
    let step = |v: usize, d: u8| (v as i64 + DZ[d as usize] * n as i64 + DX[d as usize]) as usize;
    let mut basin_of = seeds.basin.clone();
    if lv == 0 {
        for v in 0..nn {
            if flags[v] & flag::SINK != 0 {
                let h = hash(env.seed + 861, x0 + (v % n) as i64, z0 + (v / n) as i64);
                basins.push(Basin::started(h | 1, key[v] >> KEY_SHIFT));
                basin_of[v] = basins.len() as u16;
            }
        }
    }
    for &v in ord {
        let v = v as usize;
        if flags[v] & (flag::SEED | flag::SINK) == 0 {
            basin_of[v] = if dn[v] < 8 {
                basin_of[step(v, dn[v])]
            } else {
                0
            };
        }
    }
    if lv == 0 && !basins.is_empty() {
        let e = &costs.edges;
        for v in 0..nn {
            if key[v] == NO_KEY || flags[v] & flag::SEA != 0 {
                continue;
            }
            if basin_of[v] > 0 {
                basins[basin_of[v] as usize - 1].include(x0 + (v % n) as i64, z0 + (v / n) as i64);
            }
            if basin_of[v] > 0 && costs.shore_cost[v].is_finite() {
                let b = &mut basins[basin_of[v] as usize - 1];
                b.rim = b.rim.min(pass_height(
                    key[v] >> KEY_SHIFT,
                    0,
                    costs.shore_cost[v] * factor[v],
                ));
            }
            for d in 0..8u8 {
                if let Some((u, kind, q)) = edge(v, d, n, &diagonal) {
                    if basin_of[u] != basin_of[v]
                        && basin_of[v] > 0
                        && e[kind][q][0].is_finite()
                        && key[u] != NO_KEY
                    {
                        let b = &mut basins[basin_of[v] as usize - 1];
                        b.rim = b.rim.min(pass_height(
                            key[v] >> KEY_SHIFT,
                            key[u] >> KEY_SHIFT,
                            (e[kind][q][0] + e[kind][q][1]) as f64 * factor[v].max(factor[u]),
                        ));
                    }
                }
            }
        }
        for b in basins.iter_mut() {
            b.set_floor();
        }
    }

    // The finished record of every node.
    let mut nodes = Vec::with_capacity(nn);
    for v in 0..nn {
        let mut nd = MapNode {
            x: seeds.x[v],
            z: seeds.z[v],
            key: key[v],
            area: ar[v],
            flags: flags[v],
            down: NO_DIR,
            basin: basin_of[v],
            amp: 1.0,
            tilt: tilt[v],
            ..Default::default()
        };
        if flags[v] & flag::SEA == 0 {
            finish_node(
                &mut nd,
                v,
                n,
                &Facts {
                    seeds: &seeds,
                    flags: &flags,
                    coast: &coast,
                    steep: &steep,
                    key,
                    dn,
                    diagonal: &diagonal,
                    costs,
                    factor: &factor,
                    land: env.land,
                    rock: env.steep.rock().filter(|_| lv >= 2).map(|s| (s, &tilt[..])),
                    lift: &lift,
                    lift_at: &|x, z| env.steep.lift(env.near, lv, x, z),
                },
                env.seed,
                window,
            );
        }
        nodes.push(nd);
    }
    let mut own_lakes: Vec<(u64, usize)> = Vec::new();
    let lakes = {
        // Those handed down, and the ones this level chose, each once by id.
        let mut all = inherited.clone();
        for (v, &r) in lake_radii.iter().enumerate() {
            let nd = &nodes[v];
            if r > 0.0 && nd.flags & flag::BAD == 0 {
                let l = ((nd.tx * nd.tx + nd.tz * nd.tz) as f64).sqrt().max(1e-6);
                let id = hash(
                    env.seed + 850 + lv as u64,
                    x0 + (v % n) as i64,
                    z0 + (v / n) as i64,
                );
                own_lakes.push((id, v));
                all.push(Lake {
                    x: nd.x,
                    z: nd.z,
                    r,
                    ux: nd.tx as f64 / l,
                    uz: nd.tz as f64 / l,
                    h: nd.key >> KEY_SHIFT,
                    id,
                    level: lv as u8,
                    dry: false,
                });
            }
        }
        all.sort_by_key(|l| l.id);
        all.dedup_by_key(|l| l.id);
        all
    };
    let mut grid = NodeGrid {
        x0,
        z0,
        w: n,
        h: n,
        nodes,
        basins,
        water: Vec::new(),
        lakes,
    };
    if let Some(we) = env.water {
        let land = |x: f64, z: f64| env.land.sample(x, z).0;
        let mut sinks = Vec::new();
        grid.water = make_water(
            env,
            &WaterIn {
                seed: env.seed,
                window,
                grid: &grid,
                order: ord,
                down: dn,
                flags: &flags,
                steep: &steep,
                seeds: &seeds,
                land: &land,
            },
            we,
            &mut sinks,
        );
        for k in &sinks {
            let b = grid.nodes[k.node].basin;
            if b > 0 {
                grid.basins[b as usize - 1].inflow = k.inflow;
                grid.basins[b as usize - 1].evap_ppm = k.evap_ppm;
            }
        }
        // A lake is dry if the river that feeds it is not wet, or less flows in than
        // the air takes off its surface (the prototype's rule, 3 r^2 / 1024 cells
        // of open water at the evaporation of sea level less 0.3).
        for &(id, v) in &own_lakes {
            let w = &grid.water[v];
            if let Some(l) = grid.lakes.iter_mut().find(|l| l.id == id) {
                let open = 3.0 * l.r * l.r / 1024.0 * (w.evap as f64 / 1000.0 - 0.3);
                l.dry = w.state != wet_state::WET || (w.q as f64) < open;
                l.dry &= !has_a_spring(l, w.wet, we.rules.springs);
            }
        }
    }
    grid
}

/// One diagonal per square. A river that leaves a node along a diagonal forces
/// that square's diagonal; any other square takes the one whose two triangles are
/// better shaped, and the one a hash prefers on a tie of shape.
#[allow(clippy::needless_range_loop)] // parallel arrays, one entry per node
fn choose_diagonals(seeds: &Seeds, flags: &[u8], n: usize) -> Vec<u8> {
    let nn = n * n;
    let mut diagonal = vec![0u8; nn];
    let mut forced = vec![NO_KEY; nn];
    for v in 0..nn {
        if flags[v] & flag::SEED == 0 || seeds.dir[v] == NO_DIR || seeds.dir[v] & 1 == 0 {
            continue;
        }
        let (q, t) = quad(v, seeds.dir[v], n);
        if seeds.key[v] < forced[q] {
            forced[q] = seeds.key[v];
            diagonal[q] = t;
        }
    }
    let (px, pz) = (&seeds.x, &seeds.z);
    for j in 0..n - 1 {
        for i in 0..n - 1 {
            let q = j * n + i;
            if forced[q] != NO_KEY {
                continue;
            }
            let (a, b, c, d) = (q, q + 1, q + n + 1, q + n);
            let side = |p: usize, r: usize, t: usize| {
                (px[r] - px[p]) * (pz[t] - pz[p]) - (pz[r] - pz[p]) * (px[t] - px[p])
            };
            // A diagonal is usable if the square (as drawn by the jittered
            // nodes) is convex along it.
            let (ok0, ok1) = (
                side(a, c, b) * side(a, c, d) < 0.0,
                side(b, d, a) * side(b, d, c) < 0.0,
            );
            let l = |p: usize, r: usize| {
                (px[p] - px[r]) * (px[p] - px[r]) + (pz[p] - pz[r]) * (pz[p] - pz[r])
            };
            diagonal[q] = if ok0 && ok1 {
                (l(a, c) > l(b, d)) as u8
            } else {
                (!ok0) as u8
            };
        }
    }
    diagonal
}

/// Everything `finish_node` reads.
struct Facts<'a> {
    seeds: &'a Seeds,
    flags: &'a [u8],
    coast: &'a [f64],
    steep: &'a [f64],
    key: &'a [i64],
    dn: &'a [u8],
    diagonal: &'a [u8],
    costs: &'a super::edges::Costs,
    factor: &'a [f64],
    land: &'a super::land::LandSampler<'a>,
    /// The rock and the tilt of every node, on map levels 2 and 3 with rock.
    rock: Option<(&'a super::rock::Stack, &'a [i32])>,
    /// How high a mountain's form carries each node, 1/256 block (empty: nothing does), and
    /// any other place, blocks.
    lift: &'a [i32],
    lift_at: &'a dyn Fn(f64, f64) -> f64,
}

/// The key halfway along the edge from node `t` (the lower end) to node `v`:
/// half the edge's cost up from `t`'s key, through the layers when there is rock,
/// at the tilt in the middle of that half. `len` is the edge's length in blocks.
fn mid_key(
    rock: Option<(&super::rock::Stack, &[i32])>,
    v: usize,
    t: usize,
    key_t: i64,
    half: i64,
    len: f32,
) -> i64 {
    match rock {
        Some((stack, tilt)) => {
            let tm = (3 * tilt[t] as i64 + tilt[v] as i64).div_euclid(4);
            let up = stack.up(tm, key_t >> KEY_SHIFT, half);
            (up << KEY_SHIFT) + (key_t & KEY_MASK) + (len as i64 >> 4)
        }
        None => key_t + (half << KEY_SHIFT) + (len as i64 >> 4),
    }
}

/// Fill in the river line's shape for a land node: where it leaves the node
/// (`mx`, `mz`), its tangent (`tx`, `tz`), how much it winds, the key halfway
/// down the edge, and whether the river ends here.
fn finish_node(nd: &mut MapNode, v: usize, n: usize, f: &Facts, seed_salt: u64, w: &Window) {
    let lv = w.level;
    let s = seed_salt;
    let (px, pz) = (&f.seeds.x, &f.seeds.z);
    let is_seed = f.flags[v] & flag::SEED != 0;
    let d = if is_seed {
        f.seeds.dir[v]
    } else {
        f.dn[v] & 127
    };
    let t = (v as i64
        + if d < 8 {
            DZ[d as usize] * n as i64 + DX[d as usize]
        } else {
            0
        }) as usize;
    if f.flags[v] & flag::SINK != 0 {
        nd.flags |= flag::END;
        nd.mid = f.key[v];
    } else if f.key[v] == NO_KEY || d >= 8 {
        nd.flags |= flag::BAD;
    } else if f.dn[v] & 128 != 0 || f.flags[t] & flag::SEA != 0 {
        // The river runs into the sea: it ends part of the way along the edge.
        let frac = if is_seed {
            f.land
                .shore_along((px[v], pz[v]), (px[t], pz[t]), f.coast[v], f.coast[t])
                .max(0.05)
        } else {
            f.costs.shore_frac[v] as f64
        };
        nd.mx = ((px[t] - px[v]) * frac) as f32;
        nd.mz = ((pz[t] - pz[v]) * frac) as f32;
        nd.tx = 2.0 * nd.mx;
        nd.tz = 2.0 * nd.mz;
        nd.flags |= flag::END;
        nd.down = d;
    } else {
        let (kind, q, hk) = match d & 3 {
            0 => (0, v.min(t), 0),
            2 => (1, v.min(t), 1),
            _ => {
                let (q, ty) = quad(v, d, n);
                (2, q, 2 + ty as usize)
            }
        };
        let h = hash(
            s + 700 + (lv * 8 + hk) as u64,
            w.x0 + (q % n) as i64,
            w.z0 + (q / n) as i64,
        );
        let (qi, qj) = (q % n, q / n);
        let first = h & 1 == 0;
        // The node across the square, which the line bends towards a little: a
        // river that follows the edge exactly looks drawn with a ruler.
        let dt = f.diagonal;
        let opp = match (hk, first) {
            (0, true) if qj + 1 < n => Some(if dt[q] == 0 { q + n + 1 } else { q + n }),
            (0, false) if qj > 0 => Some(if dt[q - n] == 0 { q - n } else { q - n + 1 }),
            (1, true) if qi + 1 < n => Some(if dt[q] == 0 { q + n + 1 } else { q + 1 }),
            (1, false) if qi > 0 => Some(if dt[q - 1] == 0 { q - 1 } else { q + n - 1 }),
            (2, true) => Some(q + 1),
            (2, false) => Some(q + n),
            (3, true) => Some(q),
            (3, false) => Some(q + n + 1),
            _ => None,
        };
        nd.tx = (px[t] - px[v]) as f32;
        nd.tz = (pz[t] - pz[v]) as f32;
        let (mx, mz) = ((px[t] + px[v]) * 0.5, (pz[t] + pz[v]) * 0.5);
        // On a mountain the river falls as its form does: it does not wind there.
        let lift = |v: usize| f.lift.get(v).map_or(0, |&l| i64::from(l));
        let form = (lift(v) - lift(t)).max(0) as f64
            / 256.0
            / ((nd.tx * nd.tx + nd.tz * nd.tz) as f64).sqrt().max(1.0);
        let flat = 1.0 - clamp01(((f.steep[v] + f.steep[t]) * 0.5 + form) / winding_yardstick(lv));
        nd.amp = if lift(v) > 0 {
            0.35 // a river down a mountain's flank runs down it, and not along it and over
        } else {
            (1.0 + 1.2 * flat) as f32
        };
        let bend = (0.17 + 0.14 * flat) * (0.35 + 0.65 * hi01(h));
        let (ox, oz) = opp.map_or((0.0, 0.0), |o| ((px[o] - mx) * bend, (pz[o] - mz) * bend));
        nd.mx = (mx + ox - px[v]) as f32;
        nd.mz = (mz + oz - pz[v]) as f32;
        nd.down = d;
        nd.mid = if is_seed {
            (((f.key[v] >> KEY_SHIFT) + (f.key[t] >> KEY_SHIFT)) >> 1 << KEY_SHIFT)
                | (((f.key[v] & KEY_MASK) + (f.key[t] & KEY_MASK)) >> 1)
        } else {
            let wgt = f.costs.edges[kind][q];
            let va = if hk == 3 { v == q + 1 } else { v == q };
            let half = ((if va { wgt[1] } else { wgt[0] }) as f64
                * f.factor[v].max(f.factor[t])
                * 256.0) as i64;
            mid_key(f.rock, v, t, f.key[t], half, wgt[2])
        };
        if !f.lift.is_empty() {
            // The middle of the edge lies on the form too, between its two ends.
            let at = (f.lift_at)(nd.x + nd.mx as f64, nd.z + nd.mz as f64);
            let at = (at * 256.0).floor() as i64;
            let (low, high) = (f.key[t] >> KEY_SHIFT, f.key[v] >> KEY_SHIFT);
            let own = (nd.mid >> KEY_SHIFT)
                + if is_seed {
                    at - (lift(v) + lift(t)) / 2
                } else {
                    at - lift(t)
                };
            nd.mid = (own.max(low).min(high) << KEY_SHIFT) | (nd.mid & KEY_MASK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Half an edge rises through the layers at the tilt in the middle of that
    /// half (nearer the lower node), and with no rock it is the plain sum.
    #[test]
    fn the_middle_of_an_edge_rises_through_the_layers_at_the_tilt_of_its_half() {
        let stack = super::super::rock::Stack::new(2000, false);
        let tilt = [400_000i32, -250_000];
        let (mut differs_from_plain, mut differs_from_far) = (0, 0);
        for k in 0..2000i64 {
            let key_t =
                (((hash(11, k, 0) % 900_000) as i64) << KEY_SHIFT) | (hash(11, k, 1) % 1000) as i64;
            let half = (hash(11, k, 2) % 60_000) as i64;
            let len = (hash(11, k, 3) % 300) as f32;
            let got = mid_key(Some((&stack, &tilt)), 0, 1, key_t, half, len);
            let tm = (3 * tilt[1] as i64 + tilt[0] as i64).div_euclid(4);
            let want = (stack.up(tm, key_t >> KEY_SHIFT, half) << KEY_SHIFT)
                + (key_t & KEY_MASK)
                + (len as i64 >> 4);
            assert_eq!(got, want);
            // The far node's tilt would be another answer.
            let far = (stack.up(tilt[0] as i64, key_t >> KEY_SHIFT, half) << KEY_SHIFT)
                + (key_t & KEY_MASK)
                + (len as i64 >> 4);
            differs_from_plain += (got != mid_key(None, 0, 1, key_t, half, len)) as i32;
            differs_from_far += (got != far) as i32;
        }
        assert!(
            differs_from_plain > 1000,
            "the layers must matter: {differs_from_plain}"
        );
        assert!(
            differs_from_far > 100,
            "the tilt of the half must matter: {differs_from_far}"
        );
    }
}
