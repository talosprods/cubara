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
pub(crate) const THICKNESS: [i64; 64] = [
    3072, 3198, 3328, 3465, 3606, 3754, 3907, 4067, 4234, 4407, 4587, 4775, 4970, 5173, 5385, 5605,
    5834, 6073, 6322, 6580, 6849, 7129, 7421, 7725, 8041, 8370, 8712, 9068, 9439, 9825, 10227,
    10646, 11081, 11534, 12006, 12497, 13008, 13541, 14094, 14671, 15271, 15896, 16546, 17223,
    17927, 18661, 19424, 20219, 21046, 21907, 22803, 23735, 24706, 25717, 26769, 27864, 29004,
    30190, 31425, 32710, 34048, 35441, 36891, 38400,
];

/// The layers of one seed.
#[derive(Debug, Clone, PartialEq)]
pub struct Stack {
    /// Boundaries, 1/256 block, strictly rising; layer `k` lies in `[b[k], b[k+1])`.
    b: Vec<i64>,
    /// `1/H` of each layer, 16.16.
    inv: Vec<i64>,
    /// Whether each layer is of the hard third: in a canyon's wall its face is
    /// vertical ([`up_cliff`](Self::up_cliff), §12.21.2).
    hard: Vec<bool>,
    /// The edges of the colour bands a giant canyon's rock wears (§12.21.9),
    /// 1/256 block: every edge of a layer, and between them the edges that cut
    /// a thick layer into bands ([`bands`]).
    band: Vec<i64>,
    /// The colour of each band, an index into `cubara_voxel::rock::ROCKS`.
    colour: Vec<u8>,
    /// `R` at each boundary, 1/256 block times 2^16, with `R(0) = 0`.
    r: Vec<i64>,
    /// Where to start looking for the layer of a height ([`Layers`]): no
    /// search, so a climb costs two lookups (the canyons' walls climb at every
    /// column of a wall, §12.21.2).
    by_w: Layers,
    /// The same for a value of `R`.
    by_r: Layers,
    /// Where to start looking for the band of a height.
    by_band: Layers,
}

/// The layer holding a value, found without a search: per bucket of `2^shift`
/// from `start`, the layer holding the bucket's first value. A bucket is no
/// longer than the thinnest layer, so it holds at most one boundary: the layer
/// is the bucket's, or the next one.
#[derive(Debug, Clone, PartialEq)]
struct Layers {
    start: i64,
    shift: u32,
    first: Vec<u16>,
}

impl Layers {
    /// For boundaries `at`, strictly rising: the largest `k` with `at[k] <= v`
    /// is [`find`](Self::find)`(at, v)` for every `v` in `[at[0], at[last])`.
    fn new(at: &[i64]) -> Self {
        let thinnest = at.windows(2).map(|w| w[1] - w[0]).min().expect("layers");
        // The largest power of two no longer than the thinnest layer.
        let shift = 63 - thinnest.leading_zeros();
        let start = at[0];
        let buckets = ((at[at.len() - 1] - start) >> shift) as usize + 1;
        let mut first = Vec::with_capacity(buckets);
        let mut k = 0usize;
        for i in 0..buckets {
            let v = start + ((i as i64) << shift);
            while k + 2 < at.len() && at[k + 1] <= v {
                k += 1;
            }
            first.push(u16::try_from(k).expect("fewer than 65,536 layers"));
        }
        Self {
            start,
            shift,
            first,
        }
    }

    /// The largest `k` with `at[k] <= v`, for `v` in `[at[0], at[last])`.
    #[inline]
    fn find(&self, at: &[i64], v: i64) -> usize {
        let k = self.first[((v - self.start) >> self.shift) as usize] as usize;
        if v >= at[k + 1] {
            k + 1
        } else {
            k
        }
    }
}

/// **The colour bands of a stack whose layers' edges are `b`** (§12.21.9), as
/// their edges and their colours. From the bottom up, each layer is laid with
/// the canyons' colours in their order, going on where the layer under
/// it stopped: as many as come nearest its thickness, at least one, stretched
/// or squeezed together to fill it. So a layer's edge -- the edge of a cliff or
/// a bench -- is always a band's edge, thick bands lie beside thin ones as they
/// do in `BANDS`, and two that touch never look alike.
fn bands(b: &[i64]) -> (Vec<i64>, Vec<u8>) {
    use cubara_voxel::rock::{BANDS, COLOURS};
    let (mut edges, mut colours) = (vec![b[0]], Vec::new());
    let mut next = 0usize;
    for layer in b.windows(2) {
        let thick = layer[1] - layer[0];
        let (mut n, mut sum) = (1, BANDS[next] * 256);
        loop {
            let more = sum + BANDS[(next + n) % COLOURS] * 256;
            if (more - thick).abs() >= (sum - thick).abs() {
                break;
            }
            (n, sum) = (n + 1, more);
        }
        let mut laid = 0;
        for _ in 0..n {
            laid += BANDS[next] * 256;
            edges.push(layer[0] + thick * laid / sum);
            colours.push(next as u8);
            next = (next + 1) % COLOURS;
        }
    }
    (edges, colours)
}

impl Stack {
    /// The stack of a seed. With `hardness_one` every layer has `H = 1`: the plain
    /// world (a test that proves the machinery adds nothing of its own).
    pub fn new(seed: u64, hardness_one: bool) -> Self {
        Self::with_top(seed, hardness_one, 2.8)
    }

