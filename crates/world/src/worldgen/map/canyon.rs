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

/// Blocks of a cell of the world the canyons are decided in.
const CELL: f64 = 20_000.0;
/// How many cells away a canyon can still touch: 14 km of line + its walls.
pub(super) const REACH_CELLS: i64 = 1;
/// Candidates a cell tries.
const TRIES: i64 = 24;
/// Blocks between the samples of the land along a line.
const STEP: f64 = 256.0;
/// Blocks of land wanted on every side of the line.
const COAST: f64 = 1500.0;
/// The land in the middle of a canyon must be at least this over the sea.
const MIN_MIDDLE: f64 = 260.0;
/// The rock of a canyon, counted from the top down (no repeat): `(thickness,
/// sRGB colour)`, hard and soft by turns, hard first; everything under the
/// last is one hard rock. The wall climbs fast in a hard layer and slowly in a
/// soft one; the pictures paint the layers in these colours.
pub const LAYERS: [(f64, [f32; 3]); 14] = [
    (26.0, [0.83, 0.78, 0.68]),
    (18.0, [0.72, 0.60, 0.45]),
    (34.0, [0.90, 0.80, 0.62]),
    (24.0, [0.55, 0.27, 0.20]),
    (16.0, [0.68, 0.36, 0.25]),
    (12.0, [0.58, 0.30, 0.22]),
    (20.0, [0.70, 0.38, 0.26]),
    (12.0, [0.56, 0.29, 0.22]),
    (58.0, [0.74, 0.39, 0.27]),
    (14.0, [0.62, 0.50, 0.40]),
    (22.0, [0.64, 0.55, 0.44]),
    (34.0, [0.57, 0.50, 0.40]),
    (20.0, [0.50, 0.36, 0.27]),
    (1e9, [0.32, 0.29, 0.30]),
];

/// The layer at `depth` blocks under the canyon's top, and whether it is hard.
fn layer_of(depth: f64) -> usize {
    let mut acc = 0.0;
    for (k, (t, _)) in LAYERS.iter().enumerate() {
        acc += t;
        if depth < acc {
            return k;
        }
    }
    LAYERS.len() - 1
}

fn is_hard(k: usize) -> bool {
    k % 2 == 0 || k == LAYERS.len() - 1
}

/// The colour of the rock at a height over the sea under a canyon's `top`.
pub fn layer_colour(top: f64, h: f64) -> [f32; 3] {
    LAYERS[layer_of(top - h)].1
}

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
    hard: f64,
    soft: f64,
    /// The wall's width.
    w: f64,
    /// The floor height (blocks over the sea) every `STEP` along the line.
    floor: Vec<f64>,
    /// The smoothed land there, to take the floor's bumps against.
    land: Vec<f64>,
    key: u64,
    /// The smoothed land at the middle, rounded: where the layers count from.
    pub top: f64,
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
        if !ok {
            continue;
        }
        // Only really big ones: the land over the middle 60% averages over 260.
        let mid = &ground[n / 5..n - n / 5];
        let mid_mean = mid.iter().sum::<f64>() / mid.len() as f64;
        if !ok || mid_mean < MIN_MIDDLE {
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
        let (half, depth, hard, soft) = if narrow {
            (
                7.0 + 7.0 * lo01(at(5)),
                260.0 + 190.0 * hi01(at(5)),
                7.0,
                1.6,
            )
        } else {
            (
                40.0 + 70.0 * lo01(at(5)),
                200.0 + 140.0 * hi01(at(5)),
                5.0,
                0.42,
            )
        };
        let depth = depth.min(mid_mean - 10.0);
        let w = depth * (0.65 / hard + 0.35 / soft);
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
        let land_top = land[n / 2].round();
        let c = Canyon {
            start: [sx, sz],
            dir: [ux, uz],
            len,
            narrow,
            half,
            depth,
            hard,
            soft,
            w,
            floor,
            land,
            key,
            top: land_top,
            min: [0.0; 2],
            max: [0.0; 2],
        };
        best = Some((score, c));
    }
    let (_, mut c) = best?;
    let reach = c.half + 2.9 * c.w + 50.0 + 650.0 + 600.0;
    let (ex, ez) = (c.start[0] + c.dir[0] * c.len, c.start[1] + c.dir[1] * c.len);
    let r = reach + 700.0 + 300.0;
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
    pub top: f64,
    /// `(x, z, floor)` of the bent line at a fifth, a third, ... of its length.
    pub points: Vec<[f64; 4]>,
    pub wall_w: f64,
    /// `(x, z, floor, land)` of the bent line every 40 blocks along its whole
    /// length (the film's path follows it).
    pub line: Vec<[f64; 4]>,
}

