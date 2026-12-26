//! What a player sees of the mountains, counted on the game's own land (#357,
//! `docs/MOUNTAINS.md` §8.1).
//!
//! ```bash
//! run="cargo run --release -p cubara-world --example landmarks --"
//! $run [seed] [places] [walks]  # how often a peak stands clear, how long it is in sight
//! $run summits [seed]           # each lone summit: how high, over what land, how steep
//! $run hills [seed]             # the patches of steep hills: how much of the land, how steep
//! $run views [seed]             # where to stand for a picture of either
//! ```
//!
//! From each place, at eye height, the skyline is taken every half degree out to 40
//! km. **A summit stands clear** when the skyline falls 2 degrees or more on both
//! sides of it, within 15 degrees, before anything higher; and it is a landmark when
//! it is 2 km off or more. That may be the top of a near hill, so the share that sees
//! one of the summits that stand alone is given beside it. Trees are left out, and so
//! is the haze (at 20 km half of what lies along the ground, a third of a high summit).

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use cubara_world::map::maps::Maps;
use cubara_world::map::steepness::Steepness;
use cubara_world::map::summits::{hills_weight, Summit, CELL};
use cubara_world::WorldGen;

const BEARINGS: usize = 720;
const REACH: f64 = 40_000.0;
/// From here on the skyline is read from the map level a far quad of 512 reads ([`Far`]).
const COARSE_FROM: f64 = 4_000.0;
const STEP: f64 = 1.02;
/// What the walks count, degrees; the table starts at half of it.
const CLEAR: f64 = 2.0;
const BESIDE: usize = 30;

/// A summit that stands clear: where, how far, how high over the eye, and by how
/// many degrees.
#[derive(Clone, Copy)]
struct Clear {
    at: [f64; 2],
    away: f64,
    over: f64,
    by: f64,
}

struct Seen {
    ground: f64,
    /// How far the ground within 1 km goes up and down, blocks.
    relief: f64,
    /// The mean height of the skyline, degrees.
    skyline: f64,
    /// How much the skyline goes up and down, degrees (its standard deviation).
    uneven: f64,
    summits: Vec<Clear>,
}

impl Clear {
    /// A peak to walk to, and not the top of the hill one stands on.
    fn landmark(&self) -> bool {
        self.away >= 2e3 && self.by >= CLEAR
    }

    /// The top is that of a summit that stands alone.
    fn alone(&self, maps: &Maps) -> bool {
        peak(maps, self.at[0], self.at[1]) > 0.0
    }
}

/// How far up a summit that stands alone a place lies, 0 to 1.
fn peak(maps: &Maps, x: f64, z: f64) -> f64 {
    let steep = maps.steepness();
    steep.summit_weight(&steep.near([x, z], [x, z]), x, z)
}

impl Seen {
    /// Hills or mountains, not plain land.
    fn hilly(&self) -> bool {
        self.relief >= 60.0
    }

    /// One sees out: not at the bottom of a valley or under a cliff.
    fn open(&self) -> bool {
        self.skyline <= 5.0
    }
}

/// The unit vector at the share `part` of a turn.
fn turn(part: f64) -> (f64, f64) {
    let (s, c) = (part * TAU).sin_cos();
    (c, s)
}

fn blocks(ground: i32) -> f64 {
    f64::from(ground) / 256.0
}

/// The ground every 256 blocks as a far quad of 512 reads it, blocks, on a square round
/// the middle of the map: made once, for thousands of eyes.
struct Far {
    ground: Vec<f32>,
}

impl Far {
    const STEP: i32 = 256;
    /// Half the square's side: ten regions of map level 2.
    const HALF: i32 = 163_840;
    const SIDE: usize = (2 * Self::HALF / Self::STEP) as usize + 1;
    /// The rows and columns one worker reads at a time: a region's.
    const TILE: usize = 64;

