//! Pictures of the rock layers in the game (`docs/ROCK_LAYERS.md` §7, PR 6): each
//! place found by a rule from the generator, on a branch of its own.
//!
//! `cubara --look-at-layers <folder> [--places cliff,canyon,...] [--time 12:00]`, and
//! `--rock layers` for one picture of a place (`--screenshot`) or for the window with a
//! test world (`--world <dir>`).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use cubara_voxel::rock::ROCKS;
use cubara_voxel::BlockId;
use cubara_world::map::maps::Maps;
use cubara_world::map::steepness::Steepness;
use cubara_world::node::NodeKey;
use cubara_world::{maps_seed, places, TerrainBlocks, World, WorldGen};

use crate::screenshot::{shoot, View};

/// Whether the command line asks for the layers.
pub fn asked_for(args: &[String]) -> Result<bool, String> {
    let Some(i) = args.iter().position(|a| a == "--rock") else {
        return Ok(false);
    };
    match args.get(i + 1).map(String::as_str) {
        Some("layers") => Ok(true),
        _ => Err("--rock takes one word: --rock layers".into()),
    }
}

/// An unedited world of the game's own seed, with the layers and the caves along the
/// cracks, or without.
pub fn world(layers: bool, cracks: bool) -> World {
    let seed = World::new().seed();
    let maps = if layers {
        Maps::with_layers(maps_seed(seed))
    } else {
        Maps::for_the_game(maps_seed(seed))
    };
    let maps = if cracks { maps.with_cracks() } else { maps };
    World::with_maps(seed, maps)
}

/// `make(0..n)` on every core, in order.
pub fn on_all<T: Send>(n: usize, make: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let made = Mutex::new(Vec::with_capacity(n));
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..cores {
            std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn_scoped(s, || loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    let one = make(i);
                    made.lock().expect("a worker").push((i, one));
                })
                .expect("a thread");
        }
    });
    let mut made = made.into_inner().expect("a worker");
    made.sort_by_key(|(i, _)| *i);
    made.into_iter().map(|(_, one)| one).collect()
}

type V3 = [f32; 3];

fn way(a: V3, b: V3) -> V3 {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
    d.map(|v| v / l)
}

/// The directions of `w` x `h` places of the picture an eye makes that looks along
/// `look`, 16 by 9 as the game's window.
fn rays(look: V3, w: i32, h: i32) -> Vec<V3> {
    let look = glam::Vec3::from(look).normalize();
    let right = look.cross(glam::Vec3::Y).normalize();
    let up = right.cross(look);
    let half = (cubara_render::FOV_Y_DEGREES.to_radians() / 2.0).tan();
    let at = |i: i32, n: i32| (i as f32 + 0.5) / n as f32 * 2.0 - 1.0;
    let mut out = Vec::new();
    for j in 0..h {
        for i in 0..w {
            let d = look + right * (at(i, w) * half * 16.0 / 9.0) - up * (at(j, h) * half);
            out.push(d.normalize().to_array());
        }
    }
    out
}

/// The ground of a square of columns.
struct Heights {
    lo: [i32; 2],
    w: i32,
    h: Vec<i32>,
}

impl Heights {
    fn over(gen: &WorldGen, lo: [i32; 2], w: i32) -> Self {
        const PART: i32 = 128;
        let side = w.div_euclid(PART);
        assert_eq!(side * PART, w);
        let parts = on_all((side * side) as usize, |i| {
            let (px, pz) = (i as i32 % side, i as i32 / side);
            let from = [lo[0] + px * PART, lo[1] + pz * PART];
            let gen = gen.tiled(from, from.map(|v| v + PART - 1));
            let mut h = Vec::with_capacity((PART * PART) as usize);
            for z in 0..PART {
                for x in 0..PART {
                    h.push(gen.surface_height(from[0] + x, from[1] + z));
                }
            }
            h
        });
        let mut h = vec![0; (w * w) as usize];
        for (i, part) in parts.into_iter().enumerate() {
            let (px, pz) = (i as i32 % side, i as i32 / side);
            for z in 0..PART {
                let to = ((pz * PART + z) * w + px * PART) as usize;
                let from = (z * PART) as usize;
                h[to..to + PART as usize].copy_from_slice(&part[from..from + PART as usize]);
            }
        }
        Self { lo, w, h }
    }

    fn at(&self, x: i32, z: i32) -> Option<i32> {
        let (dx, dz) = (x - self.lo[0], z - self.lo[1]);
        let inside = (0..self.w).contains(&dx) && (0..self.w).contains(&dz);
        inside.then(|| self.h[(dz * self.w + dx) as usize])
    }

    fn holds(&self, [x, y, z]: [i32; 3]) -> bool {
        self.at(x, z).is_some_and(|h| y <= h)
    }

    /// The height of a player's eye that stands at a column.
    fn eye(&self, x: i32, z: i32) -> Option<V3> {
        let h = self.at(x, z)?;
        Some([x as f32 + 0.5, h as f32 + 1.0 + 1.62, z as f32 + 0.5])
    }