impl Canyon {
    pub(super) fn summary(&self, seed: u64) -> Summary {
        let rim = 2.0 * (self.half + self.w);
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
            wall_w: self.w,
            floor_mid: self.floor[self.floor.len() / 2],
            land_mid: self.land[self.land.len() / 2],
            top: self.top,
            points: [0.2, 0.35, 0.5, 0.65, 0.8, 0.95]
                .iter()
                .map(|t| {
                    let along = self.len * t;
                    let (x, z) = centre(seed, self.key, self.start, self.dir, along);
                    [
                        x,
                        z,
                        Self::at(&self.floor, along),
                        Self::at(&self.land, along),
                    ]
                })
                .collect(),
            line: (0..=(self.len / 40.0) as usize)
                .map(|i| {
                    let along = 40.0 * i as f64;
                    let (x, z) = centre(seed, self.key, self.start, self.dir, along);
                    [
                        x,
                        z,
                        Self::at(&self.floor, along),
                        Self::at(&self.land, along),
                    ]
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
    /// Where the river swings to and how wide it is at `along`.
    fn river_line(&self, seed: u64, along: f64) -> (f64, f64) {
        let s = seed.wrapping_add(self.key & 0xffff);
        let rw = if self.narrow {
            2.5 + 1.5 * lo01(self.key >> 8)
        } else {
            4.0 + 3.0 * lo01(self.key >> 8)
        };
        let swing =
            (self.half - rw - 1.0).max(0.0) * 0.8 * gradient_noise(s + 9221, along / 420.0, 3.3);
        (swing, rw)
    }

    pub fn river(&self, seed: u64, x: f64, z: f64) -> Option<(i32, i32)> {
        if x < self.min[0] || x > self.max[0] || z < self.min[1] || z > self.max[1] {
            return None;
        }
        let (along, d) = self.frame(seed, x, z);
        if !(0.0..=self.len).contains(&along) || d.abs() > self.half {
            return None;
        }
        let (swing, rw) = self.river_line(seed, along);
        if (d - swing).abs() >= rw {
            return None;
        }
        let f = Self::at(&self.floor, along).floor() as i32;
        Some((f - 3, f - 1))
    }

    /// Whether the canyon has any say at the column: it is the lower one, or the
    /// pull of the flat top is over 0.02. Asked of the same arithmetic that
    /// makes the height ([`apply`](Self::apply)): no map river and no lake water
    /// stands where it is true.
    pub fn covers(&self, seed: u64, x: f64, z: f64) -> bool {
        if x < self.min[0] || x > self.max[0] || z < self.min[1] || z > self.max[1] {
            return false;
        }
        let (along, d) = self.frame(seed, x, z);
        let (w, len) = (self.w, self.len);
        if !(-300.0..=len + 300.0).contains(&along) {
            return false;
        }
        let a0 = d.abs() - self.half;
        let (p, cuts) = self.pull(along, a0);
        p > 0.02 || (cuts && a0 < 2.9 * w + 50.0)
    }

    /// The pull of the flat top at `(along, a0)`, and whether the wall's reach
    /// is in play (along the line).
    fn pull(&self, along: f64, a0: f64) -> (f64, bool) {
        let (w, len) = (self.w, self.len);
        let across = if a0 <= w {
            1.0
        } else {
            1.0 - smooth((a0 - w) / 600.0)
        };
        let ends = smooth((along + 300.0) / 300.0).min(smooth((len + 300.0 - along) / 300.0));
        (0.75 * across * ends, (0.0..=len).contains(&along))
    }

    /// The lowest the canyon's floor goes.
    pub fn lowest_floor(&self) -> f64 {
        self.floor.iter().fold(f64::MAX, |a, &b| a.min(b)) - 4.0
    }

    /// The highest land under the line: what the flat top can raise the ground to.
    pub fn highest_land(&self) -> f64 {
        self.land.iter().fold(f64::MIN, |a, &b| a.max(b))
    }

    /// The height boulders lift the ground by at a column: fallen rock at the
    /// foot of the cliffs. Cells of 9 blocks, each with a hashed centre and a
    /// radius of 1.5 to 4; the ground rises by `sqrt(r*r - dist*dist)`. A cell
    /// holds one with chance 0.22 in the upper half of a soft layer right under
    /// a hard one and on the outer 20 blocks of the floor, 0.05 in the rest of
    /// the soft layers, never on a hard layer. A column looks at the 9 cells
    /// round it.
    fn boulders(&self, seed: u64, s: u64, x: f64, z: f64) -> f64 {
        const CELL9: f64 = 9.0;
        let (ci, cj) = ((x / CELL9).floor() as i64, (z / CELL9).floor() as i64);
        let mut bump = 0.0f64;
        for dj in -1..=1 {
            for di in -1..=1 {
                let (i, j) = (ci + di, cj + dj);
                let h = hash(s + 9300, i, j);
                let u = lo01(h);
                if u >= 0.22 {
                    continue;
                }
                let h2 = hash(s + 9301, i, j);
                let r = 1.5 + 2.5 * hi01(h);
                let cx = (i as f64 + 0.15 + 0.7 * lo01(h2)) * CELL9;
                let cz = (j as f64 + 0.15 + 0.7 * hi01(h2)) * CELL9;
                let d2 = (x - cx) * (x - cx) + (z - cz) * (z - cz);
                if d2 >= r * r {
                    continue;
                }
                let (along, d) = self.frame(seed, cx, cz);
                if !(0.0..=self.len).contains(&along) {
                    continue;
                }
                let a0 = d.abs() - self.half;
                // None over the river, nor within 3 blocks of it.
                let (swing, rw) = self.river_line(seed, along);
                if (d - swing).abs() < rw + 3.0 + r {
                    continue;
                }
                let ok = if a0 <= 0.0 {
                    a0 > -20.0
                } else if a0 < 2.9 * self.w + 50.0 {
                    let floor = Self::at(&self.floor, along);
                    let c = self.climb(floor, a0);
                    !c.hard && (c.offset > c.thick / 2.0 || u < 0.05)
                } else {
                    false
                };
                if ok {
                    bump = bump.max((r * r - d2).sqrt());
                }
            }
        }
        bump
    }

    /// The ground at a column with this canyon in it, and what covers it: `None`
    /// where the canyon changes nothing. The natural ground is pulled toward the
    /// smoothed land (a flat top), then the lower of that and the canyon's wall
    /// is the ground.
    pub fn apply(&self, seed: u64, x: f64, z: f64, natural: f64) -> Option<(f64, Cover)> {
        if x < self.min[0] || x > self.max[0] || z < self.min[1] || z > self.max[1] {
            return None;
        }
        let (along, d) = self.frame(seed, x, z);
        let (w, len) = (self.w, self.len);
        if !(-300.0..=len + 300.0).contains(&along) {
            return None;
        }
        let a0 = d.abs() - self.half;
        let p = self.pull(along, a0).0;
        let land = Self::at(&self.land, along);
        let top = natural + p * (land - natural);
        let s = seed.wrapping_add(self.key & 0xffff);
        let mut cut = f64::MAX;
        let mut bare = false;
        if (0.0..=len).contains(&along) && a0 < 2.9 * w + 50.0 {
            let floor = Self::at(&self.floor, along);
            // Side canyons in the canyon's own frame, each side its own noise,
            // leaning upstream: they climb away from the floor at a third of the
            // wall's pace.
            let q = along - 0.5 * a0;
            let scale = if self.narrow { 700.0 } else { 380.0 };
            let n = gradient_noise(s + 9231 + u64::from(d > 0.0), q / scale, a0 / 1500.0);
            let side = (1.0 - 3.0 * n.abs()).max(0.0);
            let n_wide = gradient_noise(s + 9211, x / 130.0, z / 130.0);
            let n_fine = gradient_noise(s + 9212, x / 27.0, z / 27.0);
            let mut a = a0 * (1.0 - 0.65 * side * side)
                + smooth(a0 / 40.0) * (0.16 * w * n_wide + 5.0 * n_fine);
            // The edge of the flat top is notched, not one smooth line.
            if a > 0.8 * w {
                a += 4.0 * gradient_noise(s + 9251, x / 11.0, z / 11.0);
            }
            if a <= 0.0 {
                cut = floor + 0.05 * (natural - land);
                // The floor is grass; rock beside the river and in patches.
                let (swing, rw) = self.river_line(seed, along);
                bare = ((d - swing).abs() - rw < 4.0)
                    || gradient_noise(s + 9243, x / 29.0, z / 29.0) < -0.1;
            } else {
                let c = self.climb(floor, a);
                cut = c.height;
                // Bare rock; soft layers wear a strip of green on the first 3
                // blocks over a hard layer, and single tufts.
                bare = c.hard
                    || !((c.offset < 3.0 && gradient_noise(s + 9241, x / 37.0, z / 37.0) > -0.1)
                        || gradient_noise(s + 9242, x / 9.0, z / 9.0) > 0.45);
            }
            let bump = self.boulders(seed, s, x, z);
            if bump > 0.0 {
                cut += bump;
                bare = true;
            }
        }
        if cut >= top && p <= 0.0 {
            return None;
        }
        let cover = if cut >= top {
            Cover::Natural
        } else if bare {
            Cover::Bare
        } else {
            Cover::Grass
        };
        Some((top.min(cut), cover))
    }

    fn climb(&self, from: f64, run: f64) -> Climb {
        climb(self.top, from, run, self.hard, self.soft)
    }
}

/// What covers the ground of a column a canyon has a say in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    /// The natural ground's own blocks (the flat top).
    Natural,
    /// One grass block straight on rock: no soil in a canyon.
    Grass,
    /// Rock from the top block down.
    Bare,
}

/// Where a walk up a wall ended.
struct Climb {
    height: f64,
    hard: bool,
    /// Height over the bottom of the layer it ended in.
    offset: f64,
    thick: f64,
}

/// Walk outward over `run` blocks from the wall's foot at `from` (over the sea):
/// in a hard layer the height rises `hard` blocks a block, in a soft one
/// `soft`, layer after layer, the layers counted down from `top`.
fn climb(top: f64, from: f64, run: f64, hard: f64, soft: f64) -> Climb {
    let (mut h, mut left) = (from, run);
    for _ in 0..40 {
        let k = layer_of(top - h);
        let upper = if k == 0 {
            f64::INFINITY
        } else {
            top - LAYERS[..k].iter().map(|l| l.0).sum::<f64>()
        };
        let thick = LAYERS[k].0;
        let lower = upper - thick;
        let hard_here = is_hard(k);
        let slope = if hard_here { hard } else { soft };
        let need = (upper - h) / slope;
        if left <= need {
            let end = h + left * slope;
            return Climb {
                height: end,
                hard: hard_here,
                offset: end - lower,
                thick,
            };
        }
        left -= need;
        h = upper + 1e-6;
    }
    Climb {
        height: h,
        hard: true,
        offset: 0.0,
        thick: 1.0,
    }
}