    /// The stack with the hardest layers' hardness `top` instead of 2.8. The
    /// layers, their edges and their classes are the same.
    pub fn with_top(seed: u64, hardness_one: bool, top: f64) -> Self {
        let span = ((top - 1.6) * 65_536.0) as i64;
        let layer = |i: i64| -> (i64, i64, bool) {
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
                104_858 + ((span * v) >> 32)
            };
            (t, (ONE << 16) / hh, !hardness_one && class >= 0xAAAA_AAAA)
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
        let mut hard = Vec::new();
        for l in &layers {
            b.push(b.last().unwrap() + l.0);
            inv.push(l.1);
            hard.push(l.2);
            r.push(r.last().unwrap() + l.0 * l.1);
        }
        // R(0) = 0 by shifting.
        let k = b.partition_point(|&x| x <= 0) - 1;
        let r0 = r[k] + (0 - b[k]) * inv[k];
        for v in r.iter_mut() {
            *v -= r0;
        }
        let (by_w, by_r) = (Layers::new(&b), Layers::new(&r));
        let (band, colour) = bands(&b);
        let by_band = Layers::new(&band);
        Self {
            b,
            inv,
            hard,
            band,
            colour,
            r,
            by_w,
            by_r,
            by_band,
        }
    }

    /// `R(w)` for a height within the stack `w` (1/256 block): strictly rising.
    pub fn r(&self, w: i64) -> i64 {
        if w <= self.b[0] {
            return self.r[0] + (w - self.b[0]) * ONE;
        }
        let last = self.b.len() - 1;
        if w >= self.b[last] {
            return self.r[last] + (w - self.b[last]) * ONE;
        }
        let k = self.by_w.find(&self.b, w);
        self.r[k] + (w - self.b[k]) * self.inv[k]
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
        let k = self.by_r.find(&self.r, p);
        self.b[k] + (p - self.r[k]) / self.inv[k]
    }

    /// The real `w` at which `R(w) = p`, rounded up: what the least rise of a
    /// climb ending on a boundary is worked out with ([`min_rise`](Self::min_rise)).
    fn rinv_ceil(&self, p: i64) -> i64 {
        let ceil_div = |a: i64, d: i64| -(-a).div_euclid(d);
        if p <= self.r[0] {
            return self.b[0] + ceil_div(p - self.r[0], ONE);
        }
        let last = self.r.len() - 1;
        if p >= self.r[last] {
            return self.b[last] + ceil_div(p - self.r[last], ONE);
        }
        let k = self.by_r.find(&self.r, p);
        self.b[k] + ceil_div(p - self.r[k], self.inv[k])
    }

    /// **The least a climb of `cost` rises anywhere in the stack** (1/256
    /// block): `up(tilt, h, cost) - h` is at least this for every `tilt` and
    /// `h`. Exact: the rise is a piecewise linear function of where the climb
    /// starts, least where it starts or ends on a boundary, and beyond the table
    /// the rock is uniform (a rise of `cost`).
    pub fn min_rise(&self, cost: i64) -> i64 {
        let c = cost << 16;
        let mut least = cost;
        for k in 0..self.b.len() {
            // Starting on a boundary.
            least = least.min(self.rinv(self.r[k] + c) - self.b[k]);
            // Ending on one: from the real `w` with `R(w) = R(b) - c`.
            least = least.min(self.b[k] - self.rinv_ceil(self.r[k] - c));
        }
        least
    }

    /// **The least a climb of `cost` rises from any start `w` in `[lo, hi]`**
    /// (heights within the stack, 1/256 block): exact. The rise is a floored
    /// piecewise linear function of the start, so it is least at the ends of
    /// the range or next to a corner inside it: where the climb starts on a
    /// boundary, or ends on one.
    pub fn min_rise_in(&self, lo: i64, hi: i64, cost: i64) -> i64 {
        let c = cost << 16;
        let rise = |w: i64| self.rinv(self.r(w) + c) - w;
        let mut least = rise(lo).min(rise(hi));
        let last = self.b.len() - 1;
        // Starting on a boundary inside the range, and a unit either side.
        let mut k = if lo < self.b[0] {
            0
        } else if lo >= self.b[last] {
            last + 1
        } else {
            self.by_w.find(&self.b, lo) + 1
        };
        while k <= last && self.b[k] <= hi {
            for w in [self.b[k] - 1, self.b[k], self.b[k] + 1] {
                if (lo..=hi).contains(&w) {
                    least = least.min(rise(w));
                }
            }
            k += 1;
        }
        // Ending on one: the ends of the climbs from the range run from
        // `rinv(r(lo) + c)` to `rinv(r(hi) + c)`.
        let (elo, ehi) = (self.rinv(self.r(lo) + c), self.rinv(self.r(hi) + c));
        let mut k = if elo < self.b[0] {
            0
        } else if elo >= self.b[last] {
            last + 1
        } else {
            self.by_w.find(&self.b, elo) + 1
        };
        while k <= last && self.b[k] <= ehi {
            let w = self.rinv(self.r[k] - c);
            for w in [w - 1, w, w + 1] {
                if (lo..=hi).contains(&w) {
                    least = least.min(rise(w));
                }
            }
            k += 1;
        }
        least
    }

    /// **The most cost a rise of `rise` needs anywhere in the stack** (1/256
    /// block): `up(tilt, h, c) >= h + rise` for every `tilt` and `h` once `c` is
    /// at least this. Exact: `R(w + rise) - R(w)` is piecewise linear in `w`
    /// with its corners where `w` or `w + rise` is a boundary, and beyond the
    /// table the rock is uniform (a cost of `rise`).
    pub fn max_cost(&self, rise: i64) -> i64 {
        let mut most = rise << 16;
        for &b in &self.b {
            most = most.max(self.r(b + rise) - self.r(b));
            most = most.max(self.r(b) - self.r(b - rise));
        }
        // Rounded up: the climb reaches `w + rise` once `R(w) + c` does.
        -(-most).div_euclid(ONE)
    }