    /// The lowest and the highest of a column's neighbours.
    fn beside(&self, x: i32, z: i32) -> Option<[i32; 2]> {
        let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .filter_map(|(dx, dz)| self.at(x + dx, z + dz));
        beside.fold(None, |found: Option<[i32; 2]>, h| {
            Some(found.map_or([h, h], |[lo, hi]| [lo.min(h), hi.max(h)]))
        })
    }

    /// How many blocks of soil lie on a column: none where it steps 3 blocks or more to
    /// a neighbour.
    fn soil(&self, x: i32, z: i32) -> Option<i32> {
        let h = self.at(x, z)?;
        let [low, high] = self.beside(x, z)?;
        Some(if h - low >= 3 || high - h >= 3 { 0 } else { 4 })
    }

    /// Whether a block that is seen is rock.
    fn is_rock(&self, [x, y, z]: [i32; 3]) -> bool {
        self.at(x, z)
            .zip(self.soil(x, z))
            .is_some_and(|(h, soil)| h - y >= soil)
    }

    /// The rows of bare rock a column shows beside its lowest neighbour.
    fn bare(&self, x: i32, z: i32) -> Option<std::ops::RangeInclusive<i32>> {
        let h = self.at(x, z)? - self.soil(x, z)?;
        let [low, _] = self.beside(x, z)?;
        (h > low).then_some(low + 1..=h)
    }
}

/// What a picture would show: how many of its rays end on each rock and each ore.
#[derive(Default)]
struct Seen {
    rays: usize,
    rock: [usize; ROCKS.len()],
    ore: [usize; ROCKS.len()],
    ores: BTreeMap<[i32; 3], usize>,
    other: usize,
    nearest: f32,
}

impl Seen {
    fn rocks(&self) -> usize {
        let least = self.rays / 50;
        (0..ROCKS.len())
            .filter(|&k| self.rock[k] + self.ore[k] > least)
            .count()
    }

    fn bare(&self) -> usize {
        self.rock.iter().sum::<usize>() + self.ore.iter().sum::<usize>()
    }

    fn line(&self) -> String {
        let mut parts = Vec::new();
        for (k, rock) in ROCKS.iter().enumerate() {
            let share = 100.0 * self.rock[k] as f64 / self.rays as f64;
            if self.rock[k] > 0 {
                parts.push(format!("{} {share:.1}%", rock.texture));
            }
            if self.ore[k] > 0 {
                let blocks = self.ores.values().filter(|&&o| o == k).count();
                parts.push(format!("{} x{blocks}", rock.ore.unwrap_or("?")));
            }
        }
        format!("{} rocks; {}", self.rocks(), parts.join(", "))
    }
}

struct Look<'a> {
    world: &'a World,
    blocks: TerrainBlocks,
    kinds: HashMap<BlockId, (usize, bool)>,
}

/// One picture: where from, which way, and which nodes alone.
struct Place {
    name: String,
    eye: V3,
    look: V3,
    only: Option<Vec<NodeKey>>,
    dug: Option<World>,
    note: String,
}

impl<'a> Look<'a> {
    fn new(world: &'a World, blocks: TerrainBlocks) -> Self {
        let mut kinds = HashMap::new();
        for (k, rock) in ROCKS.iter().enumerate() {
            if rock.ore.is_some() {
                kinds.insert(blocks.ore[k], (k, true));
            }
            kinds.insert(blocks.rock[k], (k, false));
        }
        Self {
            world,
            blocks,
            kinds,
        }
    }

    fn maps(&self) -> &Maps {
        self.world.maps()
    }

    fn gen(&self) -> WorldGen {
        WorldGen::with_maps(self.world.seed(), std::sync::Arc::clone(self.world.maps()))
    }

    fn kind(&self, world: &World, [x, y, z]: [i32; 3]) -> Option<(usize, bool)> {
        self.kinds
            .get(&world.block_at(x, y, z, self.blocks))
            .copied()
    }

    fn seen(
        &self,
        world: &World,
        eye: V3,
        look: V3,
        reach: f32,
        solid: impl Fn([i32; 3]) -> bool,
    ) -> Seen {
        let rays = rays(look, 64, 36);
        let mut seen = Seen {
            rays: rays.len(),
            nearest: reach,
            ..Seen::default()
        };
        for ray in rays {
            let Some(hit) = cubara_world::raycast(eye, ray, reach, &solid) else {
                continue;
            };
            seen.nearest = seen.nearest.min(hit.distance);
            match self.kind(world, hit.block) {
                Some((k, true)) => {
                    seen.ore[k] += 1;
                    seen.ores.insert(hit.block, k);
                }
                Some((k, false)) => seen.rock[k] += 1,
                None => seen.other += 1,
            }
        }
        seen
    }

