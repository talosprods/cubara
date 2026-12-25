//! Where to look at a canyon from (`docs/PHASE3_ARCHITECTURE.md` §12.21): the
//! canyons nearest the middle of the world, each with what it is and three view
//! points in it, ready to give to `--eye` and `--look`: from the rim, from the
//! floor at a player's eye, and from the air.
//!
//! ```text
//! cargo run --release -p cubara-world --example canyon_views -- [cells round the middle] [how many]
//! cargo run --release -p cubara-world --example canyon_views -- floors
//! cargo run --release -p cubara-world --example canyon_views -- levels
//! cargo run --release -p cubara-world --example canyon_views -- map river 1 0 out [blocks a pixel [the maps' seed]]
//! cargo run --release -p cubara-world --example canyon_views -- spot dry 54783 -83704 120 out.bmp 4000
//! cargo run --release -p cubara-world --example canyon_views -- rim 109400 28200 1 0
//! cargo run --release -p cubara-world --example canyon_views -- lakes 1
//! ```
//!
//! `floors`: the same for one narrow and one wide canyon with each of the floors a
//! canyon can have (§12.21.13). `levels`: how the river falls along each canyon.
//! `map`: the canyons of a cell from straight above (`out-0-Wide.bmp` and so on), their
//! floors of one kind, every other pool a shade darker. `spot`: so many blocks round a
//! column, a pixel a block, in the maps of a seed, and the columns at its middle. `rim`: from a column on a floor (X Z) out over the wall
//! that way (DX DZ), where one first stands on the land above and looks back down.
//! `lakes`: the lakes nearest to a canyon's floor in the cells up to so far out.
//!
//! A view point is found by looking: from places along the canyon rays are
//! walked over the ground the world has there, and the place whose picture shows
//! most of the canyon is printed.

use std::cell::RefCell;
use std::collections::HashMap;

use cubara_world::canyon::floor::{FloorKind, Floors};
use cubara_world::canyon::walls::WallPoint;
use cubara_world::canyon::{Canyon, CellPlan, Kind, CELL};
use cubara_world::climate::climate;
use cubara_world::map::cache::RegionKey;
use cubara_world::map::maps::Maps;
use cubara_world::{maps_seed, Cover, WorldGen, CONTINENT_SEED_MIX, DEFAULT_SEED, SEA_LEVEL};

/// A player's eye over the top of the block they stand on, blocks.
const EYE: f64 = 1.0 + 1.62;

type V3 = [f64; 3];

fn unit(v: V3) -> V3 {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

/// The land a ray is walked over: the ground without its rivers' channels,
/// read once every [`GRID`] blocks. A column's own ground takes a hundred times
/// as long, and a search walks over millions.
struct Land<'a> {
    gen: &'a WorldGen,
    seen: RefCell<HashMap<(i32, i32), f64>>,
}

/// How far apart [`Land`] reads the ground, blocks.
const GRID: i32 = 8;

impl Land<'_> {
    fn at(&self, x: f64, z: f64) -> f64 {
        let key = (
            (x.floor() as i32).div_euclid(GRID),
            (z.floor() as i32).div_euclid(GRID),
        );
        if let Some(g) = self.seen.borrow().get(&key) {
            return *g;
        }
        let (x, z) = (key.0 * GRID + GRID / 2, key.1 * GRID + GRID / 2);
        let maps = self.gen.maps();
        let g = maps.canyon_ground(maps.ground(x, z), x, z);
        let g = f64::from(SEA_LEVEL + g.div_euclid(256));
        self.seen.borrow_mut().insert(key, g);
        g
    }
}

/// What a ray met: how far, and how high the ground there is.
fn ray(land: &Land, eye: V3, dir: V3) -> Option<(f64, f64)> {
    let mut t = 1.0;
    while t < 3000.0 {
        let p = [
            eye[0] + dir[0] * t,
            eye[1] + dir[1] * t,
            eye[2] + dir[2] * t,
        ];
        let g = land.at(p[0], p[2]);
        if p[1] <= g + 1.0 {
            return Some((t, g));
        }
        if dir[1] > 0.0 && p[1] > eye[1] + 600.0 {
            return None;
        }
        t += (t * 0.03).max(1.0);
    }
    None
}