    /// The softest any layer is: `1/H` at most this, 16.16. A climb of cost
    /// `c` rises at least `c * 2^16 / max_inverse()` anywhere.
    pub fn max_inverse(&self) -> i64 {
        *self.inv.iter().max().expect("layers")
    }

    /// The least and the most a block of height costs anywhere, 16.16: in the hardest and
    /// the softest layer, or in the plain rock beyond the table.
    pub fn inverses(&self) -> [i64; 2] {
        let all = || self.inv.iter().copied().chain([ONE]);
        [all().min().unwrap_or(ONE), all().max().unwrap_or(ONE)]
    }

    /// Where a climb of `cost` (1/256 block of the plain world) from height `h`
    /// ends, in the stack tilted by `tilt` (all 1/256 block). Never below `h`;
    /// rises with `h` and with `cost`.
    pub fn up(&self, tilt: i64, h: i64, cost: i64) -> i64 {
        h.max(tilt + self.rinv(self.r(h - tilt) + (cost << 16)))
    }

    /// **A canyon's wall** (§12.21.2): the climb of [`up`](Self::up), but a
    /// hard layer's face is vertical. A climb that comes into a hard layer
    /// stands at its top, so the layer is a cliff as tall as it is thick, and
    /// the run it would have climbed is a ledge on its top: `T / (s * H)`
    /// blocks wide, on every hard layer (the owner's combination of cliffs
    /// and ledges, approved on 2026-12-22). A vertical face is also no stair:
    /// one of `s * H` is, along bearings near the grid's, where it is under
    /// some 5 blocks a block. Never below `up`, so every bound of the plain
    /// climb holds for it; rises with `h` and with `cost`; the same as `up`
    /// where no layer is hard.
    pub fn up_cliff(&self, tilt: i64, h: i64, cost: i64) -> i64 {
        h.max(tilt + self.rinv_cliff(self.r(h - tilt) + (cost << 16)))
    }

    /// [`rinv`](Self::rinv), but a value of `R` inside a hard layer gives the
    /// layer's top: one lookup, as `rinv`.
    fn rinv_cliff(&self, p: i64) -> i64 {
        let last = self.r.len() - 1;
        if p <= self.r[0] || p >= self.r[last] {
            return self.rinv(p);
        }
        let k = self.by_r.find(&self.r, p);
        if self.hard[k] {
            self.b[k + 1]
        } else {
            self.b[k] + (p - self.r[k]) / self.inv[k]
        }
    }

    /// What a canyon's wall standing at `h` within the stack climbs there
    /// (§12.21.2): `None` on a hard layer's top (a ledge: the cliff climb
    /// stands there, never inside the layer), else `1/H` of the layer holding
    /// `h` (16.16; beyond the table, hardness 1).
    pub fn wall_slope_at(&self, h: i64) -> Option<i64> {
        let last = self.b.len() - 1;
        if h < self.b[0] || h > self.b[last] {
            return Some(ONE);
        }
        let k = if h == self.b[last] {
            last
        } else {
            self.by_w.find(&self.b, h)
        };
        if h == self.b[k] && k > 0 && self.hard[k - 1] {
            return None;
        }
        Some(if k == last { ONE } else { self.inv[k] })
    }

    /// What a climb from `from` pays to cross the hard layer whose top is `h` (both
    /// within the stack; a cost as [`up`](Self::up) takes it): the run that is its
    /// ledge ([`up_cliff`](Self::up_cliff)). Less than the whole layer's where the
    /// climb starts inside it, and 0 where `h` is no hard layer's top.
    pub fn ledge_run(&self, from: i64, h: i64) -> i64 {
        match self.b.binary_search(&h) {
            Ok(k) if k > 0 && self.hard[k - 1] => {
                (self.r[k] - self.r(from.clamp(self.b[k - 1], h))) >> 16
            }
            _ => 0,
        }
    }

    /// The hard layer holding the height `w` within the stack, as `[from, to)`
    /// (1/256 block), if `w` lies in one.
    pub fn hard_layer_at(&self, w: i64) -> Option<(i64, i64)> {
        let last = self.b.len() - 1;
        if w < self.b[0] || w >= self.b[last] {
            return None;
        }
        let k = self.b.partition_point(|&x| x <= w) - 1;
        self.hard[k].then(|| (self.b[k], self.b[k + 1]))
    }

    /// **The colour of the rock at height `w` within the stack** (1/256
    /// block; §12.21.9): its band's, an index into
    /// `cubara_voxel::rock::ROCKS`. One lookup. Beyond the stack's ends, the
    /// end band's.
    #[inline]
    pub fn colour_at(&self, w: i64) -> usize {
        self.colour[self.band_of(w)] as usize
    }

    /// The colour band of the height `w` within the stack as `[from, to)`
    /// (1/256 block) and the colour it wears: what a far wall is cut into
    /// ([`colour_at`](Self::colour_at) for every height of it).
    pub fn band_at(&self, w: i64) -> (i64, i64, usize) {
        let k = self.band_of(w);
        (self.band[k], self.band[k + 1], self.colour[k] as usize)
    }

    /// The band holding `w`, the end bands beyond the stack's ends.
    #[inline]
    fn band_of(&self, w: i64) -> usize {
        let last = self.band.len() - 1;
        self.by_band
            .find(&self.band, w.clamp(self.band[0], self.band[last] - 1))
    }