    /// The best views of bare rock of `ground` from where a player can stand: the
    /// squares of 64 with the most of it, each from the place round it that shows
    /// the most. `stands` says from which heights, given the rock's own middle.
    fn bare_views(
        &self,
        ground: &Heights,
        rocks_count: bool,
        stands: impl Fn(i32, f32) -> bool + Sync,
    ) -> Vec<(V3, V3, Seen)> {
        const PART: i32 = 64;
        let side = ground.w / PART;
        let mut squares: Vec<(i64, V3)> = on_all((side * side) as usize, |i| {
            let (px, pz) = (i as i32 % side, i as i32 / side);
            let (mut area, mut sum) = (0i64, [0i64; 3]);
            for z in ground.lo[1] + pz * PART..ground.lo[1] + (pz + 1) * PART {
                for x in ground.lo[0] + px * PART..ground.lo[0] + (px + 1) * PART {
                    let Some(rows) = ground.bare(x, z) else {
                        continue;
                    };
                    let n = i64::from(rows.end() - rows.start() + 1);
                    let mid = i64::from((rows.end() + rows.start()) / 2);
                    area += n;
                    let at = [i64::from(x), mid, i64::from(z)];
                    for a in 0..3 {
                        sum[a] += n * at[a];
                    }
                }
            }
            (area, sum.map(|v| (v as f64 / area.max(1) as f64) as f32))
        });
        squares.retain(|(area, _)| *area > 0);
        squares.sort_by(|a, b| b.0.cmp(&a.0));
        log::info!(
            "bare rock in {} of {} squares of 64; the most: {:?}",
            squares.len(),
            side * side,
            &squares[..squares.len().min(4)]
        );
        squares.truncate(40);
        let mut views: Vec<(f32, V3, V3)> = on_all(squares.len(), |i| {
            let to = squares[i].1;
            let mut best = (0.0f32, [0.0; 3], [0.0; 3]);
            for turn in 0..24 {
                let (dz, dx) = (turn as f32 / 24.0 * std::f32::consts::TAU).sin_cos();
                for far in [24.0f32, 36.0, 52.0, 72.0, 100.0] {
                    let (x, z) = (to[0] + dx * far, to[2] + dz * far);
                    let Some(eye) = ground.eye(x as i32, z as i32) else {
                        continue;
                    };
                    if !stands(eye[1] as i32, to[1]) {
                        continue;
                    }
                    let look = way(eye, to);
                    let (mut bare, mut near, mut sky) = (0, 0, 0);
                    let rays = rays(look, 32, 18);
                    for &ray in &rays {
                        match cubara_world::raycast(eye, ray, 260.0, |b| ground.holds(b)) {
                            Some(hit) => {
                                bare +=
                                    usize::from(ground.is_rock(hit.block) && hit.distance > 8.0);
                                near += usize::from(hit.distance < 4.0);
                            }
                            None => sky += 1,
                        }
                    }
                    let n = rays.len();
                    if near * 5 > n * 2 || sky * 20 < n {
                        continue;
                    }
                    let score = bare as f32 / n as f32;
                    if score > best.0 {
                        best = (score, eye, look);
                    }
                }
            }
            best
        });
        views.retain(|v| v.0 > 0.0);
        views.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<(V3, V3, Seen)> = Vec::new();
        for (_, eye, look) in views.into_iter().take(16) {
            let seen = self.seen(self.world, eye, look, 260.0, |b| ground.holds(b));
            out.push((eye, look, seen));
        }
        if rocks_count {
            out.sort_by_key(|(_, _, s)| std::cmp::Reverse((s.rocks().min(6), s.bare())));
        }
        out
    }

    /// Of the ten highest places of young land within 60 km, in a range and more young
    /// than old, the one with the most bare rock round it.
    fn range(&self) -> (i32, i32) {
        let steep = self.maps().steepness();
        let near = steep.near([-64_000.0; 2], [64_000.0; 2]);
        let mut young: Vec<(i64, i32, i32)> = places::rings(1024, 58)
            .map(|(x, z)| {
                let (m, age) = steep.range_and_age(&near, f64::from(x), f64::from(z));
                let high = self.maps().ground(x, z).div_euclid(256).clamp(0, 400);
                ((m * age * f64::from(high) * 256.0) as i64, x, z)
            })
            .collect();
        young.sort_by_key(|&(score, x, z)| (std::cmp::Reverse(score), x.abs() + z.abs(), x, z));
        let mut best: Vec<(usize, i32, i32)> = Vec::new();
        for (score, x, z) in young {
            let apart = |&(_, a, b): &(usize, i32, i32)| (x - a).abs().max((z - b).abs()) > 3_000;
            if best.len() == 10 {
                break;
            }
            if score <= 0 || !best.iter().all(apart) {
                continue;
            }
            let ground = Heights::over(
                &self.gen(),
                [x, z].map(|v| v.div_euclid(128) * 128 - 512),
                1024,
            );
            let mut faces = 0;
            for (i, k) in (0..1024 * 1024).map(|c| (c % 1024, c / 1024)) {
                let bare = ground.bare(ground.lo[0] + i, ground.lo[1] + k);
                faces += bare.map_or(0, |rows| rows.count());
            }
            log::info!(
                "({x}, {z}): score {score}, {faces} faces of bare rock in 1,024 blocks square"
            );
            best.push((faces, x, z));
        }
        let &(_, x, z) = best.iter().max().expect("young land");
        (x, z)
    }

    fn cliff(&self, ground: &Heights) -> Vec<Place> {
        let views = self.bare_views(ground, false, |eye, rock| (eye as f32) < rock + 4.0);
        let mut out: Vec<Place> = Vec::new();
        for (eye, look, seen) in views {
            let apart = |p: &Place| (p.eye[0] - eye[0]).hypot(p.eye[2] - eye[2]) > 160.0;
            if out.len() < 3 && out.iter().all(apart) {
                out.push(Place {
                    name: format!("cliff-{}", out.len() + 1),
                    eye,
                    look,
                    only: None,
                    dug: None,
                    note: seen.line(),
                });
            }
        }
        out
    }

