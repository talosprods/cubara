//! The rock: a stack of layers, soft and hard (#519, `docs/PHASE3_ARCHITECTURE.md`
//! §12.15).
//!
//! `w = h - tilt` is the height within the stack, `H(w)` the hardness of the
//! layer there, and `R(w)` the sum of `dw / H`: a strictly rising function. A
//! climb of cost `c` from height `h` is
//! [`up`](Stack::up)`(tilt, h, c) = max(h, tilt + rinv(r(h - tilt) + c))`: in layer
//! space it is the plain climb, in blocks it is steep where the rock is hard and
//! flat where it is soft. It rises with `h` and with `c`, so two climbs entering
//! an edge at different heights never cross and the search stays exact.
//!
//! Integers throughout (heights in 1/256 block, `1/H` in 16.16 fixed point, `R`
//! in 1/256 block times 2^16 in an `i64`): no `powf`, `exp` or `ln` at run time,
//! so the table is the same on every system. All numbers are chosen, not derived
//! (the draft of the prototype is the source of the constants).

use super::gradient::clamp01;
use super::gradient::gradient_noise;
use super::hashing::{hash, hi01, lo01};

/// Where the table of layers starts and ends, in 1/256 block; beyond it the
/// rock is uniform (a layer of hardness 1).
const WLO: i64 = -5000 * 256;
const WHI: i64 = 9000 * 256;
/// 1 in 16.16.
const ONE: i64 = 1 << 16;
/// The hardest-to-softest range is scaled so the mean of `1/H` over every
/// stretch of this many blocks is 1 (peaks keep their height).
const SCALE_SPAN: i64 = 600 * 256;
/// The softest a layer is after scaling: `1/H` at most `1/0.45` (16.16).
const MAX_INV: i64 = ONE * 100 / 45;

/// Layer thicknesses, 12 to 150 blocks log-spread over 64 steps, in 1/256 block:
/// `12 * (150 / 12)^(k / 63)`, rounded (a constant table, so no `powf` runs).
const THICKNESS: [i64; 64] = [
    3072, 3198, 3328, 3465, 3606, 3754, 3907, 4067, 4234, 4407, 4587, 4775, 4970, 5173, 5385, 5605,
    5834, 6073, 6322, 6580, 6849, 7129, 7421, 7725, 8041, 8370, 8712, 9068, 9439, 9825, 10227,
    10646, 11081, 11534, 12006, 12497, 13008, 13541, 14094, 14671, 15271, 15896, 16546, 17223,
    17927, 18661, 19424, 20219, 21046, 21907, 22803, 23735, 24706, 25717, 26769, 27864, 29004,
    30190, 31425, 32710, 34048, 35441, 36891, 38400,
];

/// The layers of one seed.
#[derive(Debug, Clone)]
pub struct Stack {
    /// Boundaries, 1/256 block, strictly rising; layer `k` lies in `[b[k], b[k+1])`.
    b: Vec<i64>,
    /// `1/H` of each layer, 16.16.
    inv: Vec<i64>,
    /// `R` at each boundary, 1/256 block times 2^16, with `R(0) = 0`.
    r: Vec<i64>,
    /// Per layer as [`layer_of`](Self::layer_of) numbers them -- the rock below
    /// the table first, the rock above it last -- where it starts, `R` there and
    /// its `1/H`.
    rows: Vec<[i64; 3]>,
}

