//! **Canyons: the land lowered along a line** (first trial, night of 2026-12-16).
//!
//! A canyon is not a cut in a column like a cave: it is a form of the ground of
//! the map, applied in `View::ground_parts` to the fitted ground, so every map
//! level, the voxels, the far patches and the trees follow by themselves.
//!
//! A pure function of the seed and the place. The world is cells of
//! [`CELL`] blocks; half of them hold a canyon; the cell tries [`TRIES`] hashed
//! lines and keeps the one with the highest land under it that lies on land over
//! its whole length and has [`COAST`] blocks to every coast. The land under the
//! line is read from map level 2 every [`STEP`] blocks (**without** canyons:
//! `View::plain_parts`) and kept as a table per canyon, made once.
//!
//! No trigonometry (§3): directions are hashed vectors made unit with one
//! square root.

use super::gradient::gradient_noise;
use super::hashing::{hash, hi01, lo01};
use super::maps::Maps;
use super::rock::Stack;

/// Blocks of a cell of the world the canyons are decided in.
const CELL: f64 = 20_000.0;
/// How many cells away a canyon can still touch: 14 km of line + its walls.
pub(super) const REACH_CELLS: i64 = 1;
/// Candidates a cell tries.
const TRIES: i64 = 12;
/// Blocks between the samples of the land along a line.
const STEP: f64 = 256.0;
/// Blocks of land wanted on every side of the line.
const COAST: f64 = 1500.0;
/// The land in the middle of a canyon must be at least this over the sea.
const MIN_MIDDLE: f64 = 90.0;
/// A floor stays this far over the sea.
const DRY: f64 = 6.0;

const SALT: u64 = 9100;

#[derive(Debug)]
pub struct Canyon {
    pub(crate) start: [f64; 2],
    dir: [f64; 2],
    pub(crate) len: f64,
    pub(crate) narrow: bool,
    half: f64,
    depth: f64,
    grade: f64,
    rubble: f64,
    /// The floor height (blocks over the sea) every `STEP` along the line.
    floor: Vec<f64>,
    /// The smoothed land there, to take the floor's bumps against.
    land: Vec<f64>,
    ramp_every: f64,
    ramp_at: f64,
    ramp_side: f64,
    key: u64,
    min: [f64; 2],
    max: [f64; 2],
}

/// The line's bend at a column: about 500 blocks over 3,000, 140 over 800 and
/// 35 over 220, as a river's.
fn bend(seed: u64, key: u64, x: f64, z: f64) -> f64 {
    let s = seed.wrapping_add(key & 0xffff);
    500.0 * gradient_noise(s + 9201, x / 3000.0, z / 3000.0)
        + 140.0 * gradient_noise(s + 9202, x / 800.0, z / 800.0)
        + 35.0 * gradient_noise(s + 9203, x / 220.0, z / 220.0)
}

/// Where the bent line is at `along` blocks: the point whose signed distance
/// (`Canyon::frame`) is zero, found by a few steps of fixed point.
fn centre(seed: u64, key: u64, start: [f64; 2], dir: [f64; 2], along: f64) -> (f64, f64) {
    let (bx, bz) = (start[0] + dir[0] * along, start[1] + dir[1] * along);
    let (mut x, mut z) = (bx, bz);
    for _ in 0..6 {
        let b = bend(seed, key, x, z);
        x = bx - dir[1] * b;
        z = bz + dir[0] * b;
    }
    (x, z)
}

pub(super) fn cells_of(p: [i32; 2]) -> (i64, i64) {
    (
        (f64::from(p[0]) / CELL).floor() as i64,
        (f64::from(p[1]) / CELL).floor() as i64,
    )
}