    /// The range where the far terrain draws it: from the ground, the place that shows
    /// the most bare rock beyond the voxels, and the one where the voxels' rock and the
    /// far terrain's are beside each other.
    fn far(&self, ground: &Heights) -> Vec<Place> {
        const VOXELS: f32 = 1_024.0;
        let top = (0..ground.h.len())
            .max_by_key(|&i| (ground.h[i], std::cmp::Reverse(i)))
            .expect("ground");
        let w = ground.w as usize;
        let summit = [
            (ground.lo[0] + (top % w) as i32) as f32,
            ground.h[top] as f32,
            (ground.lo[1] + (top / w) as i32) as f32,
        ];
        log::info!("the summit {summit:?}");
        const FARS: [f32; 6] = [800.0, 950.0, 1_100.0, 1_400.0, 1_900.0, 2_600.0];
        let views: Vec<Option<(V3, V3, [usize; 2])>> = on_all(48 * FARS.len(), |i| {
            let turn = (i / FARS.len()) as f32 / 48.0 * std::f32::consts::TAU;
            let (dz, dx) = turn.sin_cos();
            let far = FARS[i % FARS.len()];
            let (x, z) = (summit[0] + dx * far, summit[2] + dz * far);
            let eye = ground.eye(x as i32, z as i32)?;
            let look = way(eye, [summit[0], (eye[1] + summit[1]) / 2.0, summit[2]]);
            let (mut bare, mut near, mut sky) = ([0; 2], 0, 0);
            let rays = rays(look, 48, 27);
            for &ray in &rays {
                match cubara_world::raycast(eye, ray, 4_000.0, |b| ground.holds(b)) {
                    Some(hit) => {
                        let rock = ground.is_rock(hit.block);
                        bare[usize::from(hit.distance > VOXELS)] += usize::from(rock);
                        near += usize::from(hit.distance < 24.0);
                    }
                    None => sky += 1,
                }
            }
            let n = rays.len();
            (near * 3 < n && sky * 10 > n).then_some((eye, look, bare))
        });
        let best = |score: fn([usize; 2]) -> usize| {
            views
                .iter()
                .flatten()
                .max_by_key(|(eye, _, bare)| (score(*bare), eye.map(|v| v as i64)))
        };
        let mut out = Vec::new();
        for (name, view) in [
            ("far-range", best(|[_, beyond]| beyond)),
            ("far-join", best(|[within, beyond]| within.min(beyond))),
        ] {
            let Some(&(eye, look, bare)) = view else {
                continue;
            };
            out.push(Place {
                name: name.into(),
                eye,
                look,
                only: None,
                dug: None,
                note: format!("rays on bare rock within and beyond 1,024 blocks: {bare:?} of 1296"),
            });
        }
        out
    }

    fn canyon(&self) -> Vec<Place> {
        let maps = self.maps();
        let (plan, k) = places::rings(1, 6)
            .find_map(|(i, j)| {
                let plan = maps.canyon_cell(i64::from(i), i64::from(j))?;
                (!plan.canyons.is_empty()).then_some((plan, 0))
            })
            .expect("a canyon");
        let canyon = &plan.canyons[k];
        let middle = canyon.stretch[canyon.stretch.len() / 2];
        let lo = middle.map(|v| (v as i32).div_euclid(128) * 128 - 768);
        log::info!("canyon {:?} round {middle:?}", canyon.kind);
        let ground = Heights::over(&self.gen(), lo, 1536);
        let mut out = Vec::new();
        type Stands = fn(i32, f32) -> bool;
        let from: [(&str, Stands); 2] = [
            ("canyon-floor", |eye, rock| (eye as f32) < rock - 12.0),
            ("canyon-rim", |eye, rock| (eye as f32) > rock + 12.0),
        ];
        for (name, stands) in from {
            let views = self.bare_views(&ground, true, stands);
            if let Some((eye, look, seen)) = views.into_iter().next() {
                out.push(Place {
                    name: name.into(),
                    eye,
                    look,
                    only: None,
                    dug: None,
                    note: seen.line(),
                });
            }
        }
        out
    }