/// How good the picture from `eye` along `look` is: the share of its rays that
/// meet the canyon (the floor counts most), less those that meet the ground at
/// one's feet and, over a third of them, the sky.
fn score(land: &Land, eye: V3, look: V3, low: f64, high: f64) -> f64 {
    let f = unit(look);
    let r = unit([-f[2], 0.0, f[0]]);
    let u = [
        r[1] * f[2] - r[2] * f[1],
        r[2] * f[0] - r[0] * f[2],
        r[0] * f[1] - r[1] * f[0],
    ];
    let (nx, ny) = (16, 9);
    let (mut good, mut sky) = (0.0, 0.0);
    for j in 0..ny {
        for i in 0..nx {
            let a = (f64::from(i) + 0.5) / f64::from(nx) * 2.0 - 1.0;
            let b = 1.0 - (f64::from(j) + 0.5) / f64::from(ny) * 2.0;
            let d = unit([
                f[0] + r[0] * a * 1.03 - u[0] * b * 0.58,
                f[1] + r[1] * a * 1.03 - u[1] * b * 0.58,
                f[2] + r[2] * a * 1.03 - u[2] * b * 0.58,
            ]);
            match ray(land, eye, d) {
                None => sky += 1.0,
                Some((t, _)) if t < 25.0 => good -= 1.0,
                Some((t, g)) => {
                    let deep = ((high - g) / (high - low)).clamp(0.0, 1.0);
                    good += (0.4 + 0.6 * deep) * (t / 150.0).min(1.0);
                }
            }
        }
    }
    let n = f64::from(nx * ny);
    good / n - ((sky / n - 0.33f64).max(0.0)) * 2.0
}

fn show(v: V3) -> String {
    format!("{:.1},{:.1},{:.1}", v[0], v[1], v[2])
}

fn look(v: V3) -> String {
    let v = unit(v);
    format!("{:.3},{:.3},{:.3}", v[0], v[1], v[2])
}