fn smooth(x: f64) -> f64 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The canyon of the cell `(ci, cj)`, if it has one.
pub(super) fn make(maps: &Maps, ci: i64, cj: i64) -> Option<Canyon> {
    let seed = maps.seed();
    let h = hash(seed + SALT, ci, cj);
    if lo01(h) >= 0.45 {
        return None;
    }
    let mut best: Option<(f64, Canyon)> = None;
    for k in 0..TRIES {
        let at = |salt: u64| hash(seed + SALT + salt, ci * 64 + k, cj);
        let (sx, sz) = (
            (ci as f64 + lo01(at(1))) * CELL,
            (cj as f64 + hi01(at(1))) * CELL,
        );
        let (vx, vz) = (2.0 * lo01(at(2)) - 1.0, 2.0 * hi01(at(2)) - 1.0);
        let norm = (vx * vx + vz * vz).sqrt().max(1e-9);
        let (ux, uz) = (vx / norm, vz / norm);
        let len = 6000.0 + 12_000.0 * lo01(at(3));
        let n = (len / STEP) as usize + 1;
        let (ex, ez) = (sx + ux * len, sz + uz * len);
        let (lo, hi) = (
            [sx.min(ex) - COAST - 1000.0, sz.min(ez) - COAST - 1000.0],
            [sx.max(ex) + COAST + 1000.0, sz.max(ez) + COAST + 1000.0],
        );
        let view = maps.view(
            2,
            [lo[0] as i32, lo[1] as i32],
            [hi[0] as i32, hi[1] as i32],
        );
        let mut ground = Vec::with_capacity(n);
        let mut ok = true;
        let key = at(11);
        let (mut rough, mut rough_n) = (0.0f64, 0.0f64);
        for s in 0..n {
            // The line as it runs: bent, so the land is read where the canyon is.
            let (x, z) = centre(seed, key, [sx, sz], [ux, uz], STEP * s as f64);
            let (g, kf) = view.plain_parts(x, z);
            if kf.is_some_and(|k| k <= 0.0) || g < 20.0 {
                ok = false;
                break;
            }
            ground.push(g);
            // 1.5 km to the coast on both sides, every fourth sample.
            if s % 4 == 0 {
                for sign in [-1.0, 1.0] {
                    let (px, pz) = (x - uz * COAST * sign, z + ux * COAST * sign);
                    if view.land_at(px, pz) <= 0.0 {
                        ok = false;
                    }
                    // How rough the land is to both sides, 300 and 600 out.
                    for off in [300.0, 600.0] {
                        let (qx, qz) = (x - uz * off * sign, z + ux * off * sign);
                        rough += (view.plain_parts(qx, qz).0 - g).abs();
                        rough_n += 1.0;
                    }
                }
            }
        }
        if !ok || ground[n / 2] < MIN_MIDDLE {
            continue;
        }
        let mean = ground.iter().sum::<f64>() / n as f64;
        // A line whose land falls at its far end opens into the lower land.
        let fall = (ground[0] - ground[n - 1]).max(0.0);
        // High land, flat to both sides: the rim has to read.
        let score = mean + 0.5 * fall - 2.0 * rough / rough_n.max(1.0);
        if best.as_ref().is_some_and(|(b, _)| *b >= score) {
            continue;
        }
        // A line along a fault is narrow, a high plain wide: by hash here.
        let narrow = lo01(at(4)) < 0.6;
        let (half, depth, grade) = if narrow {
            (
                8.0 + 12.0 * lo01(at(5)),
                180.0 + 200.0 * hi01(at(5)),
                2.0 + 1.5 * lo01(at(6)),
            )
        } else {
            (
                50.0 + 90.0 * lo01(at(5)),
                180.0 + 140.0 * hi01(at(5)),
                0.5 + 0.4 * lo01(at(6)),
            )
        };
        // The land smoothed over 1 km.
        let land: Vec<f64> = (0..n)
            .map(|s| {
                let (a, b) = (s.saturating_sub(2), (s + 2).min(n - 1));
                ground[a..=b].iter().sum::<f64>() / (b - a + 1) as f64
            })
            .collect();
        let opens = ground[n - 1] < ground[n / 2] - 0.4 * depth;
        let fall_per = 0.5 + lo01(at(7));
        let mut floor = Vec::with_capacity(n);
        let mut cur = f64::MAX;
        for s in 0..n {
            let t = s as f64 / (n - 1) as f64;
            let mut ease = smooth(t / 0.2);
            if !opens {
                ease *= smooth((1.0 - t) / 0.2);
            }
            let f0 = (land[s] - depth * ease).max(DRY);
            let ramp_tail = !opens && t > 0.8;
            cur = if ramp_tail {
                f0
            } else {
                (cur - fall_per * STEP / 100.0).min(f0)
            };
            floor.push(cur.max(DRY));
        }
        let c = Canyon {
            start: [sx, sz],
            dir: [ux, uz],
            len,
            narrow,
            half,
            depth,
            grade,
            rubble: 8.0 + 10.0 * hi01(at(6)),
            floor,
            land,
            ramp_every: 500.0 + 400.0 * hi01(at(8)),
            ramp_at: 400.0 * lo01(at(9)),
            ramp_side: if lo01(at(10)) < 0.5 { -1.0 } else { 1.0 },
            key,
            min: [0.0; 2],
            max: [0.0; 2],
        };
        best = Some((score, c));
    }
    let (_, mut c) = best?;
    let reach = c.half + c.rubble + c.depth / c.grade + 400.0;
    let (ex, ez) = (c.start[0] + c.dir[0] * c.len, c.start[1] + c.dir[1] * c.len);
    let r = reach + 600.0 + 100.0;
    c.min = [c.start[0].min(ex) - r, c.start[1].min(ez) - r];
    c.max = [c.start[0].max(ex) + r, c.start[1].max(ez) + r];
    Some(c)
}