    /// Where one bed comes to the surface with the most ore in sight.
    fn outcrop(&self, ground: &Heights) -> Vec<Place> {
        const PART: i32 = 64;
        let side = ground.w / PART;
        let found = on_all((side * side) as usize, |i| {
            let (px, pz) = (i as i32 % side, i as i32 / side);
            let from = [ground.lo[0] + px * PART, ground.lo[1] + pz * PART];
            let mut gen = None;
            let (mut faces, mut ores) = ([0usize; ROCKS.len()], Vec::new());
            for z in from[1]..from[1] + PART {
                for x in from[0]..from[0] + PART {
                    let Some(rows) = ground.bare(x, z) else {
                        continue;
                    };
                    let gen =
                        gen.get_or_insert_with(|| self.gen_over(from, from.map(|v| v + PART - 1)));
                    for y in rows {
                        let block = gen.block_at(x, y, z, self.blocks);
                        let Some(&(k, ore)) = block.and_then(|b| self.kinds.get(&b)) else {
                            continue;
                        };
                        faces[k] += 1;
                        if ore {
                            ores.push(([x, y, z], k));
                        }
                    }
                }
            }
            (faces, ores)
        });
        let mut faces = [0usize; ROCKS.len()];
        let mut ores: HashMap<[i32; 3], usize> = HashMap::new();
        for (f, o) in found {
            for k in 0..ROCKS.len() {
                faces[k] += f[k];
            }
            ores.extend(o);
        }
        let all: usize = faces.iter().sum();
        let mut line = Vec::new();
        for (k, rock) in ROCKS.iter().enumerate() {
            let ore = ores.values().filter(|&&o| o == k).count();
            line.push(format!(
                "{} {:.1}% ({ore} ore)",
                rock.texture,
                100.0 * faces[k] as f64 / all.max(1) as f64
            ));
        }
        log::info!(
            "bare columns' blocks {all}, ore {} ({:.3}%): {}",
            ores.len(),
            100.0 * ores.len() as f64 / all.max(1) as f64,
            line.join(", ")
        );
        // Squares of 24 with the most ore of one kind, in more than one cluster.
        type Group = (usize, [i64; 3], std::collections::BTreeSet<[i32; 3]>);
        let mut groups: BTreeMap<([i32; 3], usize), Group> = BTreeMap::new();
        for (&at, &k) in &ores {
            for shift in [0, 12] {
                let g = groups
                    .entry((at.map(|v| (v + shift).div_euclid(24) * 2 + shift / 12), k))
                    .or_default();
                g.0 += 1;
                for a in 0..3 {
                    g.1[a] += i64::from(at[a]);
                }
                g.2.insert(at.map(|v| v.div_euclid(6)));
            }
        }
        let mut best: Vec<(usize, usize, V3)> = groups
            .into_iter()
            .filter(|(_, g)| g.2.len() >= 2)
            .map(|((_, k), g)| (g.0, k, g.1.map(|v| (v / g.0 as i64) as f32 + 0.5)))
            .collect();
        best.sort_by(|a, b| b.0.cmp(&a.0).then(a.2[0].total_cmp(&b.2[0])));
        best.truncate(60);
        log::info!("the most ore in sight: {:?}", &best[..best.len().min(6)]);
        let views = on_all(best.len(), |i| {
            let (_, k, to) = best[i];
            let mut top = (0usize, [0.0; 3], [0.0; 3]);
            for turn in 0..24 {
                let (dz, dx) = (turn as f32 / 24.0 * std::f32::consts::TAU).sin_cos();
                for far in [8.0f32, 11.0, 15.0, 20.0] {
                    let (x, z) = (to[0] + dx * far, to[2] + dz * far);
                    let Some(eye) = ground.eye(x.floor() as i32, z.floor() as i32) else {
                        continue;
                    };
                    let look = way(eye, to);
                    let (mut seen, mut near) = (std::collections::BTreeSet::new(), 0);
                    for ray in rays(look, 64, 36) {
                        let hit = cubara_world::raycast(eye, ray, 48.0, |b| ground.holds(b));
                        let Some(hit) = hit else { continue };
                        near += usize::from(hit.distance < 3.0);
                        if ores.get(&hit.block) == Some(&k) {
                            seen.insert(hit.block);
                        }
                    }
                    if near * 4 < 64 * 36 && seen.len() > top.0 {
                        top = (seen.len(), eye, look);
                    }
                }
            }
            top
        });
        let mut views: Vec<_> = views.into_iter().filter(|v| v.0 >= 4).collect();
        views.sort_by_key(|v| std::cmp::Reverse(v.0));
        let mut out: Vec<Place> = Vec::new();
        for (_, eye, look) in views {
            let apart = |p: &Place| (p.eye[0] - eye[0]).hypot(p.eye[2] - eye[2]) > 60.0;
            if out.len() < 3 && out.iter().all(apart) {
                let seen = self.seen(self.world, eye, look, 80.0, |b| ground.holds(b));
                out.push(Place {
                    name: format!("outcrop-{}", out.len() + 1),
                    eye,
                    look,
                    only: None,
                    dug: None,
                    note: seen.line(),
                });
            }
        }
        out
    }

    fn gen_over(&self, min: [i32; 2], max: [i32; 2]) -> WorldGen {
        self.gen().tiled(min, max)
    }

    /// The rows round `y` that are of one rock with the block there (its ore with it),
    /// up to `most` each way.
    fn run(&self, gen: &WorldGen, [x, y, z]: [i32; 3], most: i32) -> Option<(usize, i32, i32)> {
        let rock = |y: i32| {
            let block = gen.block_at(x, y, z, self.blocks)?;
            self.kinds.get(&block).map(|&(k, _)| k)
        };
        let k = rock(y)?;
        let (mut lo, mut hi) = (y, y);
        while y - lo < most && rock(lo - 1) == Some(k) {
            lo -= 1;
        }
        while hi - y < most && rock(hi + 1) == Some(k) {
            hi += 1;
        }
        Some((k, lo, hi))
    }