impl Stack {
    /// The stack of a seed. With `hardness_one` every layer has `H = 1`: the plain
    /// world (a test that proves the machinery adds nothing of its own).
    pub fn new(seed: u64, hardness_one: bool) -> Self {
        let layer = |i: i64| -> (i64, i64) {
            let h = hash(seed + 620, i, 5);
            let t = THICKNESS[((h & 0xffff_ffff) >> 26) as usize];
            let class = h >> 32; // 0 .. 2^32
            let v = (hash(seed + 621, i, 6) & 0xffff_ffff) as i64; // 0 .. 2^32
                                                                   // H in 16.16: soft 0.45 + 0.2 v, middling 0.8 + 0.4 v, hard 1.6 + 1.2 v.
            let hh = if hardness_one {
                ONE
            } else if class < 0x5555_5555 {
                29_491 + ((13_107 * v) >> 32)
            } else if class < 0xAAAA_AAAA {
                52_429 + ((26_214 * v) >> 32)
            } else {
                104_858 + ((78_643 * v) >> 32)
            };
            (t, (ONE << 16) / hh)
        };
        let (mut up, mut x, mut i) = (Vec::new(), 0i64, 0i64);
        while x < WHI {
            let l = layer(i);
            x += l.0;
            up.push(l);
            i += 1;
        }
        let (mut down, mut x, mut i) = (Vec::new(), 0i64, -1i64);
        while x > WLO {
            let l = layer(i);
            x -= l.0;
            down.push(l);
            i -= 1;
        }
        down.reverse();
        let b0: i64 = -down.iter().map(|l| l.0).sum::<i64>();
        let mut layers = down;
        layers.extend(up);
        if !hardness_one {
            // Scale 1/H so that over every ~600 blocks its mean is 1.
            let (mut a, mut len, mut sum) = (0usize, 0i64, 0i128);
            for k in 0..layers.len() {
                len += layers[k].0;
                sum += layers[k].0 as i128 * layers[k].1 as i128;
                if len >= SCALE_SPAN || k + 1 == layers.len() {
                    for l in layers[a..=k].iter_mut() {
                        let scaled =
                            (l.1 as i128 * len as i128 * ONE as i128 * 2 + sum) / (2 * sum);
                        l.1 = (scaled as i64).clamp(1, MAX_INV);
                    }
                    a = k + 1;
                    len = 0;
                    sum = 0;
                }
            }
        }
        let (mut b, mut inv, mut r) = (vec![b0], Vec::new(), vec![0i64]);
        for l in &layers {
            b.push(b.last().unwrap() + l.0);
            inv.push(l.1);
            r.push(r.last().unwrap() + l.0 * l.1);
        }
        // R(0) = 0 by shifting.
        let k = b.partition_point(|&x| x <= 0) - 1;
        let r0 = r[k] + (0 - b[k]) * inv[k];
        for v in r.iter_mut() {
            *v -= r0;
        }
        let last = inv.len();
        let mut rows = vec![[b[0], r[0], ONE]];
        rows.extend((0..last).map(|k| [b[k], r[k], inv[k]]));
        rows.push([b[last], r[last], ONE]);
        Self { b, inv, r, rows }
    }

    /// `R(w)` for a height within the stack `w` (1/256 block): strictly rising.
    pub fn r(&self, w: i64) -> i64 {
        self.r_in(self.layer_of(w), w)
    }

    /// Which layer the height `w` lies in: 0 below the table, `k + 1` for layer
    /// `k`, one more than the last above it. For a height asked for over and over
    /// (a node of the maps is in the fit of every column round it): the search
    /// once, [`r_in`](Self::r_in) after that.
    pub fn layer_of(&self, w: i64) -> u16 {
        let last = self.b.len() - 1;
        let layer = if w <= self.b[0] {
            0
        } else if w >= self.b[last] {
            last + 1
        } else {
            self.b.partition_point(|&x| x <= w)
        };
        layer as u16
    }

    /// [`r`](Self::r) of a height whose layer is known to be `layer`.
    #[inline]
    pub fn r_in(&self, layer: u16, w: i64) -> i64 {
        let [from, r, inv] = self.rows[layer as usize];
        r + (w - from) * inv
    }

    /// The largest `w` with `R(w) <= p`: `rinv(r(w)) == w` exactly.
    pub fn rinv(&self, p: i64) -> i64 {
        if p <= self.r[0] {
            // Floor division towards minus infinity.
            return self.b[0] + (p - self.r[0]).div_euclid(ONE);
        }
        let last = self.r.len() - 1;
        if p >= self.r[last] {
            return self.b[last] + (p - self.r[last]).div_euclid(ONE);
        }
        let k = self.r.partition_point(|&x| x <= p) - 1;
        self.b[k] + (p - self.r[k]) / self.inv[k]
    }