    /// The edges of the bands, 1/256 block, strictly rising: what the world's
    /// beds are laid between (`worldgen::layers`).
    pub(crate) fn band_edges(&self) -> &[i64] {
        &self.band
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

/// The cells faults start in, blocks: a place reads the lines of its own cell
/// and the eight round it.
pub const FAULT_CELL: f64 = 30_000.0;

/// The farthest the bend moves a fault from its straight line, blocks: the
/// most [`fault_bend`] can be.
pub const FAULT_BEND: f64 = 900.0 + 250.0;

/// The farthest from its (bent) line a fault throws the stack, blocks.
pub const FAULT_REACH: f64 = 1500.0;

/// How far to either side of its line the throw of a fault goes from the one side's to the
/// other's, blocks.
const FAULT_STEP: f64 = 25.0;

/// One fault line: a pure function of the [`FAULT_CELL`] it starts in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaultLine {
    seed: u64,
    /// The cell it starts in.
    pub cell: (i64, i64),
    sx: f64,
    sz: f64,
    ux: f64,
    uz: f64,
    len: f64,
}

impl FaultLine {
    /// The line that starts in cell `(i, j)`, if one does.
    pub fn of_cell(seed: u64, i: i64, j: i64) -> Option<FaultLine> {
        let h = hash(seed + 640, i, j);
        if lo01(h) >= 0.6 {
            return None;
        }
        let h2 = hash(seed + 641, i, j);
        let (sx, sz) = (
            (i as f64 + lo01(h2)) * FAULT_CELL,
            (j as f64 + hi01(h2)) * FAULT_CELL,
        );
        let (vx, vz) = (
            2.0 * hi01(h) - 1.0,
            2.0 * lo01(hash(seed + 647, i, j)) - 1.0,
        );
        let norm = (vx * vx + vz * vz).sqrt().max(1e-9);
        let (ux, uz) = (vx / norm, vz / norm);
        let len = 12_000.0 + 33_000.0 * lo01(hash(seed + 642, i, j));
        Some(FaultLine {
            seed,
            cell: (i, j),
            sx,
            sz,
            ux,
            uz,
            len,
        })
    }

    /// The throw across it, blocks, 50 to 300 (hashed when asked: most lines a
    /// place reads do not reach it).
    pub fn amp(&self) -> f64 {
        50.0 + 250.0 * lo01(hash(self.seed + 644, self.cell.0, self.cell.1))
    }

    /// How far along the line a place lies (0 at its start, 1 at its end), if
    /// the line reaches it there (from 0.05 before its start to 0.05 past its
    /// end).
    pub fn along(&self, x: f64, z: f64) -> Option<f64> {
        let (px, pz) = (x - self.sx, z - self.sz);
        let t = (px * self.ux + pz * self.uz) / self.len;
        (-0.05..=1.05).contains(&t).then_some(t)
    }

    /// The signed distance from a place to the line, which bends by `bend`
    /// ([`fault_bend`] at the place), blocks.
    pub fn across(&self, x: f64, z: f64, bend: f64) -> f64 {
        let (px, pz) = (x - self.sx, z - self.sz);
        px * self.uz - pz * self.ux + bend
    }

    /// Whether the line can throw the stack anywhere in the box `[lo, hi]`
    /// (blocks), with any bend: somewhere in it the line reaches along, and
    /// its straight line passes within [`FAULT_REACH`] and [`FAULT_BEND`].
    /// Both are linear in the place, so the box's corners decide.
    pub fn may_reach(&self, lo: [f64; 2], hi: [f64; 2]) -> bool {
        let corners = [
            (lo[0], lo[1]),
            (hi[0], lo[1]),
            (lo[0], hi[1]),
            (hi[0], hi[1]),
        ];
        let t =
            corners.map(|(x, z)| ((x - self.sx) * self.ux + (z - self.sz) * self.uz) / self.len);
        let sd = corners.map(|(x, z)| self.across(x, z, 0.0));
        let (tlo, thi) = (
            t.iter().copied().fold(f64::MAX, f64::min),
            t.iter().copied().fold(f64::MIN, f64::max),
        );
        let (slo, shi) = (
            sd.iter().copied().fold(f64::MAX, f64::min),
            sd.iter().copied().fold(f64::MIN, f64::max),
        );
        let near = if slo <= 0.0 && shi >= 0.0 {
            0.0
        } else {
            slo.abs().min(shi.abs())
        };
        tlo <= 1.05 && thi >= -0.05 && near <= FAULT_REACH + FAULT_BEND
    }

    /// How far the line tapers off at `t` along it ([`along`](Self::along)).
    fn taper(t: f64) -> f64 {
        smooth(t.min(1.0 - t) * 5.0)
    }

    /// How far up the step of the throw a place `sd` blocks across the line is: a half under
    /// its middle on the one side, a half over it on the other, and all between within
    /// [`FAULT_STEP`] blocks of the line.
    fn step(sd: f64) -> f64 {
        smooth((sd + FAULT_STEP) / (2.0 * FAULT_STEP)) - 0.5
    }

    /// The throw of the stack across the line at a place `t` along it and `sd`
    /// across it, blocks, its [`amp`](Self::amp) being `amp`.
    pub fn throw(amp: f64, t: f64, sd: f64) -> f64 {
        Self::throw_at(amp, t, sd, Self::step(sd))
    }

    /// The same if the place were `step` up the step.
    fn throw_at(amp: f64, t: f64, sd: f64, step: f64) -> f64 {
        amp * Self::taper(t) * step * smooth(1.0 - sd.abs() / FAULT_REACH)
    }

    /// Whether a place in fault cell `cell` reads the line: from its own cell and the eight
    /// round it.
    fn is_read_from(&self, cell: (i64, i64)) -> bool {
        (self.cell.0 - cell.0).abs() <= 1 && (self.cell.1 - cell.1).abs() <= 1
    }