    /// A tunnel along one bed: its floor goes by the bed's middle.
    fn tunnel(&self) -> Vec<Place> {
        const LONG: i32 = 72;
        let gen = self.gen();
        let (x0, z0) = places::dry_land(&gen);
        let starts: Vec<(i32, i32)> = places::rings(48, 9).collect();
        type Path = (usize, usize, Vec<[i32; 3]>, [i32; 2]);
        let paths: Vec<Vec<Path>> = on_all(starts.len(), |i| {
            let (x, z) = (x0 + starts[i].0, z0 + starts[i].1);
            let gen = self.gen_over([x - LONG - 4, z - LONG - 4], [x + LONG + 4, z + LONG + 4]);
            let mut out = Vec::new();
            let top = gen.surface_height(x, z);
            let mut y = top - 70;
            while y > top - 150 {
                let Some((k, lo, hi)) = self.run(&gen, [x, y, z], 40) else {
                    y -= 8;
                    continue;
                };
                y = lo - 1;
                if ROCKS[k].ore.is_none() || !(4..=9).contains(&(hi - lo + 1)) {
                    continue;
                }
                for way in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
                    let mut path = Vec::new();
                    let mut at = (lo + hi) / 2;
                    for step in 0..LONG {
                        let (x, z) = (x + way[0] * step, z + way[1] * step);
                        // The bed goes on beside where it was: at its middle, or one off.
                        let next = [0, -1, 1, -2, 2].into_iter().find_map(|d| {
                            let run = self.run(&gen, [x, at + d, z], 24)?;
                            (run.0 == k).then_some(run)
                        });
                        let Some((_, lo, hi)) = next else { break };
                        if hi - lo + 1 < 3 || hi - lo + 1 > 14 {
                            break;
                        }
                        let middle = (lo + hi).div_euclid(2);
                        at += (middle - at).clamp(-1, 1);
                        path.push([x, at, z]);
                    }
                    if path.len() < LONG as usize {
                        continue;
                    }
                    // The ore that stands in its walls, floor and roof.
                    let side = [way[1], way[0]];
                    let mut ores = 0;
                    for &[x, at, z] in &path {
                        for up in -2..=3 {
                            for aside in -2..=2i32 {
                                let shell = up == -2 || up == 3 || aside.abs() == 2;
                                let [x, z] = [x + side[0] * aside, z + side[1] * aside];
                                let block = gen.block_at(x, at + up, z, self.blocks);
                                let kind = block.and_then(|b| self.kinds.get(&b));
                                ores += usize::from(shell && kind.is_some_and(|&(_, ore)| ore));
                            }
                        }
                    }
                    out.push((ores, k, path, way));
                }
            }
            out
        });
        let mut paths: Vec<Path> = paths.into_iter().flatten().collect();
        paths.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.cmp(&b.2)));
        if paths.is_empty() {
            log::error!("no bed to follow");
            return Vec::new();
        }
        let at = |share: f64| paths[((paths.len() - 1) as f64 * share) as usize].0;
        log::info!(
            "tunnels of {LONG} along one bed: {}; ore in their walls: most {}, one in ten {}, half {}, nine in ten {}",
            paths.len(),
            at(0.0),
            at(0.1),
            at(0.5),
            at(0.9)
        );
        // One of the better ones, not the best: one in ten has more.
        let mut out = Vec::new();
        for (name, share) in [("tunnel-1", 0.1), ("tunnel-2", 0.3)] {
            let (ores, k, path, way) = &paths[((paths.len() - 1) as f64 * share) as usize];
            let mut world = self.world.clone();
            let side = [way[1], way[0]];
            for &[x, at, z] in path {
                for up in -1..=2 {
                    for aside in -1..=1 {
                        let [x, z] = [x + side[0] * aside, z + side[1] * aside];
                        world.set_block(x, at + up, z, BlockId::AIR);
                    }
                }
            }
            // Where most ore stands 3 to 14 blocks ahead.
            let gen = self.gen();
            let stands = |&[x, at, z]: &[i32; 3]| {
                let mut ores = 0;
                for up in -2..=3 {
                    for aside in -2..=2i32 {
                        let shell = up == -2 || up == 3 || aside.abs() == 2;
                        let [x, z] = [x + side[0] * aside, z + side[1] * aside];
                        let block = gen.block_at(x, at + up, z, self.blocks);
                        let kind = block.and_then(|b| self.kinds.get(&b));
                        ores += usize::from(shell && kind.is_some_and(|&(_, ore)| ore));
                    }
                }
                ores
            };
            let ore: Vec<usize> = path.iter().map(stands).collect();
            let from = (2..path.len() - 24)
                .max_by_key(|&i| (ore[i + 3..=i + 14].iter().sum::<usize>(), path.len() - i))
                .expect("a long path");
            let [a, b] = [path[from], path[from + 22]];
            let eye = [
                a[0] as f32 + 0.5,
                a[1] as f32 - 1.0 + 1.62,
                a[2] as f32 + 0.5,
            ];
            let to = [b[0] as f32 + 0.5, b[1] as f32 + 0.6, b[2] as f32 + 0.5];
            let look = crate::look::way(eye, to);
            let solid = |b: [i32; 3]| world.is_solid_at(b[0], b[1], b[2], self.blocks);
            let seen = self.seen(&world, eye, look, 80.0, solid);
            let note = format!(
                "along {} for {LONG} blocks, {ores} ore in its walls; {}",
                ROCKS[*k].texture,
                seen.line()
            );
            out.push(Place {
                name: name.into(),
                eye,
                look,
                only: Some(nodes_round(eye, 6)),
                dug: Some(world),
                note,
            });
        }
        out
    }

    /// A shaft of 200 blocks, cut open: what lies before it is left away.
    fn shaft(&self) -> Vec<Place> {
        const DEEP: i32 = 200;
        const WIDE: i32 = 112;
        let gen = self.gen();
        let (x0, z0) = places::dry_land(&gen);
        // On a cut that is the side of a node of every level.
        let (x0, z0) = (x0.div_euclid(128) * 128 + 64, z0.div_euclid(128) * 128);
        let found = places::rings(128, 12)
            .map(|(dx, dz)| (x0 + dx, z0 + dz))
            .filter(|&(x, z)| places::is_inland(&gen, x, z, 20))
            .take(48)
            .collect::<Vec<_>>();
        let met = on_all(found.len(), |i| {
            let (x, z) = found[i];
            let gen = self.gen();
            let top = gen.surface_height(x, z);
            let (mut rocks, mut ores, mut hollow) = ([0; ROCKS.len()], 0, 0);
            for y in top - DEEP..top - 4 {
                for dx in [-1, 2] {
                    let block = gen.block_at(x + dx, y, z, self.blocks);
                    match block.and_then(|b| self.kinds.get(&b).copied()) {
                        Some((k, ore)) => {
                            rocks[k] += 1;
                            ores += usize::from(ore);
                        }
                        None => hollow += 1,
                    }
                }
            }
            (rocks.iter().filter(|&&n| n > 0).count(), ores, hollow)
        });
        log::info!("shafts of {DEEP}: rocks, ore and holes met: {met:?}");
        let i = (0..found.len())
            .find(|&i| met[i].0 >= 7 && met[i].1 >= 4 && met[i].2 == 0)
            .or_else(|| (0..found.len()).max_by_key(|&i| (met[i].2 == 0, met[i].0, met[i].1)))
            .expect("a place for a shaft");
        let (x, z) = found[i];
        let top = gen.surface_height(x, z);
        let mut world = self.world.clone();
        for y in top - DEEP..=top + 40 {
            for dx in -WIDE..=WIDE {
                world.set_block(x + dx, y, z - 1, BlockId::AIR);
            }
            for dx in 0..2 {
                for dz in 0..2 {
                    world.set_block(x + dx, y, z + dz, BlockId::AIR);
                }
            }
        }
        let chunk = |v: i32| v.div_euclid(16);
        let mut only = Vec::new();
        for cx in chunk(x - WIDE + 16)..chunk(x + WIDE - 16) {
            for cy in chunk(top - DEEP) + 1..=chunk(top + 60) {
                for cz in chunk(z)..chunk(z) + 5 {
                    only.push(NodeKey::new(0, [cx, cy, cz]));
                }
            }
        }
        let eye = [
            x as f32 + 1.0,
            (top - DEEP / 2 + 12) as f32,
            z as f32 - 176.0,
        ];
        vec![Place {
            name: "shaft-cut-open".into(),
            eye,
            look: [0.0, 0.0, 1.0],
            only: Some(only),
            dug: Some(world),
            note: format!(
                "{DEEP} deep at ({x}, {z}), ground {top}: {} rocks and {} blocks of ore in two of its walls",
                met[i].0, met[i].1
            ),
        }]
    }

    /// A cave through several layers.
    fn cave(&self) -> Vec<Place> {
        let gen = self.gen();
        let (x, z) = places::dry_land(&gen);
        let top = gen.surface_height(x, z);
        let eyes = places::cave_eyes(
            &gen,
            [x - 600, top - 180, z - 600],
            [x + 600, top - 20, z + 600],
        );
        let step = (eyes.len() / 900).max(1);
        let eyes: Vec<_> = eyes.into_iter().step_by(step).collect();
        let seen = on_all(eyes.len(), |i| {
            let (kind, eye, look) = eyes[i];
            let (eye, look) = (eye.map(|v| v as f32), look.map(|v| v as f32));
            let look = way([0.0; 3], look);
            let solid = |b: [i32; 3]| self.world.is_solid_at(b[0], b[1], b[2], self.blocks);
            if solid(eye.map(|v| v.floor() as i32)) {
                return None;
            }
            let mut seen = Seen {
                nearest: 64.0,
                ..Seen::default()
            };
            let mut far = 0;
            for ray in rays(look, 24, 14) {
                seen.rays += 1;
                let Some(hit) = cubara_world::raycast(eye, ray, 64.0, solid) else {
                    continue;
                };
                far += usize::from(hit.distance > 14.0);
                seen.nearest = seen.nearest.min(hit.distance);
                match self.kind(self.world, hit.block) {
                    Some((k, ore)) => {
                        seen.rock[k] += 1;
                        if ore {
                            seen.ore[k] += 1;
                            seen.ores.insert(hit.block, k);
                        }
                    }
                    None => seen.other += 1,
                }
            }
            Some((kind, eye, look, seen, far))
        });
        let seen: Vec<_> = seen.into_iter().flatten().collect();
        for kind in ["passage", "room", "hall"] {
            let mut rocks: Vec<usize> = seen
                .iter()
                .filter(|s| s.0 == kind)
                .map(|s| s.3.rocks())
                .collect();
            rocks.sort_unstable();
            if !rocks.is_empty() {
                let at = |share: f64| rocks[((rocks.len() - 1) as f64 * share) as usize];
                log::info!(
                    "{}: {kind}s looked into; rocks in view: one in ten {}, half {}, nine in ten {}, most {}",
                    rocks.len(),
                    at(0.1),
                    at(0.5),
                    at(0.9),
                    at(1.0)
                );
            }
        }
        let mut out = Vec::new();
        for (name, kinds) in [
            ("cave-passage", &["passage"][..]),
            ("cave-hall", &["room", "hall"][..]),
        ] {
            let best = seen
                .iter()
                .filter(|s| kinds.contains(&s.0) && s.4 * 5 > s.3.rays)
                .max_by_key(|s| (s.3.rocks(), s.3.ores.len().min(12), s.4));
            if let Some((_, eye, look, ..)) = best {
                let solid = |b: [i32; 3]| self.world.is_solid_at(b[0], b[1], b[2], self.blocks);
                let seen = self.seen(self.world, *eye, *look, 64.0, solid);
                out.push(Place {
                    name: name.into(),
                    eye: *eye,
                    look: *look,
                    only: Some(nodes_round(*eye, 6)),
                    dug: None,
                    note: seen.line(),
                });
            }
        }
        out
    }
}