    /// Where a climb of `cost` (1/256 block of the plain world) from height `h`
    /// ends, in the stack tilted by `tilt` (all 1/256 block). Never below `h`;
    /// rises with `h` and with `cost`.
    pub fn up(&self, tilt: i64, h: i64, cost: i64) -> i64 {
        h.max(tilt + self.rinv(self.r(h - tilt) + (cost << 16)))
    }

    /// The most blocks a unit of cost buys in any layer: the hardest layer's `H`.
    pub fn max_hardness(&self) -> f64 {
        ONE as f64 / *self.inv.iter().min().unwrap() as f64
    }

    /// Whether every layer has hardness 1 (the proof stack).
    pub fn is_uniform(&self) -> bool {
        self.inv.iter().all(|&i| i == ONE)
    }

    pub fn layers(&self) -> usize {
        self.inv.len()
    }

    /// `1/H` of the layer at height `w` (16.16), for tests and pictures.
    pub fn inverse_hardness(&self, w: i64) -> i64 {
        let last = self.b.len() - 1;
        if w < self.b[0] || w >= self.b[last] {
            return ONE;
        }
        self.inv[self.b.partition_point(|&x| x <= w) - 1]
    }
}

/// The tilt of the stack at a place in blocks, in blocks: the folds where ranges
/// rose (weight `m`, youth `1 - age`), along an axis warped by noise. The far tilt
/// of the draft (bit 2) is out and must stay out (§12.15): a gradient that keeps
/// its direction over more than the margin breaks the locality proof.
pub fn fold_tilt(seed: u64, x: f64, z: f64, m: f64, age: f64) -> f64 {
    if m <= 0.0 {
        return 0.0;
    }
    let s = seed;
    let (wx, wz) = (
        x + 900.0 * gradient_noise(s + 603, x / 9000.0, z / 9000.0),
        z + 900.0 * gradient_noise(s + 604, x / 9000.0, z / 9000.0),
    );
    let (rx, rz) = (0.8 * wx - 0.6 * wz, 0.6 * wx + 0.8 * wz);
    m * (0.3 + 0.7 * age)
        * (1300.0 * gradient_noise(s + 605, rx / 7000.0, rz / 7000.0)
            + 450.0 * gradient_noise(s + 606, wx / 2800.0, wz / 2800.0))
}

/// The prototype's smoothstep.
fn smooth(x: f64) -> f64 {
    let t = clamp01(x);
    t * t * (3.0 - 2.0 * t)
}