    /// The line's lowest factor on the steepness, at `t` along it and `sd`
    /// across, with the node spacing of the level `node`, blocks.
    fn factor(&self, t: f64, sd: f64, node: f64) -> f64 {
        let d = sd.abs();
        let wd = 220.0f64.max(0.6 * node);
        let f = 0.3 + 0.2 * lo01(hash(self.seed + 643, self.cell.0, self.cell.1));
        1.0 - (1.0 - f) * smooth(1.0 - d / wd) * Self::taper(t)
    }
}

/// The faults that can throw the rock somewhere in `[lo, hi]`, blocks, in the order
/// a place reads them, each with its throw.
pub(crate) fn faults_over(seed: u64, lo: [i32; 2], hi: [i32; 2]) -> Vec<(FaultLine, f64)> {
    let fc = |v: i32| (f64::from(v) / FAULT_CELL).floor() as i64;
    let mut faults = Vec::new();
    // A column reads the lines of its own cell of faults and the eight round it,
    // these in the order the rock's `fault` reads them.
    for j in fc(lo[1]) - 1..=fc(hi[1]) + 1 {
        for i in fc(lo[0]) - 1..=fc(hi[0]) + 1 {
            if let Some(line) = FaultLine::of_cell(seed, i, j) {
                if line.may_reach(lo.map(f64::from), hi.map(f64::from)) {
                    faults.push((line, line.amp()));
                }
            }
        }
    }
    faults
}

/// **The side of the faults that a column lies on.** A fault throws the rock by 50 to 300
/// blocks within 50. Who mixes places on both sides of one, each as it stands in the layers
/// under itself, finds them as far apart as that where the land is flat; so he has to see them
/// all in the rock as it lies on his own side ([`moved`](Self::moved)).
pub(crate) struct Side<'a> {
    seed: u64,
    at: [f64; 2],
    reach: f64,
    /// Each line that throws the rock round the column in two ways, its throw, and how far up
    /// the step the column is; 0 for a line that the column does not read.
    lines: Vec<(&'a FaultLine, f64, f64)>,
}

impl<'a> Side<'a> {
    /// The faults to find the side of any column of `[min, max]` by, for places at most
    /// `reach` blocks away.
    pub fn faults(seed: u64, min: [i32; 2], max: [i32; 2], reach: f64) -> Vec<(FaultLine, f64)> {
        let far = reach.ceil() as i32;
        faults_over(seed, min.map(|v| v - far), max.map(|v| v + far))
    }

    /// That of column `(x, z)` at the faults `all` of the area round it, for places at most
    /// `reach` blocks away. `None` where every fault throws the rock there in one way.
    pub fn of(
        seed: u64,
        all: &'a [(FaultLine, f64)],
        (x, z): (f64, f64),
        reach: f64,
    ) -> Option<Side<'a>> {
        if all.is_empty() {
            return None;
        }
        // (The bend goes over by less than 0.7 of a block a block, `fault_bend`.)
        let near = FAULT_STEP + 1.7 * reach;
        let cell = |x: f64, z: f64| {
            let of = |v: f64| (v / FAULT_CELL).floor() as i64;
            (of(x), of(z))
        };
        let own = cell(x, z);
        // Some lines end at a cell's edge, for who lies beyond it does not read them.
        let at_an_edge = cell(x - reach, z - reach) != own || cell(x + reach, z + reach) != own;
        let mut bend = None;
        let mut lines = Vec::new();
        for (line, amp) in all {
            let straight = line.across(x, z, 0.0).abs();
            let far = if at_an_edge { FAULT_REACH + near } else { near };
            if straight > FAULT_BEND + far {
                continue;
            }
            let bend = *bend.get_or_insert_with(|| fault_bend(seed, x, z));
            let sd = line.across(x, z, bend);
            if sd.abs() > far {
                continue;
            }
            let step = if line.is_read_from(own) {
                FaultLine::step(sd)
            } else {
                0.0
            };
            lines.push((line, *amp, step));
        }
        (!lines.is_empty()).then_some(Side {
            seed,
            at: [x, z],
            reach,
            lines,
        })
    }

    /// How much higher the rock at `(x, z)` would lie if the place were on the column's side,
    /// blocks: exactly 0 where it is.
    pub fn moved(&self, x: f64, z: f64) -> f64 {
        let (dx, dz) = (x - self.at[0], z - self.at[1]);
        if dx * dx + dz * dz > self.reach * self.reach {
            return 0.0;
        }
        let cell = |v: f64| (v / FAULT_CELL).floor() as i64;
        let own = (cell(x), cell(z));
        let bend = fault_bend(self.seed, x, z);
        let of = |&(line, amp, step): &(&FaultLine, f64, f64)| {
            let Some(t) = line.along(x, z) else {
                return 0.0;
            };
            let sd = line.across(x, z, bend);
            let its = if line.is_read_from(own) {
                FaultLine::step(sd)
            } else {
                0.0
            };
            FaultLine::throw_at(amp, t, sd, step - its)
        };
        self.lines.iter().map(of).sum()
    }
}