fn views(gen: &WorldGen, plan: &CellPlan, k: usize) {
    let c: &Canyon = &plan.canyons[k];
    let land = Land {
        gen,
        seen: Default::default(),
    };
    let walls = gen.maps().canyon_walls(plan, k);
    // The river's own line in the canyon, point by point.
    let trunk: Vec<[f64; 2]> = walls
        .pieces()
        .iter()
        .filter(|p| p.trunk && p.umax == 0.0)
        .flat_map(|p| walls.points_of(p).iter().map(|q| [q.x, q.z]))
        .collect();
    let nearest = |p: [f64; 2]| {
        trunk
            .iter()
            .copied()
            .min_by(|a, b| {
                let d = |q: &[f64; 2]| (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2);
                d(a).total_cmp(&d(b))
            })
            .expect("a river")
    };
    let mut run = vec![0.0f64];
    for w in c.stretch.windows(2) {
        let d = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
        run.push(run[run.len() - 1] + d);
    }
    let length = run[run.len() - 1];
    let at = |s: f64| {
        let i = run.partition_point(|r| *r < s).min(run.len() - 1);
        c.stretch[i]
    };
    let mid = nearest(at(length / 2.0));
    let (mx, mz) = (mid[0] as i32, mid[1] as i32);
    let cl = climate(gen.maps(), mx, mz);
    println!(
        "\n== cell {:?} {k}: {:?}, the middle at {mx} {mz}, {:.1} km from 0 0, {:.1} km long, lifted {} blocks, steep {:.2}, floor {:.0} either side, wetness {} of 1000, {:.1} degrees at sea level, a river of {:.0} km2",
        plan.cell,
        c.kind,
        (mid[0].powi(2) + mid[1].powi(2)).sqrt() / 1000.0,
        length / 1000.0,
        c.lift / 256,
        c.steep,
        c.floor,
        cl.wet,
        f64::from(cl.t_sl) / 100.0,
        c.area as f64 / 976.5625,
    );
    let mut best: [Option<(f64, V3, V3)>; 3] = [None; 3];
    let keep = |slot: &mut Option<(f64, V3, V3)>, s: f64, e: V3, l: V3| {
        if slot.is_none_or(|(b, _, _)| s > b) {
            *slot = Some((s, e, l));
        }
    };
    let mut widths = Vec::new();
    for n in 0..=16 {
        let s = length * (0.25 + 0.5 * f64::from(n) / 16.0);
        let m = nearest(at(s));
        let lift = f64::from(c.lift_at(m[0] as i32, m[1] as i32)) / 256.0;
        if lift < 0.8 * f64::from(c.lift) / 256.0 {
            continue;
        }
        let (a, b) = (nearest(at(s - 400.0)), nearest(at(s + 400.0)));
        let along = unit([b[0] - a[0], 0.0, b[1] - a[1]]);
        let across = [-along[2], 0.0, along[0]];
        let low = land.at(m[0], m[1]);
        let high = low + 0.92 * lift;
        // Out to both sides: where the floor ends, and the rim.
        let mut foot = [0.0; 2];
        let mut rim = [0.0; 2];
        for (side, sign) in [1.0, -1.0].into_iter().enumerate() {
            let mut d = 0.0;
            while d < 3000.0 {
                let g = land.at(m[0] + across[0] * d * sign, m[1] + across[2] * d * sign);
                if foot[side] == 0.0 && g > low + 0.15 * lift {
                    foot[side] = d;
                }
                if g >= high {
                    rim[side] = d;
                    break;
                }
                d += 2.0;
            }
        }
        if rim[0] == 0.0 || rim[1] == 0.0 {
            continue;
        }
        widths.push((s, foot[0] + foot[1], rim[0] + rim[1], lift));
        for sign in [1.0, -1.0] {
            let way = [along[0] * sign, 0.0, along[2] * sign];
            // The air: over the canyon, looking along it.
            let back = 500.0 + (rim[0] + rim[1]) * 0.4;
            let mid = (rim[0] - rim[1]) / 2.0;
            let e = [
                m[0] + across[0] * mid - way[0] * back,
                high + 90.0 + (rim[0] + rim[1]) * 0.12,
                m[1] + across[2] * mid - way[2] * back,
            ];
            if e[1] > land.at(e[0], e[2]) + 40.0 {
                let l = [way[0], -0.42, way[2]];
                keep(&mut best[2], score(&land, e, l, low, high), e, l);
            }
            // The rim, either side: at the edge, looking along and across.
            for (side, out) in [1.0, -1.0].into_iter().enumerate() {
                for d in [2.0, 6.0] {
                    let d = rim[side] + d;
                    let (x, z) = (m[0] + across[0] * d * out, m[1] + across[2] * d * out);
                    let top = gen.column(x.floor() as i32, z.floor() as i32).top;
                    let e = [x, f64::from(top) + EYE, z];
                    let l = [
                        way[0] - across[0] * out * 0.6,
                        -0.30,
                        way[2] - across[2] * out * 0.6,
                    ];
                    keep(&mut best[0], score(&land, e, l, low, high), e, l);
                }
            }
            // The floor: on a dry column, looking along the canyon.
            for d in [-0.9, -0.75, -0.6, -0.4, -0.25, 0.25, 0.4, 0.6, 0.75, 0.9] {
                let d = if d > 0.0 { d * foot[0] } else { d * foot[1] };
                let (x, z) = (m[0] + across[0] * d, m[1] + across[2] * d);
                let col = gen.column(x.floor() as i32, z.floor() as i32);
                if col.water_top.is_some() || col.top != col.surface {
                    continue;
                }
                let e = [x, f64::from(col.top) + EYE, z];
                let turn = if d > 0.0 { -0.25 } else { 0.25 };
                let l = [way[0] + across[0] * turn, 0.12, way[2] + across[2] * turn];
                keep(&mut best[1], score(&land, e, l, low, high), e, l);
            }
        }
    }
    for (s, floor, rim, lift) in widths.iter().step_by(4) {
        println!(
            "   {:.1} km down: the floor {floor:.0} wide, rim to rim {rim:.0}, {lift:.0} deep",
            s / 1000.0
        );
    }
    for (name, b) in ["rim", "floor", "air"].iter().zip(best) {
        if let Some((s, e, l)) = b {
            println!("   {name}: --eye {} --look {}   ({s:.2})", show(e), look(l));
        }
    }
}