/// Faults: long thin lines, a pure function of the 30 km cell they start in (no
/// state, no lock: nine cells of a few hashes each). At a place in blocks, with
/// the node spacing of the level `node` (blocks), the factor on the steepness
/// (0.3 to 0.5 beside a line, else 1) and the throw of the stack across it
/// (blocks, 50 to 300, fading to 0 at both ends and with distance).
///
/// The direction of a line is a hashed vector made unit with a square root, not
/// an angle: no trigonometry in the simulation (§3).
pub fn fault(seed: u64, x: f64, z: f64, node: f64) -> (f64, f64) {
    const CELL: f64 = 30_000.0;
    let (ci, cj) = ((x / CELL).floor() as i64, (z / CELL).floor() as i64);
    let (mut fac, mut throw) = (1.0f64, 0.0f64);
    let mut bend: Option<f64> = None;
    for j in cj - 1..=cj + 1 {
        for i in ci - 1..=ci + 1 {
            let h = hash(seed + 640, i, j);
            if lo01(h) >= 0.6 {
                continue;
            }
            let h2 = hash(seed + 641, i, j);
            let (sx, sz) = ((i as f64 + lo01(h2)) * CELL, (j as f64 + hi01(h2)) * CELL);
            let (vx, vz) = (
                2.0 * hi01(h) - 1.0,
                2.0 * lo01(hash(seed + 647, i, j)) - 1.0,
            );
            let norm = (vx * vx + vz * vz).sqrt().max(1e-9);
            let (ux, uz) = (vx / norm, vz / norm);
            let len = 12_000.0 + 33_000.0 * lo01(hash(seed + 642, i, j));
            let (px, pz) = (x - sx, z - sz);
            let t = (px * ux + pz * uz) / len;
            if !(-0.05..=1.05).contains(&t) {
                continue;
            }
            // Signed distance to the line, which bends.
            // The bend does not depend on the line: made once, when a line is first
            // in reach.
            let bend = *bend.get_or_insert_with(|| {
                900.0 * gradient_noise(seed + 645, x / 4200.0, z / 4200.0)
                    + 250.0 * gradient_noise(seed + 646, x / 1300.0, z / 1300.0)
            });
            let sd = px * uz - pz * ux + bend;
            let d = sd.abs();
            let wd = 220.0f64.max(0.6 * node);
            let taper = smooth(t.min(1.0 - t) * 5.0);
            let f = 0.3 + 0.2 * lo01(hash(seed + 643, i, j));
            fac = fac.min(1.0 - (1.0 - f) * smooth(1.0 - d / wd) * taper);
            let amp = 50.0 + 250.0 * lo01(hash(seed + 644, i, j));
            throw += amp * taper * (smooth((sd + 25.0) / 50.0) - 0.5) * smooth(1.0 - d / 1500.0);
        }
    }
    (fac, throw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layers_are_as_thick_and_as_hard_as_they_are_said_to_be() {
        for seed in [1000u64, 2000, 3000] {
            let s = Stack::new(seed, false);
            assert!(s.layers() > 100, "{} layers", s.layers());
            let (mut soft, mut mid, mut hard) = (0, 0, 0);
            for k in 0..s.layers() {
                let t = s.b[k + 1] - s.b[k];
                assert!((3072..=38_400).contains(&t), "thickness {t}");
                // H >= 0.45 after scaling.
                assert!(s.inv[k] <= MAX_INV && s.inv[k] > 0);
                match s.inv[k] {
                    i if i > ONE * 3 / 2 => soft += 1,
                    i if i < ONE * 3 / 4 => hard += 1,
                    _ => mid += 1,
                }
            }
            assert!(soft > 10 && mid > 10 && hard > 10, "{soft} {mid} {hard}");
        }
    }

    #[test]
    fn the_mean_of_inverse_hardness_over_600_blocks_is_one() {
        // Peaks keep their height: over every scaled stretch the sum of
        // thickness / H is the stretch's own length (up to the clamp at 0.45).
        let s = Stack::new(1000, false);
        let (mut off, mut n) = (0.0f64, 0);
        let mut k = 0;
        while k < s.layers() {
            let (mut len, mut sum) = (0i64, 0i128);
            let a = k;
            while k < s.layers() && len < SCALE_SPAN {
                len += s.b[k + 1] - s.b[k];
                sum += (s.b[k + 1] - s.b[k]) as i128 * s.inv[k] as i128;
                k += 1;
            }
            if k < s.layers() || len >= SCALE_SPAN {
                off = off.max(((sum as f64 / (len as f64 * ONE as f64)) - 1.0).abs());
                n += 1;
            }
            let _ = a;
        }
        assert!(n > 10);
        assert!(off < 0.08, "the worst stretch is {off} off 1");
    }

    /// `R` worked out from its definition, the sum of `dw / H` from 0: layer by
    /// layer, at every boundary of the table, beside it, and past both its ends.
    #[test]
    fn r_is_the_sum_of_the_layers_under_it() {
        let s = Stack::new(2000, false);
        let last = s.b.len() - 1;
        let by_hand = |w: i64| -> i64 {
            // From 0 to `w`, one stretch of one hardness at a time.
            let (from, to, sign) = if w < 0 { (w, 0, -1) } else { (0, w, 1) };
            let overlap = |a: i64, b: i64| (to.min(b) - from.max(a)).max(0);
            let mut sum =
                overlap(i64::MIN / 2, s.b[0]) * ONE + overlap(s.b[last], i64::MAX / 2) * ONE;
            for k in 0..last {
                sum += overlap(s.b[k], s.b[k + 1]) * s.inv[k];
            }
            sign * sum
        };
        for k in 0..=last {
            for d in [-1, 0, 1] {
                let w = s.b[k] + d;
                assert_eq!(s.r(w), by_hand(w), "boundary {k} {d:+}");
            }
        }
        for w in [s.b[0] - 100_000, s.b[last] + 100_000, -1, 0, 1] {
            assert_eq!(s.r(w), by_hand(w), "{w}");
        }
        assert_eq!(s.layer_of(s.b[0] - 1), 0);
        assert_eq!(s.layer_of(s.b[last] + 1) as usize, last + 1);
        assert_eq!(s.layer_of(s.b[7] + 1), 8);
    }

    #[test]
    fn rinv_undoes_r_exactly_and_r_is_strictly_rising() {
        let s = Stack::new(2000, false);
        for k in 0..100_000i64 {
            let w = (hash(5, k, 1) % 40_000_000) as i64 - 20_000_000;
            assert_eq!(s.rinv(s.r(w)), w, "w {w}");
            assert!(s.r(w + 1) > s.r(w));
        }
    }

    #[test]
    fn up_rises_with_the_height_and_with_the_cost_and_never_goes_below_it() {
        let s = Stack::new(3000, false);
        for k in 0..100_000i64 {
            let tilt = (hash(6, k, 0) % 600_000) as i64 - 300_000;
            let h = (hash(6, k, 1) % 2_000_000) as i64 - 500_000;
            let c = (hash(6, k, 2) % 500_000) as i64;
            let u = s.up(tilt, h, c);
            assert!(u >= h);
            assert!(s.up(tilt, h + 37, c) >= u, "rises with h");
            assert!(s.up(tilt, h, c + 29) >= u, "rises with the cost");
            // Two climbs entering at different heights never cross.
            let h2 = h + (hash(6, k, 3) % 100_000) as i64;
            assert!(s.up(tilt, h2, c) >= u);
        }
    }

    #[test]
    fn with_every_hardness_one_a_climb_is_the_plain_one() {
        let s = Stack::new(1000, true);
        for k in 0..10_000i64 {
            let tilt = (hash(7, k, 0) % 600_000) as i64 - 300_000;
            let h = (hash(7, k, 1) % 2_000_000) as i64 - 500_000;
            let c = (hash(7, k, 2) % 500_000) as i64;
            assert_eq!(s.up(tilt, h, c), h + c);
        }
    }

    #[test]
    fn faults_are_a_pure_function_that_exists_and_stays_in_bounds() {
        let (mut near, mut total, mut worst_throw) = (0, 0, 0.0f64);
        for k in 0..20_000i64 {
            let x = (hash(8, k, 0) % 400_000) as f64 - 200_000.0;
            let z = (hash(8, k, 1) % 400_000) as f64 - 200_000.0;
            let (fac, throw) = fault(1000, x, z, 256.0);
            assert_eq!((fac, throw), fault(1000, x, z, 256.0));
            assert!((0.3 - 1e-12..=1.0).contains(&fac), "factor {fac}");
            total += 1;
            near += (fac < 0.999) as i32;
            worst_throw = worst_throw.max(throw.abs());
        }
        // Lines are thin: a few percent of the places lie beside one.
        assert!(
            near > 100 && near * 5 < total,
            "{near} of {total} places beside a fault"
        );
        assert!(worst_throw <= 300.0, "throw {worst_throw}");
        assert!(
            worst_throw > 20.0,
            "no fault throws the stack: {worst_throw}"
        );
    }

    #[test]
    fn the_table_is_the_same_on_every_system() {
        // Pinned: a change here changes the rock of every seed.
        let s = Stack::new(1000, false);
        let probe = [
            s.layers() as i64,
            s.b[0],
            s.b[s.b.len() - 1],
            s.r(0),
            s.r(100 * 256),
            s.rinv(5_000_000_000),
        ];
        assert_eq!(
            probe,
            [261, -1_290_260, 2_323_777, 0, 1_079_388_213, 73_469]
        );
    }
}