/// The nodes of level 0 up to `reach` chunks round an eye.
fn nodes_round(eye: V3, reach: i32) -> Vec<NodeKey> {
    let c = eye.map(|v| (v as i32).div_euclid(16));
    let r = -reach..=reach;
    let mut out = Vec::new();
    for dx in r.clone() {
        for dy in r.clone() {
            for dz in r.clone() {
                out.push(NodeKey::new(0, [c[0] + dx, c[1] + dy, c[2] + dz]));
            }
        }
    }
    out
}

pub fn run(
    folder: &Path,
    places: Option<&str>,
    paths: &crate::paths::SavePaths,
    hour: Option<crate::day::Moment>,
) {
    std::fs::create_dir_all(folder).expect("the folder");
    let world = world(true, true);
    let registry = cubara_render::load_registry();
    let blocks = TerrainBlocks::from_registry(&registry)
        .with_oak(&crate::game::load_structure_registry(), &registry);
    let look = Look::new(&world, blocks);
    let wants = |name: &str| places.is_none_or(|p| p.split(',').any(|w| w == name));
    let mut found = Vec::new();
    if wants("cliff") || wants("outcrop") || wants("far") {
        let (x, z) = look.range();
        log::info!("a young range at ({x}, {z})");
        let lo = [x, z].map(|v| v.div_euclid(128) * 128 - 1536);
        let ground = Heights::over(&look.gen(), lo, 3072);
        if wants("cliff") {
            found.extend(look.cliff(&ground));
        }
        if wants("outcrop") {
            found.extend(look.outcrop(&ground));
        }
        if wants("far") {
            let lo = [x, z].map(|v| v.div_euclid(128) * 128 - 3072);
            found.extend(look.far(&Heights::over(&look.gen(), lo, 6144)));
        }
    }
    type Finder<'a> = fn(&Look<'a>) -> Vec<Place>;
    let finders: [(&str, Finder); 4] = [
        ("canyon", Look::canyon),
        ("tunnel", Look::tunnel),
        ("shaft", Look::shaft),
        ("cave", Look::cave),
    ];
    for (name, find) in finders {
        if wants(name) {
            found.extend(find(&look));
        }
    }
    let mut notes = String::new();
    // A run on GitHub keeps no file when its hour is over: rather a picture less.
    let minutes = std::env::var("LOOK_MINUTES").ok();
    let minutes = minutes
        .and_then(|m| m.parse().ok())
        .unwrap_or(u64::MAX / 60);
    let started = std::time::Instant::now();
    for place in found {
        if started.elapsed().as_secs() > minutes * 60 {
            log::warn!("{}: no time left for it", place.name);
            continue;
        }
        let line = format!(
            "{}: --eye {},{},{} --look {:.4},{:.4},{:.4} | {}",
            place.name,
            place.eye[0],
            place.eye[1],
            place.eye[2],
            place.look[0],
            place.look[1],
            place.look[2],
            place.note
        );
        log::info!("{line}");
        notes += &line;
        notes.push('\n');
        let list = format!("places-{}.txt", places.unwrap_or("all"));
        std::fs::write(folder.join(list), &notes).expect("the places");
        let view = View {
            eye: place.eye,
            look: place.look,
            radius: crate::streaming::render_radius_chunks(),
            size: (1600, 900),
            far_quad_scale: crate::far_streaming::FAR_QUAD_SCALE,
            far_trees: true,
            palette: cubara_render::materials::Palette::default(),
            water_look: cubara_voxel::WaterLook::GAME,
        };
        let file = folder.join(format!("{}.png", place.name));
        shoot(
            &file.to_string_lossy(),
            Some(view),
            None,
            paths,
            hour,
            place.dug.as_ref().unwrap_or(&world),
            place.only,
        );
    }
}