/// The river's level along the canyon, a value a kilometre from where the land
/// is lifted by a twentieth to where it is again, blocks above the sea.
fn levels(gen: &WorldGen, plan: &CellPlan, k: usize) {
    let c: &Canyon = &plan.canyons[k];
    let walls = gen.maps().canyon_walls(plan, k);
    let mut on: Vec<(f64, f64, f64, f64)> = walls
        .pieces()
        .iter()
        .filter(|p| p.trunk && p.umax == 0.0)
        .flat_map(|p| walls.points_of(p).iter())
        .filter(|q| c.lift_at(q.x as i32, q.z as i32) > c.lift / 20)
        .map(|q| (q.l / 256.0, q.x, q.z, q.f))
        .collect();
    on.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut line = String::new();
    let (mut run, mut last) = (0.0, None::<(f64, f64, f64, f64)>);
    let mut next = 0.0;
    // Down the river in the order of its level: a zigzag where it is flat, so
    // the length is only a bound.
    for q in &on {
        if let Some(l) = last {
            let d = ((q.1 - l.1).powi(2) + (q.2 - l.2).powi(2)).sqrt();
            run += d.min(64.0);
        }
        last = Some(*q);
        if run >= next {
            line += &format!(" {:.1}", q.0);
            next += 1000.0;
        }
    }
    let (hi, lo) = (on.first(), on.last());
    if let (Some(hi), Some(lo)) = (hi, lo) {
        println!(
            "   levels of cell {:?} {k}: {:.1} down to {:.1} over {:.1} km, floor {:.0}:{line}",
            plan.cell,
            hi.0,
            lo.0,
            run / 1000.0,
            hi.3
        );
    }
}

/// The canyon `k` of `plan` from straight above, a pixel for every `step` blocks,
/// written to `path` as a BMP.
fn map(gen: &WorldGen, plan: &CellPlan, k: usize, step: i32, path: &str) {
    let c = &plan.canyons[k];
    let walls = gen.maps().canyon_walls(plan, k);
    let line: Vec<[i32; 2]> = walls
        .pieces()
        .iter()
        .filter(|p| p.trunk && p.umax == 0.0)
        .flat_map(|p| walls.points_of(p).iter())
        .map(|q| [q.x as i32, q.z as i32])
        .filter(|q| c.lift_at(q[0], q[1]) > c.lift / 20)
        .collect();
    let round = c.floor as i32 + 260;
    let lo = [0, 1].map(|a| line.iter().map(|q| q[a]).min().expect("a line") - round);
    let hi = [0, 1].map(|a| line.iter().map(|q| q[a]).max().expect("a line") + round);
    let lo = lo.map(|v| v.div_euclid(SQUARE) * SQUARE);
    let near = |x: i32, z: i32| {
        let r = round + SQUARE;
        let off = |q: &[i32; 2]| (q[0] - x - SQUARE / 2).pow(2) + (q[1] - z - SQUARE / 2).pow(2);
        line.iter().any(|q| off(q) < r * r)
    };
    draw(gen, lo, hi, step, near, path);
    if let Some(floor) = walls.floor() {
        let pools: Vec<_> = floor.pools().map(|(lip, y)| (lip / 2, y)).collect();
        println!("pools (how far up, blocks; the highest water): {pools:?}");
    }
}

/// The squares a picture from above is worked out in, blocks.
const SQUARE: i32 = 256;