/// What a canyon is, for a table.
#[derive(Debug, Clone)]
pub struct Summary {
    pub start: [f64; 2],
    pub end: [f64; 2],
    pub narrow: bool,
    pub length: f64,
    pub depth: f64,
    pub half_floor: f64,
    pub rim_to_rim: f64,
    pub floor_mid: f64,
    pub land_mid: f64,
    /// `(x, z, floor)` of the bent line at a fifth, a third, ... of its length.
    pub points: Vec<[f64; 3]>,
}

impl Canyon {
    pub(super) fn summary(&self, seed: u64) -> Summary {
        let rim = 2.0 * (self.half + self.rubble + self.depth / self.grade);
        Summary {
            start: self.start,
            end: [
                self.start[0] + self.dir[0] * self.len,
                self.start[1] + self.dir[1] * self.len,
            ],
            narrow: self.narrow,
            length: self.len,
            depth: self.depth,
            half_floor: self.half,
            rim_to_rim: rim,
            floor_mid: self.floor[self.floor.len() / 2],
            land_mid: self.land[self.land.len() / 2],
            points: [0.2, 0.35, 0.5, 0.65, 0.8, 0.95]
                .iter()
                .map(|t| {
                    let along = self.len * t;
                    let (x, z) = centre(seed, self.key, self.start, self.dir, along);
                    [x, z, Self::at(&self.floor, along)]
                })
                .collect(),
        }
    }

    pub(super) fn touches(&self, min: [i32; 2], max: [i32; 2]) -> bool {
        f64::from(max[0]) >= self.min[0]
            && f64::from(min[0]) <= self.max[0]
            && f64::from(max[1]) >= self.min[1]
            && f64::from(min[1]) <= self.max[1]
    }

    fn bend(&self, seed: u64, x: f64, z: f64) -> f64 {
        bend(seed, self.key, x, z)
    }

    /// `(along in blocks, signed distance to the bent line)`.
    fn frame(&self, seed: u64, x: f64, z: f64) -> (f64, f64) {
        let (px, pz) = (x - self.start[0], z - self.start[1]);
        let along = px * self.dir[0] + pz * self.dir[1];
        let d = px * self.dir[1] - pz * self.dir[0] + self.bend(seed, x, z);
        (along, d)
    }

    fn at(table: &[f64], along: f64) -> f64 {
        let f = (along / STEP).clamp(0.0, (table.len() - 1) as f64);
        let (i, u) = (f.floor() as usize, f - f.floor());
        let j = (i + 1).min(table.len() - 1);
        table[i] * (1.0 - u) + table[j] * u
    }

    /// The canyon's own river on its floor: `(bed, water top)` in blocks over the
    /// sea at a column in it. It swings slowly inside the floor's width, 8 to 14
    /// blocks wide in the wide kind and 5 to 8 in the gorge; its surface is one
    /// block under the floor and falls with it.
    pub fn river(&self, seed: u64, x: f64, z: f64) -> Option<(i32, i32)> {
        if x < self.min[0] || x > self.max[0] || z < self.min[1] || z > self.max[1] {
            return None;
        }
        let (along, d) = self.frame(seed, x, z);
        if !(0.0..=self.len).contains(&along) || d.abs() > self.half {
            return None;
        }
        let s = seed.wrapping_add(self.key & 0xffff);
        let rw = if self.narrow {
            2.5 + 1.5 * lo01(self.key >> 8)
        } else {
            4.0 + 3.0 * lo01(self.key >> 8)
        };
        let swing =
            (self.half - rw - 1.0).max(0.0) * 0.8 * gradient_noise(s + 9221, along / 420.0, 3.3);
        if (d - swing).abs() >= rw {
            return None;
        }
        let f = Self::at(&self.floor, along).floor() as i32;
        Some((f - 3, f - 1))
    }