/// How far the faults bend from their straight lines at a place, blocks: one
/// field for every line.
pub fn fault_bend(seed: u64, x: f64, z: f64) -> f64 {
    900.0 * gradient_noise(seed + 645, x / 4200.0, z / 4200.0)
        + 250.0 * gradient_noise(seed + 646, x / 1300.0, z / 1300.0)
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
    let (ci, cj) = (
        (x / FAULT_CELL).floor() as i64,
        (z / FAULT_CELL).floor() as i64,
    );
    let (mut fac, mut throw) = (1.0f64, 0.0f64);
    let mut bend: Option<f64> = None;
    for j in cj - 1..=cj + 1 {
        for i in ci - 1..=ci + 1 {
            let Some(line) = FaultLine::of_cell(seed, i, j) else {
                continue;
            };
            let Some(t) = line.along(x, z) else {
                continue;
            };
            // Farther off the straight line than any bend brings within reach (with
            // room to spare), a line has no factor and no throw: the bend's two
            // noises are not asked for.
            if line.across(x, z, 0.0).abs() > 1.5 * FAULT_BEND + FAULT_REACH.max(0.6 * node) {
                continue;
            }
            // Signed distance to the line, which bends.
            // The bend does not depend on the line: made once, when a line is first
            // in reach.
            let bend = *bend.get_or_insert_with(|| fault_bend(seed, x, z));
            let sd = line.across(x, z, bend);
            fac = fac.min(line.factor(t, sd, node));
            throw += FaultLine::throw(line.amp(), t, sd);
        }
    }
    (fac, throw)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A canyon's rock wears the palette in bands inside its layers**
    /// (§12.21.9): the bands tile the stack, every edge of a layer is an edge
    /// of a band, two that touch never wear one colour, all colours come back,
    /// thick lies beside thin, and there are about eight to 160 blocks, as in
    /// the picture the owner chose from. Beyond the ends, the end bands'.
    #[test]
    fn a_layer_is_cut_into_bands_of_the_palette() {
        use cubara_voxel::rock;
        for seed in [1u64, 1000, 4000] {
            let s = Stack::new(seed, false);
            let (first, end) = (s.b[0], s.b[s.b.len() - 1]);
            let (mut w, mut edges, mut worn) = (first, vec![first], Vec::new());
            while w < end {
                let (from, to, colour) = s.band_at(w);
                assert!(
                    from == w && w < to,
                    "seed {seed}: the band of {w}: {from}..{to}"
                );
                for at in [from, from + 1, (from + to) / 2, to - 1] {
                    assert_eq!(s.colour_at(at), colour, "seed {seed}, height {at}");
                    assert_eq!(s.band_at(at), (from, to, colour));
                }
                assert_ne!(worn.last(), Some(&colour), "seed {seed}: two alike at {w}");
                edges.push(to);
                worn.push(colour);
                w = to;
            }
            assert_eq!(w, end);
            for edge in &s.b {
                assert!(
                    edges.binary_search(edge).is_ok(),
                    "seed {seed}: no band ends at {edge}"
                );
            }
            for k in 0..rock::COLOURS {
                assert!(worn.contains(&k), "seed {seed}: no band wears {k}");
            }
            let mut thick: Vec<i64> = edges.windows(2).map(|e| e[1] - e[0]).collect();
            thick.sort_unstable();
            let n = thick.len();
            assert!(
                thick[0] >= 8 * 256 && thick[n - 1] <= 52 * 256,
                "{:?}",
                (thick[0], thick[n - 1])
            );
            assert!(
                thick[9 * n / 10] >= 2 * thick[n / 10],
                "seed {seed}: bands of one thickness"
            );
            let to_160 = n as f64 * 160.0 * 256.0 / (end - first) as f64;
            assert!(
                (7.0..=9.0).contains(&to_160),
                "seed {seed}: {to_160} bands to 160 blocks"
            );
            assert_eq!(s.colour_at(i64::MIN / 2), worn[0]);
            assert_eq!(s.colour_at(i64::MAX / 2), worn[n - 1]);
        }
    }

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
    fn a_cliff_climb_never_stands_inside_a_hard_layer() {
        // §12.21.2: a canyon's wall stands below a hard layer or on its top,
        // never inside it; it is never below the plain climb, and is the plain
        // climb wherever that does not end in a hard layer.
        let s = Stack::new(3000, false);
        let (mut snapped, mut kept) = (0, 0);
        for k in 0..100_000i64 {
            let tilt = (hash(8, k, 0) % 600_000) as i64 - 300_000;
            let h = (hash(8, k, 1) % 2_000_000) as i64 - 500_000;
            let c = (hash(8, k, 2) % 500_000) as i64;
            let (plain, cliff) = (s.up(tilt, h, c), s.up_cliff(tilt, h, c));
            // On a hard layer's top, which may be the foot of another.
            if let Some((from, _)) = s.hard_layer_at(cliff - tilt) {
                assert_eq!(from, cliff - tilt, "{tilt} {h} {c}: inside a hard layer");
            }
            match s.hard_layer_at(plain - tilt) {
                Some((_, top)) => {
                    assert_eq!(cliff, tilt + top, "{tilt} {h} {c}: not the layer's top");
                    snapped += 1;
                }
                None => {
                    assert_eq!(cliff, plain, "{tilt} {h} {c}");
                    kept += 1;
                }
            }
            assert!(s.up_cliff(tilt, h + 37, c) >= cliff, "rises with h");
            assert!(s.up_cliff(tilt, h, c + 29) >= cliff, "rises with the cost");
        }
        // Both happen often: a third of the layers are hard.
        assert!(snapped > 10_000 && kept > 10_000, "{snapped} {kept}");
        // The hard ones are the hard third: a third of the layers, and the
        // hardest (the scaling moves `H`, so by the mean of `1/H`).
        let n = s.hard.iter().filter(|&&h| h).count();
        assert!(
            n * 4 > s.layers() && n * 5 < s.layers() * 2,
            "{n} hard of {}",
            s.layers()
        );
        let mean = |hard: bool| {
            let v: Vec<i64> = (0..s.layers())
                .filter(|&k| s.hard[k] == hard)
                .map(|k| s.inv[k])
                .collect();
            v.iter().sum::<i64>() / v.len() as i64
        };
        assert!(
            mean(true) * 2 < mean(false),
            "1/H {} against {}",
            mean(true),
            mean(false)
        );
        // And with no hard layer it is the plain climb.
        let one = Stack::new(3000, true);
        for k in 0..10_000i64 {
            let (tilt, h, c) = (hash(9, k, 0) as i64 % 1000, hash(9, k, 1) as i64 % 1000, k);
            assert_eq!(one.up_cliff(tilt, h, c), one.up(tilt, h, c));
        }
    }

    #[test]
    fn a_wall_climbs_rs_slope_but_stands_flat_on_a_ledge() {
        // §12.21.2, what covers a wall: the slope a wall climbs at a height is
        // `R`'s own there (1/H of the rock above the height), but on a hard
        // layer's top, where the cliff climb stands flat (a ledge). Asked at
        // every boundary and either side of it, and at heights spread over
        // the table and beyond it.
        let s = Stack::new(3000, false);
        let mut at: Vec<i64> = s.b.iter().flat_map(|&b| [b - 1, b, b + 1]).collect();
        at.extend((0..20_000i64).map(|k| (hash(10, k, 0) % 4_000_000) as i64 - 1_500_000));
        let (mut ledges, mut slopes) = (0, 0);
        for h in at {
            let ledge = s.hard_layer_at(h - 1).is_some_and(|(_, top)| top == h);
            match s.wall_slope_at(h) {
                None => {
                    assert!(ledge, "{h}: flat off a ledge");
                    ledges += 1;
                }
                Some(inv) => {
                    assert!(!ledge, "{h}: a ledge that climbs");
                    assert_eq!(inv, s.r(h + 1) - s.r(h), "{h}: not R's slope");
                    slopes += 1;
                }
            }
        }
        assert!(
            ledges * 4 > s.layers() && slopes > 20_000,
            "{ledges} {slopes}"
        );
        // With no hard layer there is no ledge, and the rock is of hardness 1.
        let one = Stack::new(3000, true);
        for h in (-1_500_000..2_500_000).step_by(997) {
            assert_eq!(one.wall_slope_at(h), Some(ONE), "{h}");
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

    /// **Whoever looks across a fault from one side of it sees the rock there as it lies on
    /// his own side** ([`Side`]): over the breadth of a fit the throw then goes over as
    /// gently as a fault fades, not by the 50 to 300 blocks of the step. Where a line steps,
    /// and at the edge of a cell beyond which no column reads it.
    #[test]
    fn a_place_across_a_fault_lies_in_the_rock_of_the_looker() {
        const REACH: f64 = 52.8;
        let (mut worst, mut stepped, mut cut) = (0.0f64, 0, 0);
        for seed in [1000u64, 1, 2, 4000] {
            let throw = |[x, z]: [f64; 2]| fault(seed, x, z, 32.0).1;
            for (i, j) in (-3..=3).flat_map(|i| (-3..=3).map(move |j| (i, j))) {
                let Some(line) = FaultLine::of_cell(seed, i, j) else {
                    continue;
                };
                // The line itself, bent, and where along it the columns stop reading it.
                let on = |t: f64| {
                    let (px, pz) = (
                        line.sx + line.ux * t * line.len,
                        line.sz + line.uz * t * line.len,
                    );
                    let mut off = 0.0;
                    for _ in 0..30 {
                        off = -fault_bend(seed, px + line.uz * off, pz - line.ux * off);
                    }
                    [px + line.uz * off, pz - line.ux * off]
                };
                let read = |[x, z]: [f64; 2]| {
                    let cell = |v: f64| (v / FAULT_CELL).floor() as i64;
                    line.is_read_from((cell(x), cell(z)))
                };
                let mut spots: Vec<[f64; 2]> = (1..10).map(|k| on(k as f64 / 10.0)).collect();
                for k in 0..200 {
                    let (mut a, mut b) = (k as f64 / 200.0, (k + 1) as f64 / 200.0);
                    if read(on(a)) == read(on(b)) {
                        continue;
                    }
                    for _ in 0..40 {
                        let half = (a + b) / 2.0;
                        if read(on(half)) == read(on(a)) {
                            a = half;
                        } else {
                            b = half;
                        }
                    }
                    // (The step is there too: beside it the edge is alone.)
                    let [x, z] = on(a);
                    spots.extend([-600.0, 0.0, 600.0].map(|d| [x + line.uz * d, z - line.ux * d]));
                    cut += 1;
                }
                for [px, pz] in spots {
                    for k in 0..240i64 {
                        let near = |salt: i64, far: f64| (hi01(hash(9, k, salt)) - 0.5) * 2.0 * far;
                        let (cx, cz) = (px + near(1, 120.0), pz + near(2, 120.0));
                        let n = [cx + near(3, REACH), cz + near(4, REACH)];
                        if (n[0] - cx).powi(2) + (n[1] - cz).powi(2) > REACH * REACH {
                            continue;
                        }
                        let at = [cx, cz].map(|v| v.floor() as i32);
                        let all = Side::faults(seed, at, at.map(|v| v + 1), REACH);
                        let side = Side::of(seed, &all, (cx, cz), REACH);
                        let moved = side.map_or(0.0, |side| side.moved(n[0], n[1]));
                        let (own, its) = (throw([cx, cz]), throw(n));
                        worst = worst.max((own - (its + moved)).abs());
                        stepped += usize::from((own - its).abs() > 60.0);
                    }
                }
            }
        }
        println!(
            "at most {worst:.1} blocks apart; {stepped} pairs over 60 without; {cut} cut lines"
        );
        assert!(worst < 20.0, "the rock steps by {worst} blocks still");
        assert!(stepped > 1000, "only {stepped} pairs lie across a step");
        assert!(cut > 3, "only {cut} lines end at the edge of a cell");
    }

    #[test]
    fn the_lookup_finds_the_layer_the_search_finds() {
        // The tables (`Layers`) against the binary search they replaced, on
        // every boundary, one either side of it, and random heights.
        for (seed, one) in [(1000u64, false), (2000, false), (3000, false), (4000, true)] {
            let s = Stack::new(seed, one);
            let r_searched = |w: i64| {
                if w <= s.b[0] || w >= s.b[s.b.len() - 1] {
                    return s.r(w);
                }
                let k = s.b.partition_point(|&x| x <= w) - 1;
                s.r[k] + (w - s.b[k]) * s.inv[k]
            };
            let rinv_searched = |p: i64| {
                if p <= s.r[0] || p >= s.r[s.r.len() - 1] {
                    return s.rinv(p);
                }
                let k = s.r.partition_point(|&x| x <= p) - 1;
                s.b[k] + (p - s.r[k]) / s.inv[k]
            };
            let mut probes: Vec<i64> = Vec::new();
            for k in 0..s.b.len() {
                probes.extend([s.b[k] - 1, s.b[k], s.b[k] + 1]);
            }
            for k in 0..20_000i64 {
                probes.push((hash(9, k, seed as i64) % 4_000_000) as i64 - 1_400_000);
            }
            for &w in &probes {
                assert_eq!(s.r(w), r_searched(w), "seed {seed}, w {w}");
            }
            let mut probes: Vec<i64> = Vec::new();
            for k in 0..s.r.len() {
                probes.extend([s.r[k] - 1, s.r[k], s.r[k] + 1]);
            }
            for k in 0..20_000i64 {
                probes.push(s.r(0) + (hash(10, k, seed as i64) % (1 << 37)) as i64 - (1 << 36));
            }
            for &p in &probes {
                assert_eq!(s.rinv(p), rinv_searched(p), "seed {seed}, p {p}");
            }
        }
    }

    #[test]
    fn the_least_rise_and_the_most_cost_bound_every_climb_and_are_reached() {
        let s = Stack::new(2000, false);
        // Every start, at a few costs and rises: the bounds hold, and some start
        // comes within a sixteenth of a block of each (it is reached).
        let (lo, hi) = (s.b[0] - 2560, s.b[s.b.len() - 1] + 2560);
        for blocks in [1i64, 7, 40, 300] {
            let c = blocks * 256;
            let least = s.min_rise(c);
            let most = s.max_cost(c);
            let (mut seen_least, mut seen_most) = (i64::MAX, 0i64);
            for w in lo..hi {
                let rise = s.up(0, w, c) - w;
                assert!(
                    rise >= least,
                    "a cost of {blocks} rose {rise} from {w}, least {least}"
                );
                seen_least = seen_least.min(rise);
                // The cost a rise of `c` needs from `w`.
                let need = -(-(s.r(w + c) - s.r(w))).div_euclid(ONE);
                assert!(
                    need <= most,
                    "a rise of {blocks} cost {need} from {w}, most {most}"
                );
                seen_most = seen_most.max(need);
                assert!(s.up(0, w, most) >= w + c);
            }
            assert!(
                seen_least - least <= 16,
                "least {least}, reached {seen_least}"
            );
            assert_eq!(seen_most, most);
            // Soft rock rises less than the plain climb, hard rock costs more.
            assert!(least < c && most > c, "{least} {most} for {c}");
        }
        // With every hardness one they are the plain climb's.
        let one = Stack::new(2000, true);
        assert_eq!((one.min_rise(777), one.max_cost(777)), (777, 777));
        // Over a range of starts, the least is every start's least.
        for k in 0..400i64 {
            let lo = (hash(12, k, 0) % 3_000_000) as i64 - 1_200_000;
            let hi = lo + (hash(12, k, 1) % 4_000) as i64;
            let c = (hash(12, k, 2) % 200_000) as i64;
            let want = (lo..=hi).map(|w| s.up(0, w, c) - w).min().unwrap();
            assert_eq!(s.min_rise_in(lo, hi, c), want, "{lo}..={hi} at {c}");
        }
        assert_eq!(s.min_rise_in(1000, 1000, 5000), s.up(0, 1000, 5000) - 1000);
    }

    /// `fault` as it was before its lines were split out of it (#519): what
    /// the split must leave to the bit.
    fn fault_before_the_split(seed: u64, x: f64, z: f64, node: f64) -> (f64, f64) {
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
                throw +=
                    amp * taper * (smooth((sd + 25.0) / 50.0) - 0.5) * smooth(1.0 - d / 1500.0);
            }
        }
        (fac, throw)
    }

    #[test]
    fn faults_split_into_lines_are_the_faults_to_the_bit() {
        let mut thrown = 0;
        for seed in [1000u64, 4000] {
            for k in 0..40_000i64 {
                let x = (hash(11, k, 0) % 400_000) as f64 - 200_000.0 + 0.25;
                let z = (hash(11, k, 1) % 400_000) as f64 - 200_000.0;
                let node = [32.0, 256.0, 2048.0][k as usize % 3];
                let want = fault_before_the_split(seed, x, z, node);
                let have = fault(seed, x, z, node);
                assert_eq!(
                    (have.0.to_bits(), have.1.to_bits()),
                    (want.0.to_bits(), want.1.to_bits()),
                    "seed {seed} at {x} {z}"
                );
                thrown += usize::from(want.1 != 0.0);
            }
        }
        assert!(thrown > 1000, "only {thrown} places beside a fault");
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