/// The land from `lo` to `hi` from straight above, a pixel for every `step` blocks, in the
/// squares that are `near`, written to `path` as a BMP.
fn draw(
    gen: &WorldGen,
    lo: [i32; 2],
    hi: [i32; 2],
    step: i32,
    near: impl Fn(i32, i32) -> bool,
    path: &str,
) {
    let (w, h) = ((hi[0] - lo[0]) / step, (hi[1] - lo[1]) / step);
    let mut pixels = vec![[24u8, 24, 28]; (w * h) as usize];
    for z0 in (lo[1]..hi[1]).step_by(SQUARE as usize) {
        for x0 in (lo[0]..hi[0]).step_by(SQUARE as usize) {
            if !near(x0, z0) {
                continue;
            }
            let tile = gen.tiled([x0, z0], [x0 + SQUARE - 1, z0 + SQUARE - 1]);
            for z in (z0..z0 + SQUARE).step_by(step as usize) {
                for x in (x0..x0 + SQUARE).step_by(step as usize) {
                    let (i, j) = ((x - lo[0]) / step, (z - lo[1]) / step);
                    if i >= w || j >= h {
                        continue;
                    }
                    let column = tile.column(x, z);
                    let up = f64::from(column.surface - SEA_LEVEL);
                    let ground = match column.cover {
                        Cover::Sand => [231.0, 216.0, 160.0],
                        Cover::Gravel => [140.0, 133.0, 124.0],
                        Cover::RedSand => [214.0, 138.0, 90.0],
                        Cover::Rubble => [134.0, 84.0, 72.0],
                        Cover::Lush => [52.0, 142.0, 70.0],
                        Cover::Mud => [120.0, 74.0, 56.0],
                        Cover::Land => [104.0, 164.0, 96.0],
                        Cover::Bench | Cover::Bare => [150.0, 78.0, 62.0],
                    };
                    let lit = 0.72 + 0.28 * (up / 20.0 - (up / 20.0).floor());
                    let mut rgb = match column.cover {
                        Cover::Bench | Cover::Bare => ground.map(|v: f64| v * lit),
                        _ => ground,
                    };
                    if let Some(top) = column.water_top {
                        let deep = (f64::from(top - column.surface) / 9.0).min(1.0);
                        let shade = if top % 2 == 0 { 1.0 } else { 0.92 };
                        let mix = |a: f64, b: f64| (a + (b - a) * deep.sqrt()) * shade;
                        rgb = [mix(120.0, 26.0), mix(200.0, 78.0), mix(228.0, 170.0)];
                    }
                    pixels[(j * w + i) as usize] = rgb.map(|v| v as u8);
                }
            }
        }
    }
    // Rows from the bottom up, each a multiple of four bytes, blue first.
    let row = (w as usize * 3).div_ceil(4) * 4;
    let size = 54 + row * h as usize;
    let mut out = Vec::with_capacity(size);
    out.extend(b"BM");
    for v in [size as u32, 0, 54, 40, w as u32, h as u32] {
        out.extend(v.to_le_bytes());
    }
    out.extend([1, 0, 24, 0]);
    out.resize(54, 0);
    for j in (0..h as usize).rev() {
        let from = out.len();
        for p in &pixels[j * w as usize..(j + 1) * w as usize] {
            out.extend([p[2], p[1], p[0]]);
        }
        out.resize(from + row, 0);
    }
    std::fs::write(path, out).expect("the picture is written");
    println!("{path}: {w} x {h}, from {lo:?}, {step} blocks a pixel");
}

/// The floor kinds by the name the pictures give them.
fn floors(name: &str) -> Floors {
    match name {
        "river" => Floors::All(FloorKind::River),
        "green" => Floors::All(FloorKind::Green),
        "dry" => Floors::All(FloorKind::Dry),
        _ => Floors::Drawn,
    }
}

/// Where one stands on the rim: from `at` outwards along `way`, the first column on the
/// upper half of the wall behind which the land rises three blocks at most.
fn rim(gen: &WorldGen, at: [f64; 2], way: [f64; 2]) {
    let land = Land {
        gen,
        seen: RefCell::default(),
    };
    let long = (way[0] * way[0] + way[1] * way[1]).sqrt();
    let on = |t: f64| [at[0] + way[0] / long * t, at[1] + way[1] / long * t];
    let high = |t: f64| land.at(on(t)[0], on(t)[1]);
    let top = (0..1200)
        .map(|t| high(f64::from(t)))
        .fold(f64::MIN, f64::max);
    let half = 0.5 * (top + high(0.0));
    let flat = |t: &f64| high(*t) > half && high(*t + 24.0) - high(*t) <= 3.0;
    let t = (0..1200).map(f64::from).find(flat).expect("a rim");
    let [x, z] = on(t);
    let y = f64::from(gen.surface_height(x.floor() as i32, z.floor() as i32)) + 2.6;
    let (dx, dz) = (-way[0] / long * 0.96, -way[1] / long * 0.96);
    println!("--eye {x:.1},{y:.1},{z:.1} --look {dx:.3},-0.280,{dz:.3}   ({t} blocks out)");
}