    fn new(maps: &Maps) -> Self {
        let at = |k: usize| k as i32 * Self::STEP - Self::HALF;
        let tiles = |from: usize| from..(from + Self::TILE).min(Self::SIDE);
        let rows = each(Self::SIDE.div_ceil(Self::TILE), |k| {
            let rows = tiles(k * Self::TILE);
            let mut out = vec![0.0; rows.len() * Self::SIDE];
            for first in (0..Self::SIDE).step_by(Self::TILE) {
                let columns = tiles(first);
                let min = [at(columns.start), at(rows.start)];
                let max = [at(columns.end), at(rows.end)];
                let view = maps.view_lod(512, min, max);
                for (r, j) in rows.clone().enumerate() {
                    for i in columns.clone() {
                        out[r * Self::SIDE + i] = blocks(view.ground_lod(at(i), at(j))) as f32;
                    }
                }
            }
            out
        });
        Self {
            ground: rows.concat(),
        }
    }

    /// The ground at a place, straight between the four corners round it.
    fn at(&self, x: f64, z: f64) -> f64 {
        let place = |v: f64| (v + f64::from(Self::HALF)) / f64::from(Self::STEP);
        let (u, w) = (place(x), place(z));
        let (i, j) = (u.floor() as usize, w.floor() as usize);
        let (a, b) = (u - u.floor(), w - w.floor());
        let g = |i: usize, j: usize| f64::from(self.ground[j * Self::SIDE + i]);
        let row = |j: usize| g(i, j) + (g(i + 1, j) - g(i, j)) * a;
        row(j) + (row(j + 1) - row(j)) * b
    }
}

/// What an eye at `(x, z)` sees; `None` in the sea.
fn look(maps: &Maps, far: &Far, x: f64, z: f64) -> Option<Seen> {
    let around = |r: f64| {
        (
            [(x - r) as i32, (z - r) as i32],
            [(x + r) as i32, (z + r) as i32],
        )
    };
    let ground = blocks(maps.ground(x as i32, z as i32));
    if ground < 2.0 {
        return None;
    }
    let (min, max) = around(COARSE_FROM);
    let near = maps.view_lod(8, min, max);
    let (mut low, mut high) = (ground, ground);
    for k in 0..128 {
        let ((c, s), d) = (turn(k as f64 / 32.0), 250.0 * f64::from(k / 32 + 1));
        let g = blocks(near.ground_lod((x + d * c) as i32, (z + d * s) as i32));
        (low, high) = (low.min(g), high.max(g));
    }
    let eye = ground + 2.6;
    let line: Vec<(f64, f64, f64)> = (0..BEARINGS)
        .map(|b| {
            let (c, s) = turn(b as f64 / BEARINGS as f64);
            let (mut best, mut d) = ((-90.0f64, 0.0, 0.0), 24.0);
            while d < REACH - 8.0 {
                let (px, pz) = (x + d * c, z + d * s);
                let g = if d < COARSE_FROM - 8.0 {
                    blocks(near.ground_lod(px as i32, pz as i32))
                } else {
                    far.at(px, pz)
                };
                let over = g.max(0.0) - eye;
                let up = over.atan2(d).to_degrees();
                if up > best.0 {
                    best = (up, d, over);
                }
                d *= STEP;
            }
            best
        })
        .collect();
    let mean = line.iter().map(|l| l.0).sum::<f64>() / BEARINGS as f64;
    let var = line.iter().map(|l| (l.0 - mean).powi(2)).sum::<f64>() / BEARINGS as f64;
    let mut summits = Vec::new();
    for b in 0..BEARINGS {
        let top = line[b];
        // The least it falls on the two sides before it is higher again.
        let fall = [1, BEARINGS - 1].map(|step| {
            let mut low = top.0;
            for k in 1..=BESIDE {
                let other = line[(b + k * step) % BEARINGS].0;
                // Of two bearings alike the first counts.
                if other > top.0 || (other == top.0 && step != 1) {
                    break;
                }
                low = low.min(other);
            }
            top.0 - low
        });
        let by = fall[0].min(fall[1]);
        if by >= CLEAR * 0.5 {
            let (c, s) = turn(b as f64 / BEARINGS as f64);
            summits.push(Clear {
                at: [x + top.1 * c, z + top.1 * s],
                away: top.1,
                over: top.2,
                by,
            });
        }
    }
    Some(Seen {
        ground,
        relief: high - low,
        skyline: mean,
        uneven: var.sqrt(),
        summits,
    })
}