    /// Whether the canyon lowers the ground at the column: between its rims
    /// (the wall's whole reach, the floor and the rubble).
    pub fn covers(&self, seed: u64, x: f64, z: f64) -> bool {
        if x < self.min[0] || x > self.max[0] || z < self.min[1] || z > self.max[1] {
            return false;
        }
        let (along, d) = self.frame(seed, x, z);
        (-50.0..=self.len + 50.0).contains(&along)
            && d.abs() < self.half + self.rubble + self.depth / (self.grade / 1.3)
    }

    /// The canyon's height at a column (blocks over the sea), if the column is
    /// in its reach; the caller takes the lower of this and the natural ground.
    pub(super) fn ground(
        &self,
        seed: u64,
        x: f64,
        z: f64,
        natural: f64,
        tilt: i64,
        stack: Option<&Stack>,
    ) -> Option<f64> {
        if x < self.min[0] || x > self.max[0] || z < self.min[1] || z > self.max[1] {
            return None;
        }
        let (along, d) = self.frame(seed, x, z);
        if !(-50.0..=self.len + 50.0).contains(&along) {
            return None;
        }
        let floor = Self::at(&self.floor, along);
        let land = Self::at(&self.land, along);
        let s = seed.wrapping_add(self.key & 0xffff);
        // Buttresses and side gullies: the edge is uneven, more so higher up.
        let scale = if self.narrow { 1.0 / 3.0 } else { 1.0 };
        let wiggle = (60.0 * gradient_noise(s + 9211, x / 180.0, z / 180.0)
            + 15.0 * gradient_noise(s + 9212, x / 60.0, z / 60.0))
            * scale;
        let mut a = d.abs() - self.half;
        a += wiggle * smooth(a / 40.0);
        if a <= 0.0 {
            return Some(floor + 0.05 * (natural - land));
        }
        // The way out: a ramp where the grade is at most 0.8, on one side.
        let mut grade = self.grade;
        if grade > 0.8 && d * self.ramp_side > 0.0 {
            let k = ((along - self.ramp_at) / self.ramp_every).round();
            let w = smooth(1.0 - (along - self.ramp_at - k * self.ramp_every).abs() / 30.0);
            grade += (0.8 - grade) * w;
        }
        if a <= self.rubble {
            return Some(floor + 0.7 * a);
        }
        let foot = floor + 0.7 * self.rubble;
        let climb = (a - self.rubble) * grade;
        Some(match stack {
            Some(st) => {
                let up = st.up(tilt, (foot * 256.0) as i64, (climb * 256.0) as i64);
                up as f64 / 256.0
            }
            None if !self.narrow => foot + terraced(self.key, foot, climb, grade),
            None => foot + climb,
        })
    }
}

/// The climb of a wall in terraces, on the heights themselves so the benches
/// stand at the same heights on both sides and from one canyon to the next:
/// every `PITCH` blocks of height a cliff of 24 to 42 (the lowest steepest),
/// then a gentle bench of the rest, 8 to 26 of height at the wall's own grade
/// (13 to 45 blocks wide). Where the rock layers are off. `cost` is the
/// distance walked outward; the result is the height gained.
fn terraced(key: u64, from: f64, cost: f64, grade: f64) -> f64 {
    const PITCH: f64 = 50.0;
    let (mut h, mut c) = (from, cost);
    for _ in 0..200 {
        let n = (h / PITCH).floor();
        let cliff = 24.0 + 18.0 * lo01(hash(key >> 20, n as i64, 7));
        let u = h - n * PITCH;
        let layers_up = ((h - from) / PITCH).floor();
        let (end, slope) = if u < cliff {
            (n * PITCH + cliff, (3.0 - 0.2 * layers_up).max(1.8))
        } else {
            ((n + 1.0) * PITCH, grade.max(0.3))
        };
        let need = (end - h) / slope;
        if c <= need {
            h += c * slope;
            break;
        }
        c -= need;
        h = end;
    }
    h - from
}