/// The river lines of every canyon's record that pass within 60 blocks of `at`.
fn lines_near(gen: &WorldGen, at: [f64; 2]) {
    let cell = at.map(|v| (v / CELL as f64).floor() as i64);
    for (i, j) in (-1..=1).flat_map(|j| (-1..=1).map(move |i| (i, j))) {
        let plan = gen.maps().canyon_cell(cell[0] + i, cell[1] + j);
        let plan = plan.expect("canyons");
        for k in 0..plan.canyons.len() {
            let walls = gen.maps().canyon_walls(&plan, k);
            for (n, p) in walls.pieces().iter().enumerate() {
                let far = |q: &WallPoint| (q.x - at[0]).hypot(q.z - at[1]);
                let near = walls.points_of(p).iter();
                let Some(q) = near.min_by(|a, b| far(a).total_cmp(&far(b))) else {
                    continue;
                };
                if far(q) < 60.0 {
                    println!(
                        "  line {n} trunk {}: {:.0} away, level {:.2}, floor {:.0}, lift {:.0} of {:.0}",
                        p.trunk,
                        far(q),
                        q.l / 256.0,
                        q.f,
                        q.u / 256.0,
                        p.umax / 256.0
                    );
                }
            }
        }
    }
}

/// The lakes nearest to the floor of canyon `k` of `plan`.
fn lakes(gen: &WorldGen, plan: &CellPlan, k: usize) {
    /// The side of a region of the finest map, blocks.
    const REGION: f64 = 2048.0;
    let c = &plan.canyons[k];
    let walls = gen.maps().canyon_walls(plan, k);
    let line: Vec<[f64; 2]> = walls
        .pieces()
        .iter()
        .filter(|p| p.trunk && p.umax == 0.0)
        .flat_map(|p| walls.points_of(p).iter())
        .filter(|q| c.lift_at(q.x as i32, q.z as i32) > 0)
        .map(|q| [q.x, q.z])
        .collect();
    let keys: std::collections::BTreeSet<(i64, i64)> = line
        .iter()
        .map(|q| q.map(|v| (v / REGION).floor() as i64))
        .flat_map(|[i, j]| (-1..=1).flat_map(move |b| (-1..=1).map(move |a| (i + a, j + b))))
        .collect();
    let mut found: Vec<(f64, f64, f64, f64, bool)> = Vec::new();
    for (i, j) in keys {
        for l in gen.maps().made(RegionKey::new(3, i, j)).lakes.iter() {
            let far = |q: &[f64; 2]| (q[0] - l.x).hypot(q[1] - l.z);
            let d = line.iter().map(far).fold(f64::MAX, f64::min) - l.r;
            if !found.iter().any(|f| (f.1, f.2) == (l.x, l.z)) {
                found.push((d, l.x, l.z, l.r, l.dry));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!(
        "{:?} canyon at {:?}, floor {:.0} either way:",
        c.kind,
        line[line.len() / 2],
        c.floor
    );
    for (d, x, z, r, dry) in found.into_iter().take(6) {
        let (xi, zi) = (x as i32, z as i32);
        let wet = gen.column(xi, zi).water_top;
        println!(
            "  lake at {xi} {zi}, {r:.0} blocks, {d:.0} from the line, dry {dry}, lift {}, water {wet:?}",
            c.lift_at(xi, zi) / 256
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [what, out] = &args[..] {
        if what == "lakes" {
            let gen = WorldGen::with_maps(
                DEFAULT_SEED,
                Maps::with_canyon_floors(maps_seed(DEFAULT_SEED), Floors::Drawn),
            );
            let out: i64 = out.parse().expect("a number of cells");
            for (cj, ci) in (-out..=out).flat_map(|j| (-out..=out).map(move |i| (j, i))) {
                let plan = gen.maps().canyon_cell(ci, cj).expect("canyons");
                for k in 0..plan.canyons.len() {
                    lakes(&gen, &plan, k);
                }
            }
            return;
        }
    }
    if let [what, x, z, dx, dz] = &args[..] {
        if what == "rim" {
            let of = |v: &String| v.parse::<f64>().expect("a number");
            let gen = WorldGen::with_maps(
                DEFAULT_SEED,
                Maps::with_canyon_floors(maps_seed(DEFAULT_SEED), Floors::Drawn),
            );
            rim(&gen, [of(x), of(z)], [of(dx), of(dz)]);
            return;
        }
    }
    if let [what, kind, x, z, r, path, seed] = &args[..] {
        if what == "spot" {
            let [x, z, r] = [x, z, r].map(|v| v.parse::<i32>().expect("a number"));
            let seed: u64 = seed.parse().expect("a seed");
            let maps = Maps::with_canyon_floors(seed, floors(kind));
            let gen = WorldGen::with_maps(seed ^ CONTINENT_SEED_MIX, maps);
            draw(&gen, [x - r, z - r], [x + r, z + r], 1, |_, _| true, path);
            lines_near(&gen, [f64::from(x), f64::from(z)]);
            for j in -3..=3 {
                let row = (-3..=3).map(|i| gen.column(x + i, z + j));
                let of = |c: cubara_world::Column| {
                    let wet = c.water_top.map_or(String::new(), |y| format!("~{y}"));
                    format!("{}{wet} {:?}", c.surface, c.cover)
                };
                println!(
                    "  z {}: {}",
                    z + j,
                    row.map(of).collect::<Vec<_>>().join(" | ")
                );
            }
            return;
        }
    }
    if let [what, kind, ci, cj, path, rest @ ..] = &args[..] {
        if what == "map" {
            let own = maps_seed(DEFAULT_SEED);
            let seed = rest.get(1).map_or(own, |v| v.parse().expect("a seed"));
            let maps = Maps::with_canyon_floors(seed, floors(kind));
            let gen = WorldGen::with_maps(seed ^ CONTINENT_SEED_MIX, maps);
            let cell = [ci, cj].map(|v| v.parse().expect("a cell's number"));
            let plan = gen.maps().canyon_cell(cell[0], cell[1]).expect("canyons");
            let step = rest.first().map_or(8, |v| v.parse().expect("blocks"));
            for k in 0..plan.canyons.len() {
                let kind = plan.canyons[k].kind;
                map(&gen, &plan, k, step, &format!("{path}-{k}-{kind:?}.bmp"));
            }
            return;
        }
    }
    if std::env::args().any(|a| a == "floors") {
        for kind in [FloorKind::River, FloorKind::Green, FloorKind::Dry] {
            println!("\n==== {kind:?}");
            let maps = Maps::with_canyon_floors(maps_seed(DEFAULT_SEED), Floors::All(kind));
            let gen = WorldGen::with_maps(DEFAULT_SEED, maps);
            for (ci, cj) in [(-1, 0), (1, 0)] {
                let plan = gen.maps().canyon_cell(ci, cj).expect("maps with canyons");
                views(&gen, &plan, 0);
            }
        }
        return;
    }
    if std::env::args().any(|a| a == "levels") {
        let gen = WorldGen::new(DEFAULT_SEED);
        for (ci, cj) in (-1..=1).flat_map(|j| (-2..=1).map(move |i| (i, j))) {
            let plan = gen.maps().canyon_cell(ci, cj).expect("maps with canyons");
            for k in 0..plan.canyons.len() {
                levels(&gen, &plan, k);
            }
        }
        return;
    }
    let a: Vec<i64> = std::env::args()
        .skip(1)
        .filter_map(|s| s.parse().ok())
        .collect();
    let (round, many) = (
        a.first().copied().unwrap_or(2),
        a.get(1).copied().unwrap_or(8),
    );
    let gen = WorldGen::new(DEFAULT_SEED);
    let mut found = Vec::new();
    for cj in -round..=round {
        for ci in -round..=round {
            let plan = gen.maps().canyon_cell(ci, cj).expect("maps with canyons");
            for k in 0..plan.canyons.len() {
                let c = &plan.canyons[k];
                let m = c.stretch[c.stretch.len() / 2];
                let d = (m[0] * m[0] + m[1] * m[1]).sqrt();
                let cl = climate(gen.maps(), m[0] as i32, m[1] as i32);
                println!(
                    "cell {:?} {k}: {:?}, middle {:.0} {:.0}, {:.1} km away, lift {}, floor {:.0}, wetness {}, {:.1} degrees",
                    plan.cell,
                    c.kind,
                    m[0],
                    m[1],
                    d / 1000.0,
                    c.lift / 256,
                    c.floor,
                    cl.wet,
                    f64::from(cl.t_sl) / 100.0
                );
                found.push((d as i64, plan.clone(), k, c.kind == Kind::Wide));
            }
        }
    }
    found.sort_by_key(|f| f.0);
    println!(
        "{} canyons in {} cells",
        found.len(),
        (2 * round + 1).pow(2)
    );
    for (_, plan, k, _) in found.iter().take(many as usize) {
        views(&gen, plan, *k);
    }
}