/// `f` of every one of `n`, on three quarters of the cores.
fn each<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let (next, out) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let cores = std::thread::available_parallelism().map_or(3, |c| c.get() * 3 / 4);
    std::thread::scope(|scope| {
        for _ in 0..cores.max(1) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                let v = f(i);
                out.lock().unwrap().push((i, v));
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, v)| v).collect()
}

fn middle(mut v: Vec<f64>) -> String {
    v.sort_by(f64::total_cmp);
    let at = |p: f64| v[((v.len() as f64 * p) as usize).min(v.len() - 1)];
    if v.is_empty() {
        "none".into()
    } else {
        format!("{:.1} / {:.1} / {:.1}", at(0.1), at(0.5), at(0.9))
    }
}

/// A number from 0 to 1 for the `i`th draw.
fn draw(seed: u64, i: u64) -> f64 {
    let mut h = seed ^ i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((h ^ (h >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let word = args.iter().find(|a| a.parse::<u64>().is_err());
    let a: Vec<u64> = args.iter().filter_map(|s| s.parse().ok()).collect();
    let seed = a.first().copied().unwrap_or(0x005E_ED00_00C0_FFEE);
    let gen = WorldGen::new(seed);
    match word.map(String::as_str) {
        Some("summits") => summits(gen.maps()),
        Some("hills") => hills(gen.maps()),
        Some("views") => views(&gen),
        Some(other) => panic!("nothing here is called {other}"),
        None => {
            let at = |i: usize, other: u64| a.get(i).copied().unwrap_or(other) as usize;
            sight(gen.maps(), seed, at(1, 200), at(2, 6));
        }
    }
}

/// From how many places a summit stands clear, and how long a walk it is to a new one.
fn sight(maps: &Maps, seed: u64, places: usize, walks: usize) {
    let far = &Far::new(maps);
    // Places anywhere on the land within 100 km of the middle of the map.
    let mut at: Vec<[f64; 2]> = (0..places as u64 * 2)
        .map(|i| [0, 1].map(|k| (draw(seed, 2 * i + k) - 0.5) * 200_000.0))
        .collect();
    // Beside each other in the order they are looked from: they share their regions.
    at.sort_by_key(|[x, z]| ((z / 16_384.0).floor() as i64, *x as i64));
    let seen: Vec<Seen> = each(at.len(), |i| look(maps, far, at[i][0], at[i][1]))
        .into_iter()
        .flatten()
        .collect();
    println!(
        "seed {seed}: {} places on the land within 100 km of the middle",
        seen.len()
    );
    println!(
        "ground {} (p10 / p50 / p90), relief within 1 km {}, skyline {} degrees, uneven by {} degrees",
        middle(seen.iter().map(|s| s.ground).collect()),
        middle(seen.iter().map(|s| s.relief).collect()),
        middle(seen.iter().map(|s| s.skyline).collect()),
        middle(seen.iter().map(|s| s.uneven).collect()),
    );
    println!("share that sees a summit standing clear, by degrees and how far off (km):");
    type Places = (&'static str, fn(&Seen) -> bool);
    let kinds: [Places; 3] = [
        ("all of them", |_| true),
        ("on hilly land", Seen::hilly),
        ("on hilly land, with a view", |s| s.hilly() && s.open()),
    ];
    for (name, kind) in kinds {
        let some: Vec<&Seen> = seen.iter().filter(|s| kind(s)).collect();
        let alone = |s: &&&Seen| (s.summits.iter()).any(|c| c.landmark() && c.alone(maps));
        println!(
            "  {name}: {}, and {:.1}% sees one that stands alone",
            some.len(),
            100.0 * some.iter().filter(alone).count() as f64 / some.len().max(1) as f64
        );
        println!("    by       2-5    5-10   10-20   20-40    2-20    2-40");
        for by in [1.0, 2.0, 3.0, 5.0] {
            let share = |lo: f64, hi: f64| {
                let sees = |s: &&&Seen| {
                    (s.summits.iter()).any(|c| c.away >= lo && c.away < hi && c.by >= by)
                };
                100.0 * some.iter().filter(sees).count() as f64 / some.len().max(1) as f64
            };
            println!(
                "    {by} deg {:5.1}%  {:5.1}%  {:5.1}%  {:5.1}%  {:5.1}%  {:5.1}%",
                share(2e3, 5e3),
                share(5e3, 1e4),
                share(1e4, 2e4),
                share(2e4, 4e4),
                share(2e3, 2e4),
                share(2e3, 4e4),
            );
        }
    }
    let all = || {
        seen.iter()
            .flat_map(|s| &s.summits)
            .filter(|c| c.landmark())
    };
    println!(
        "those summits: {} km off, {} blocks over the eye",
        middle(all().map(|c| c.away / 1e3).collect()),
        middle(all().map(|c| c.over).collect()),
    );

    // Walks of 40 km in one direction: how long between one landmark and a new one.
    let eyes = 80;
    let legs = each(walks * eyes, |i| {
        let (w, k) = ((i / eyes) as u64, (i % eyes) as f64);
        let at = |k: u64| (draw(seed + 1, 3 * w + k) - 0.5) * 140_000.0;
        let (c, s) = turn(draw(seed + 1, 3 * w + 2));
        look(maps, far, at(0) + k * 500.0 * c, at(1) + k * 500.0 * s)
    });
    let (mut gaps, mut without, mut on_land) = (Vec::new(), 0, 0);
    for (w, walk) in legs.chunks(eyes).enumerate() {
        let seen = walk.iter().flatten();
        let sees = |alone: bool| {
            let good = |c: &Clear| c.landmark() && (!alone || c.alone(maps));
            (seen.clone())
                .filter(|s| s.summits.iter().any(good))
                .count()
        };
        println!(
            "walk {w}: {} looks on land, a landmark in sight from {}, one that stands alone from {}",
            seen.clone().count(),
            sees(false),
            sees(true)
        );
        let (mut known, mut last): (Vec<[f64; 2]>, usize) = (Vec::new(), 0);
        for (k, seen) in walk.iter().enumerate() {
            let Some(seen) = seen else { continue };
            on_land += 1;
            let marks: Vec<_> = seen.summits.iter().filter(|c| c.landmark()).collect();
            without += usize::from(marks.is_empty());
            for m in marks {
                let far = |p: &[f64; 2]| (p[0] - m.at[0]).hypot(p[1] - m.at[1]) > 1_500.0;
                if known.iter().all(far) {
                    if k > last {
                        gaps.push((k - last) as f64 * 0.5);
                    }
                    last = k;
                    known.push(m.at);
                }
            }
        }
        gaps.push((eyes - last) as f64 * 0.5);
    }
    println!(
        "{walks} walks of 40 km: no landmark in sight on {:.0}% of the way over land, {} km between a new one and the next",
        100.0 * without as f64 / on_land.max(1) as f64,
        middle(gaps),
    );
}

/// The summits that stand alone and have their middle within `reach` of the middle of the
/// map along both axes, the nearest first.
fn lone(maps: &Maps, reach: f64) -> Vec<Summit> {
    let cells = (reach / CELL).ceil() as i64;
    let mut out: Vec<Summit> = (-cells..cells)
        .flat_map(|j| (-cells..cells).map(move |i| (i, j)))
        .filter_map(|(i, j)| maps.steepness().summit(i, j))
        .filter(|s| s.x.abs().max(s.z.abs()) < reach)
        .collect();
    out.sort_by(|a, b| a.x.hypot(a.z).total_cmp(&b.x.hypot(b.z)));
    out
}

/// Each lone summit within 100 km: how high, over what, how steep.
fn summits(maps: &Maps) {
    let found = lone(maps, 100_000.0);
    let rows = each(found.len(), |k| {
        let Summit {
            x: cx,
            z: cz,
            kind,
            high,
            foot: r,
            ..
        } = found[k];
        let m = 1.6 * r;
        let v = maps.view_lod(
            8,
            [(cx - m) as i32 - 2600, (cz - m) as i32 - 2600],
            [(cx + m) as i32 + 2600, (cz + m) as i32 + 2600],
        );
        let g = |x: f64, z: f64| blocks(v.ground_lod(x as i32, z as i32));
        let (mut top, mut rim, mut slopes) = ((-1.0, cx, cz), Vec::new(), Vec::new());
        let n = 160;
        for a in 0..n {
            for b in 0..n {
                let (x, z) = (
                    cx - m + 2.0 * m * f64::from(a) / f64::from(n),
                    cz - m + 2.0 * m * f64::from(b) / f64::from(n),
                );
                let (h, d) = (g(x, z), (x - cx).hypot(z - cz));
                if d < r && h > top.0 {
                    top = (h, x, z);
                }
                if d > 1.45 * r && d < 1.6 * r {
                    rim.push(h);
                }
                if d < 0.8 * r {
                    let s = (g(x + 16.0, z) - h).hypot(g(x, z + 16.0) - h) / 16.0;
                    slopes.push(s.atan().to_degrees());
                }
            }
        }
        // How the ground falls from the top: the mean height at distances from it.
        let ring = |d: f64| {
            (0..32)
                .map(|k| {
                    let (c, s) = turn(f64::from(k) / 32.0);
                    g(top.1 + d * c, top.2 + d * s)
                })
                .sum::<f64>()
                / 32.0
        };
        // The most it falls within 1,152 blocks, to the sea's level at the least, anywhere
        // on it: the voxels reach 1,024.
        let mut most = 0.0f64;
        for a in -12..=12 {
            for b in -12..=12 {
                let (x, z) = (top.1 + f64::from(a) * 200.0, top.2 + f64::from(b) * 200.0);
                let h = g(x, z);
                for k in 0..32 {
                    let (c, s) = turn(f64::from(k) / 32.0);
                    most = most.max(h - g(x + 1152.0 * c, z + 1152.0 * s).max(0.0));
                }
            }
        }
        let falls: Vec<String> = [250.0, 500.0, 1000.0, 1500.0, 2500.0]
            .iter()
            .map(|d| format!("{:.0}", top.0 - ring(*d)))
            .collect();
        format!(
            "summit at {cx:.0},{cz:.0} kind {kind} high {high:.0} foot {r:.0}: top {:.0} at {:.0},{:.0}, land round it {}, slope {} deg, most in 1152: {most:.0}, falls {}",
            top.0, top.1, top.2, middle(rim), middle(slopes), falls.join(" ")
        )
    });
    for r in rows {
        println!("{r}");
    }
}

/// The mean slope of the ground within `half` blocks of a place, degrees over 16 blocks.
fn slope(maps: &Maps, x: f64, z: f64, half: i32) -> f64 {
    let (x0, z0) = (x as i32 - half, z as i32 - half);
    let side = 2 * half;
    let view = maps.view_lod(8, [x0, z0], [x0 + side + 16, z0 + side + 16]);
    let g = |x: i32, z: i32| blocks(view.ground_lod(x, z));
    let (mut sum, mut n) = (0.0, 0.0);
    for z in (z0..z0 + side).step_by(40) {
        for x in (x0..x0 + side).step_by(40) {
            let here = g(x, z);
            let rise = (g(x + 16, z) - here).hypot(g(x, z + 16) - here);
            sum += (rise / 16.0).atan().to_degrees();
            n += 1.0;
        }
    }
    sum / n
}

/// The middles of the patches of steep hills on land within `half` blocks, the nearest
/// first and 3 km apart.
fn patches(maps: &Maps, half: i64, count: usize) -> Vec<[f64; 2]> {
    let steps = half / 400;
    let mut spots: Vec<[i64; 2]> = (-steps..=steps)
        .flat_map(|j| (-steps..=steps).map(move |i| [i * 400, j * 400]))
        .filter(|&[x, z]| {
            let (x, z) = (x as f64, z as f64);
            hills_weight(maps.seed(), x, z) > 0.95
                && peak(maps, x, z) == 0.0
                && maps.land().sample(x, z).0 > 0.05
        })
        .collect();
    spots.sort_by_key(|&[x, z]| (x * x + z * z, x, z));
    let mut kept: Vec<[i64; 2]> = Vec::new();
    for s in spots {
        let far = |k: &[i64; 2]| (k[0] - s[0]).abs().max((k[1] - s[1]).abs()) > 3_000;
        if kept.len() < count && kept.iter().all(far) {
            kept.push(s);
        }
    }
    (kept.iter()).map(|k| k.map(|v| v as f64)).collect()
}

/// How much of the land has steep hills, and how steep they are beside the other land.
fn hills(maps: &Maps) {
    let seed = maps.seed();
    let (mut land, mut some, mut half) = (0u32, 0, 0);
    let (mut inside, mut outside) = (Vec::new(), Vec::new());
    for i in 0..40_000u64 {
        let at = |k: u64| (draw(seed, 2 * i + k) - 0.5) * 200_000.0;
        let (x, z) = (at(0), at(1));
        if maps.land().sample(x, z).0 <= 0.0 {
            continue;
        }
        let weight = hills_weight(seed, x, z);
        land += 1;
        some += usize::from(weight > 0.0);
        half += usize::from(weight > 0.5);
        if peak(maps, x, z) == 0.0 {
            if weight > 0.95 && inside.len() < 300 {
                inside.push([x, z]);
            } else if weight == 0.0 && outside.len() < 300 {
                outside.push([x, z]);
            }
        }
    }
    let share = |n: usize| 100.0 * n as f64 / f64::from(land.max(1));
    println!(
        "steep hills on {:.1}% of the land, whole or half on {:.1}%",
        share(some),
        share(half)
    );
    for (name, at) in [("in them", inside), ("beside them", outside)] {
        let slopes = each(at.len(), |i| slope(maps, at[i][0], at[i][1], 200));
        println!(
            "mean slope within 200 blocks, {name}: {} deg",
            middle(slopes)
        );
    }
}

/// Where to stand for a picture: hilly land with a lone summit clear against the sky,
/// gentle land under a patch of steep hills, and the top of a summit.
fn views(gen: &WorldGen) {
    let maps = gen.maps();
    let dry = |x: f64, z: f64| {
        let c = gen.column(x.floor() as i32, z.floor() as i32);
        c.water_top.is_none() && c.top == c.surface
    };
    let say = |x: f64, z: f64, [dx, dy, dz]: [f64; 3]| {
        format!(
            "--stand {:.0},{:.0} --look {dx:.3},{dy:.3},{dz:.3}",
            x.floor(),
            z.floor()
        )
    };
    let (mut lone, far) = (lone(maps, 80_000.0), &Far::new(maps));
    lone.truncate(12);
    println!("A lone summit from hilly land with a view, the clearest first:");
    let mut best: Vec<(f64, String)> = each(lone.len() * 48, |k| {
        let s = lone[k / 48];
        let (c, r) = (turn((k % 16) as f64 / 16.0), k % 48 / 16);
        let away = [1.7, 2.3, 3.2][r] * s.foot;
        let (x, z) = (s.x + away * c.0, s.z + away * c.1);
        let seen = look(maps, far, x, z).filter(|seen| seen.hilly() && seen.open() && dry(x, z))?;
        let on_it = |c: &&Clear| (c.at[0] - s.x).hypot(c.at[1] - s.z) < s.foot;
        let by = |a: &&Clear, b: &&Clear| a.by.total_cmp(&b.by);
        let c = (seen.summits.iter()).filter(on_it).max_by(by)?;
        let to = [
            (c.at[0] - x) / c.away,
            0.4 * c.over / c.away,
            (c.at[1] - z) / c.away,
        ];
        Some((
            c.by,
            format!(
                "{} # by {:.1} deg, {:.1} km off, {:.0} over the eye, relief {:.0}, skyline {:.1}",
                say(x, z, to),
                c.by,
                c.away / 1e3,
                c.over,
                seen.relief,
                seen.skyline
            ),
        ))
    })
    .into_iter()
    .flatten()
    .collect();
    best.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, line) in best.iter().take(12) {
        println!("  {line}");
    }

    println!("Steep hills from gentle land beside them, the sharpest change first:");
    let seed = maps.seed();
    let middles = patches(maps, 40_000, 24);
    let mut best: Vec<(f64, String)> = each(middles.len() * 16, |k| {
        let ([mx, mz], (c, s)) = (middles[k / 16], turn((k % 16) as f64 / 16.0));
        let mut d = 0.0;
        while hills_weight(seed, mx + d * c, mz + d * s) > 0.0 {
            d += 50.0;
        }
        let (x, z) = (mx + (d + 100.0) * c, mz + (d + 100.0) * s);
        if !dry(x, z) || peak(maps, x, z) > 0.0 {
            return None;
        }
        let eye = blocks(maps.ground(x as i32, z as i32)) + 2.6;
        // The highest the patch stands against the sky, and how far off that is.
        let up = |d: f64| {
            let g = blocks(maps.ground((x - d * c) as i32, (z - d * s) as i32));
            (g - eye).atan2(d).to_degrees()
        };
        let steps = ((d + 100.0) / 50.0) as i32;
        let tops = (1..=steps).map(|k| (up(f64::from(k) * 50.0), f64::from(k) * 50.0));
        let (up, away) = tops.max_by(|a, b| a.0.total_cmp(&b.0))?;
        let here = slope(maps, x, z, 150);
        let there = slope(maps, x - away * c, z - away * s, 200);
        if up < 5.0 || eye < 6.0 || away < 200.0 {
            return None;
        }
        let to = [-c, (up * 0.4).to_radians().tan(), -s];
        Some((
            there - here,
            format!(
                "{} # slope {here:.0} deg here, {there:.0} there, {up:.1} deg up, {away:.0} off",
                say(x, z, to)
            ),
        ))
    })
    .into_iter()
    .flatten()
    .collect();
    best.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, line) in best.iter().take(12) {
        println!("  {line}");
    }

    println!("From a summit, towards another one or the lowest skyline:");
    for s in lone.iter().take(6) {
        let half = s.foot as i32 / 2;
        let (x0, z0) = (s.x as i32 - half, s.z as i32 - half);
        let view = maps.view_lod(1, [x0, z0], [x0 + 2 * half, z0 + 2 * half]);
        let place = |k: i32| (x0 + k % 100 * half / 50, z0 + k / 100 * half / 50);
        let height = |k: &i32| view.ground_lod(place(*k).0, place(*k).1);
        let Some(k) = (0..10_000).max_by_key(height) else {
            continue;
        };
        let (x, z) = (f64::from(place(k).0), f64::from(place(k).1));
        let Some(seen) = look(maps, far, x, z) else {
            continue;
        };
        let next = (seen.summits.iter())
            .filter(|c| c.away > 3e3)
            .min_by(|a, b| a.away.total_cmp(&b.away));
        let to = next.map_or([1.0, -0.12, 0.0], |c| {
            [(c.at[0] - x) / c.away, -0.12, (c.at[1] - z) / c.away]
        });
        println!(
            "  {} # {:.0} high, {} other summits stand clear, the nearest {:.1} km off",
            say(x, z, to),
            seen.ground,
            seen.summits.iter().filter(|c| c.away > 3e3).count(),
            next.map_or(0.0, |c| c.away / 1e3),
        );
    }
}
