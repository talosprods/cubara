// worldmap.rs -- throwaway test: height = the cheapest climb from the sea. No crates.
// nice rustc -O -C target-cpu=native worldmap.rs && ./worldmap scout|maps|test
//   b: block map (FW=pixels wide), v: view from the ground (BLOCKS=1 in blocks, GC= GCACHE= EZ= FOV=), sec: section, s: numbers, test: proofs,
//   dump <seed> <level> <rx> <ry> <file>: one raw region as bytes (the comparison with the engine's regions, seed as 1000, 2000, ...).
// Every switch below is off unless set: with none set the output is the plain prototype's, line for line (docs/PHASE3_ARCHITECTURE.md 12.8).
// rock (#519, a trial, 12.5): ROCK=<mask> 1 layers, 2 far tilt (breaks locality, do not use), 4 folds, 8 faults; ROCK=13 is the proposal.
// volcano (#351, a trial, 12.4): VOLC=x,y,R,k[,s] a cone (km, km, R in km, Hv = k R; s = in the sea). VA=1 is the second variant (the cone as a
//   known function, the climb on the rest: the one to use); without VA it is the first variant (the cone as the steepness), which does not work.
//   VSM, VSV: the steepness inside the disc for the climb and for the valleys (defaults -0.7 and 1.5 = x0.3 and x2.5). Commands vmeas vloc vgrid vstep vrise vcost.
// the engine (#350, 12.8): FIXES=1 takes the engine's fixes (rings and dead ends of the seeds, the cell a course runs into, the rim of a basin, positions
//   rounded down to 1/256 block); ENGINE=plain|ranges takes the engine's constants (no lakes, no plateaus, sea share 0.045, inland disc of 6 steps).
//   ENGINE=ranges FIXES=1 ./worldmap dump ... is byte for byte the engine's region on 36 of 36 compared regions.
use std::cmp::Reverse;
use std::convert::TryInto;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

const SP: [f64; 4] = [16384.0, 2048.0, 256.0, 32.0]; // node spacing in blocks (1 block = 1 m)
const CELLA: [i64; 4] = [262144, 4096, 64, 1]; // area of one node, in 32 x 32 block cells
const KM2: f64 = 976.5625; // such cells per km2
const MARGIN: [usize; 4] = [32, 24, 16, 16]; // the proof on three seeds: no difference from 24, 20, 16, 16
const RN: usize = 64;
const KM: f64 = 1000.0;
const JIT: f64 = 0.36;
const SB: u32 = 20; // key = height in 1/256 block << 20 | path length in 8 blocks
const SM: i64 = (1 << 20) - 1;
const NONE: u8 = 8;
const SEA: u8 = 1;
const SEED: u8 = 2;
const LAKE: u8 = 4;
const END: u8 = 8;
const INLAND: u8 = 16;
const BAD: u8 = 32;
const DX: [i64; 8] = [1, 1, 0, -1, -1, -1, 0, 1];
const DY: [i64; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
// steepness per level for a stream that drains one node
const PLAIN: [f64; 4] = [0.0022, 0.0068, 0.020, 0.055];
const OLD: [f64; 4] = [0.012, 0.040, 0.12, 0.30];
const YOUNG: [f64; 4] = [0.050, 0.165, 0.44, 0.88];
const BAND: [f64; 4] = [0.050, 0.160, 0.42, 0.88];
const RND: [f64; 4] = [0.35, 0.35, 0.30, 0.20]; // random part of an edge's cost
const SINK: u8 = 64; // bottom of a closed basin
const QSTART: i64 = 75; // water (32 x 32 block cells x runoff) that starts a brook
const QEND: i64 = 40; // below this a river has dried up
const KAPPA: f64 = 2.0; // desert loss: sqrt(Q) per km
const COAST: [f64; 4] = [14.0, 2.0, 0.3, 0.04]; // km over which the steepness grows from the coast
const FLO: [f64; 4] = [0.12, 0.55, 0.65, 0.75]; // lowest river size factor
const LAKEP: [f64; 4] = [0.10, 0.05, 0.03, 0.0];
const GAIN: f64 = 0.48;
const G: [(f64, f64); 16] = [(1.0, 0.0), (0.9238795325, 0.3826834324), (0.7071067812, 0.7071067812), (0.3826834324, 0.9238795325), (0.0, 1.0), (-0.3826834324, 0.9238795325), (-0.7071067812, 0.7071067812), (-0.9238795325, 0.3826834324), (-1.0, 0.0), (-0.9238795325, -0.3826834324), (-0.7071067812, -0.7071067812), (-0.3826834324, -0.9238795325), (0.0, -1.0), (0.3826834324, -0.9238795325), (0.7071067812, -0.7071067812), (0.9238795325, -0.3826834324)];

#[inline]
fn hash(s: u64, x: i64, y: i64) -> u64 {
    let mut h = s.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (x as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93) ^ (y as u64).wrapping_mul(0xA076_1D64_78BD_642F).rotate_left(32);
    h ^= h >> 32;
    h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    h ^= h >> 32;
    h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    h ^ (h >> 32)
}
#[inline]
fn lo01(h: u64) -> f64 { (h & 0xffff_ffff) as f64 / 4294967296.0 }
#[inline]
fn hi01(h: u64) -> f64 { (h >> 32) as f64 / 4294967296.0 }
#[inline]
fn gn(s: u64, x: f64, y: f64) -> f64 {
    let (xf, yf) = (x.floor(), y.floor());
    let (xi, yi, fx, fy) = (xf as i64, yf as i64, x - xf, y - yf);
    let g = |i: i64, j: i64, dx: f64, dy: f64| { let q = G[(hash(s, i, j) >> 17) as usize & 15]; q.0 * dx + q.1 * dy };
    let f = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v) = (f(fx), f(fy));
    let a = g(xi, yi, fx, fy);
    let b = g(xi + 1, yi, fx - 1.0, fy);
    let c = g(xi, yi + 1, fx, fy - 1.0);
    let d = g(xi + 1, yi + 1, fx - 1.0, fy - 1.0);
    let p = a + u * (b - a);
    1.41 * (p + v * (c + u * (d - c) - p))
}
#[inline]
fn c01(x: f64) -> f64 { x.max(0.0).min(1.0) }
#[inline]
fn smooth(x: f64) -> f64 { let t = c01(x); t * t * (3.0 - 2.0 * t) }
#[inline]
fn pow_m04(a: f64) -> f64 { let s2 = a.sqrt().sqrt(); let s3 = s2.sqrt(); 1.0 / (s2 * s3 * s3.sqrt().sqrt()) } // a^-0.406

#[derive(Clone, Copy, Default)]
struct Node { x: f64, y: f64, key: i64, mid: i64, area: i64, mx: f32, my: f32, tx: f32, ty: f32, q: i64, m: f32, amp: f32, bas: u16, down: u8, fl: u8, qs: u8, wat: u8 } // qs 0 never wet 1 wet 2 dried up; wat 1 lake 2 basin lake 3 salt
#[derive(Clone, Copy)]
struct Lake { x: f64, y: f64, r: f64, ux: f64, uy: f64, h: i64, id: u64, lv: u8, dry: bool, bid: u64 }
#[derive(Clone)]
struct Basin { id: u64, hb: i64, rim: i64, floor: i64, bb: [i64; 4], q: i64, e: f64, x: f64, y: f64 }
impl Basin {
    fn deepen(&self, h: i64) -> i64 { // monotone, and nothing changes at or above the rim
        if h >= self.rim { return h; }
        let t = (h - self.hb).max(0) as f64 / (self.rim - self.hb) as f64;
        self.floor + ((self.rim - self.floor) as f64 * t * (0.15 + 0.85 * t)) as i64
    }
}
struct Ups { a: [usize; 8], k: usize, m: usize, w: usize } // upstream neighbours, count, main one by area, main one by water (8 = none wet)
impl Lake {
    fn sdf(&self, x: f64, y: f64) -> f64 {
        let (dx, dy) = (x - self.x, y - self.y);
        let (a, b) = ((dx * self.ux + dy * self.uy) * 0.66, (dy * self.ux - dx * self.uy) * 1.3);
        let d = (a * a + b * b).sqrt();
        if d > 2.0 * self.r { return d - self.r; }
        let q = 1.0 / self.r;
        d - self.r * (0.85 + 0.40 * gn(self.id, dx * q, dy * q) + 0.2 * gn(self.id + 1, dx * q * 2.6, dy * q * 2.6))
    }
}
struct Grid { x0: i64, y0: i64, w: usize, h: usize, nodes: Vec<Node>, lakes: Vec<Lake>, basins: Vec<Basin>, und: [usize; 6], dangling: usize }
impl Grid {
    fn off(&self, v: usize, d: u8) -> usize { (v as i64 + DY[d as usize] * self.w as i64 + DX[d as usize]) as usize }
    fn ups(&self, v: usize) -> Ups {
        let mut r = Ups { a: [0; 8], k: 0, m: 0, w: 8 };
        for d in 0..8u8 {
            let u = self.off(v, d);
            let q = &self.nodes[u];
            if q.down == (d + 4) & 7 && q.fl & (END | SEA | BAD) == 0 {
                if r.k == 0 || q.area > self.nodes[r.a[r.m]].area { r.m = r.k; }
                if q.qs == 1 && (r.w == 8 || q.q > self.nodes[r.a[r.w]].q) { r.w = r.k; }
                r.a[r.k] = u;
                r.k += 1;
            }
        }
        r
    }
    fn mode(&self, r: &Ups, z: usize) -> u8 { if r.k == 0 || (r.w == 8 && z == r.m) { 2 } else { (r.w == z) as u8 } }
}
#[derive(Clone, Copy)]
struct Pt { x: f64, y: f64, h: i64, s: i64, a: i64, q: i64, w: u8 }

struct World { seed: u64, bias: f64, inl: Vec<Option<(f64, f64, f64)>>, plat: Vec<Option<(f64, f64, f64)>>, cache: [Mutex<HashMap<(i64, i64), Arc<OnceLock<Grid>>>>; 6], lev: Mutex<HashMap<u64, i64>>, rock: Rock, volc: Volc, eng: u8, fix: bool } // eng: ENGINE=plain|ranges, the engine's constants (see the header); fix: FIXES=1, the engine's fixes
const LC: f64 = 196.0; // km, one inland sea candidate per such cell
const LN: i64 = 24;
const LP: f64 = 230.0; // km, one plateau candidate per such cell
const PN: i64 = 21;

impl World {
    fn new(seed: u64) -> World {
        let mut w = World { seed, bias: 0.0, inl: vec![], plat: vec![], cache: Default::default(), lev: Default::default(), rock: Rock::off(), volc: Volc::off(), eng: match std::env::var("ENGINE").as_deref() { Ok("plain") => 1, Ok("ranges") => 2, _ => 0 }, fix: std::env::var("FIXES").is_ok() };
        let mut v: Vec<f64> = if w.eng != 0 { vec![] } else { (0..40000).map(|i| { let h = hash(seed + 99, i, 7); w.land0((lo01(h) - 0.5) * 8000.0, (hi01(h) - 0.5) * 8000.0, 6, false) }).collect() };
        if w.eng != 0 { w.bias = 0.045; } else { v.sort_by(|a, b| a.partial_cmp(b).unwrap()); w.bias = -v[18000]; } // 45% sea
        let mut t = vec![];
        for j in -LN..LN { for i in -LN..LN {
            let h = hash(seed + 98, i, j);
            let (cx, cy) = ((i as f64 + 0.3 + 0.4 * lo01(h)) * LC, (j as f64 + 0.3 + 0.4 * hi01(h)) * LC);
            let mut ok = true;
            let (dr, dq) = if w.eng != 0 { (6, 36) } else { (11, 121) }; // the engine's disc is 6 steps wide, the prototype's never fired on the engine's check
            'o: for a in -dr..=dr { for b in -dr..=dr {
                if a * a + b * b <= dq && w.land0(cx + a as f64 * 16.4, cy + b as f64 * 16.4, 5, true) < 0.0 { ok = false; break 'o; }
            } }
            t.push(if ok { Some((cx, cy, 22.0 + 16.0 * lo01(h >> 7))) } else { None });
        } }
        w.inl = t;
        // plateaus: only where the whole steep ring lies on land, or the inside drains through the gap and the ring stands there as a wall
        for j in -PN..PN { for i in -PN..PN {
            if w.eng != 0 { w.plat.push(None); continue; }
            let h = hash(seed + 97, i, j);
            let (cx, cy, r) = ((i as f64 + 0.2 + 0.6 * lo01(h)) * LP, (j as f64 + 0.2 + 0.6 * hi01(h)) * LP, 23.0 + 27.0 * lo01(h >> 11));
            let ok = lo01(h >> 23) < 0.8 && (0..16).all(|k| w.land0(cx + 1.4 * r * G[k].0, cy + 1.4 * r * G[k].1, 5, true) > 0.06);
            w.plat.push(if ok { Some((cx, cy, r)) } else { None });
        } }
        w
    }
    fn land0(&self, qx: f64, qy: f64, oct: u64, cut: bool) -> f64 {
        let s = self.seed;
        let wx = qx + 75.0 * gn(s + 1, qx / 310.0, qy / 310.0) + 16.0 * gn(s + 2, qx / 75.0, qy / 75.0);
        let wy = qy + 75.0 * gn(s + 3, qx / 310.0, qy / 310.0) + 16.0 * gn(s + 4, qx / 75.0, qy / 75.0);
        let (mut u, mut v, mut a, mut c) = (wx / 260.0, wy / 260.0, 1.0, self.bias);
        for i in 0..oct {
            c += a * gn(s + 10 + i, u, v);
            a *= GAIN;
            if cut && c.abs() > a / (1.0 - GAIN) + 0.12 { break; }
            let t = (0.8 * u - 0.6 * v) * 2.0 + 17.3;
            v = (0.6 * u + 0.8 * v) * 2.0 - 9.1;
            u = t;
        }
        c
    }
    /// land > 0, sea < 0; the flag says the sea here is an inland one
    fn land(&self, x: f64, y: f64) -> (f64, bool) { self.landv(1, x, y) }
    /// the land of a level: level 0 does not see the island of the volcano (its nodes are 16 km apart)
    fn landv(&self, lv: usize, x: f64, y: f64) -> (f64, bool) {
        let (c, i) = self.land_base(x, y);
        if lv >= 1 && self.volc.on && self.volc.sea { let l = self.volc.lift(x, y); if l > c { return (l, false); } }
        (c, i)
    }
    fn land_base(&self, x: f64, y: f64) -> (f64, bool) {
        let (qx, qy) = (x / KM, y / KM);
        let c = self.land0(qx, qy, 11, true);
        if c < 0.12 { return (c, false); }
        let (i, j) = ((qx / LC).floor() as i64, (qy / LC).floor() as i64);
        for b in j - 1..=j + 1 { for a in i - 1..=i + 1 {
            if a < -LN || b < -LN || a >= LN || b >= LN { continue; }
            if let Some((cx, cy, r)) = self.inl[((b + LN) * 2 * LN + a + LN) as usize] {
                let d = ((qx - cx) * (qx - cx) + (qy - cy) * (qy - cy)).sqrt();
                if d < 3.0 * r {
                    let mut f = 0.0;
                    let (mut g, mut u, mut v) = (0.30, qx / 44.0, qy / 44.0);
                    for o in 0..8 { f += g * gn(self.seed + 60 + o, u, v); g *= 0.5; let t = (0.8 * u - 0.6 * v) * 2.0; v = (0.6 * u + 0.8 * v) * 2.0; u = t; }
                    let k = (d / r - 1.0 + f) * 0.25;
                    if k < c { return (k, true); }
                }
            }
        } }
        (c, false)
    }
    /// (range weight, youth, plateau edge, plain roughness, local variation)
    fn relief(&self, x: f64, y: f64) -> (f64, f64, f64, f64, f64) {
        let (s, qx, qy) = (self.seed, x / KM, y / KM);
        let wx = qx + 28.0 * gn(s + 31, qx / 110.0, qy / 110.0);
        let wy = qy + 28.0 * gn(s + 32, qx / 110.0, qy / 110.0);
        let (rx, ry) = (0.8 * wx - 0.6 * wy, 0.6 * wx + 0.8 * wy);
        let r = gn(s + 33, rx / 190.0, ry / 190.0) + 0.30 * gn(s + 34, wx / 62.0, wy / 62.0) + 0.12 * gn(s + 35, rx / 21.0, ry / 21.0) + 0.05 * gn(s + 36, wx / 8.0, wy / 8.0);
        let m = smooth((1.0 - r.abs() / 0.27) * 1.25) * smooth((gn(s + 37, rx / 430.0, ry / 430.0) + 0.25) / 0.4);
        let age = smooth((gn(s + 38, rx / 520.0, ry / 520.0) + 0.28) / 0.5);
        let mut band = 0.0f64;
        let (pi, pj) = ((qx / LP).floor() as i64, (qy / LP).floor() as i64);
        for b in pj - 1..=pj + 1 { for a in pi - 1..=pi + 1 {
            if a < -PN || b < -PN || a >= PN || b >= PN { continue; }
            if let Some((cx, cy, r)) = self.plat[((b + PN) * 2 * PN + a + PN) as usize] {
                let d = ((qx - cx) * (qx - cx) + (qy - cy) * (qy - cy)).sqrt();
                if d > 1.7 * r + 10.0 { continue; }
                let e = r * (1.0 + 0.34 * gn(s + 39, qx / r, qy / r) + 0.12 * gn(s + 40, qx / r * 3.1, qy / r * 3.1));
                band = band.max(smooth(1.0 - (d - e).abs() / 6.5));
            }
        } }
        let h = 0.5 + 0.5 * gn(s + 41, rx / 95.0, ry / 95.0);
        let var = 0.72 + 0.56 * (0.5 + 0.5 * gn(s + 42, wx / 26.0, wy / 26.0));
        match self.eng { 1 => (0.0, 0.0, 0.0, 0.45 + 1.5 * h * h, var), 2 => (m, age, 0.0, 0.45 + 1.5 * h * h, var), _ => (m, age, band, 0.45 + 1.5 * h * h, var) }
    }
    fn steep(&self, lv: usize, x: f64, y: f64, c: f64) -> f64 { self.steep_v(lv, x, y, c, self.volc.vm) }
    /// vm: how much steeper than plain land the cone's flank climbs (VA only)
    fn steep_v(&self, lv: usize, x: f64, y: f64, c: f64, vm: f64) -> f64 {
        let (m, age, band, hill, v) = self.relief(x, y);
        let pl = PLAIN[lv] * hill;
        let rg = (OLD[lv] + age * (YOUNG[lv] - OLD[lv])) * v;
        let s = (pl + m * (rg - pl).max(0.0)).max(band * BAND[lv] * v);
        let s = s * (0.25 + 0.75 * c01(c * 130.0 / COAST[lv])) * if self.rock.mode & 8 != 0 && lv >= 1 { self.rock.fault(x, y, SP[lv]).0 } else { 1.0 };
        if self.volc.on && lv >= 1 { // a cone: the steepness is 2 Hv (1 - rho) / R, so that the climb in from the foot is Hv (1 - rho)^2; the ground's own steepness only fades in over the outer 30%
            let (rho, rl) = self.volc.rho(x, y);
            if rho < 1.0 && self.volc.a { return s * (1.0 + vm * c01((0.95 - rho) / 0.15)); }
            if rho < 1.0 { return 2.0 * self.volc.hv() * (1.0 - rho) / rl + s * c01((rho - 0.7) / 0.3); }
        }
        s
    }
    /// the tilt of the rock stack at a place (blocks)
    fn tilt(&self, x: f64, y: f64) -> f64 { let r = if self.rock.mode & 4 != 0 { self.relief(x, y) } else { (0.0, 0.0, 0.0, 0.0, 0.0) }; self.rock.tilt(x, y, r.0, r.1, SP[2]) }
    /// the river line from the middle of the edge u-n to the middle of the edge n-down, with heights
    fn curve(&self, lv: usize, u: Option<&Node>, n: &Node, main: bool, mode: u8, steps: usize, lakes: &[Lake], out: &mut Vec<Pt>) {
        out.clear();
        let (ex, ey) = (n.x + n.mx as f64, n.y + n.my as f64);
        let (ax, ay, t0, t1, ka, aa, half) = match u {
            Some(u) => (u.x + u.mx as f64, u.y + u.my as f64, (u.tx as f64, u.ty as f64), (n.tx as f64, n.ty as f64), u.mid, u.area, steps / 2),
            None => (n.x, n.y, (n.mx as f64, n.my as f64), (n.tx as f64 * 0.5, n.ty as f64 * 0.5), n.key, n.area * 3 / 20, 0),
        };
        for i in 0..=steps {
            let t = i as f64 / steps as f64;
            let (t2, t3) = (t * t, t * t * t);
            let (a, b, c, d) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, 3.0 * t2 - 2.0 * t3, t3 - t2);
            let ar = if u.is_none() || main { aa + ((n.area - aa) as f64 * t) as i64 } else { aa };
            let (mut x, mut y) = (a * ax + b * t0.0 + c * ex + d * t1.0, a * ay + b * t0.1 + c * ey + d * t1.1);
            if lv < 3 { // one smooth warp for all lines of a level: they bend together and cannot cross
                let amp = u.map_or(n.amp, |u| u.amp) as f64 * (1.0 - t) + n.amp as f64 * t; // rivers wind more in flat land
                let (l, k) = (SP[lv], amp * if n.fl & END != 0 { 1.0 - t } else { 1.0 });
                let (s, u, v) = (self.seed + 400 + lv as u64 * 4, x / l, y / l);
                let wx = 0.085 * gn(s, u * 2.0, v * 2.0) + 0.04 * gn(s + 1, u * 4.7, v * 4.7);
                let wy = 0.085 * gn(s + 2, u * 2.0, v * 2.0) + 0.04 * gn(s + 3, u * 4.7, v * 4.7);
                x += k * l * wx;
                y += k * l * wy;
            }
            let (qa, qb) = (u.map_or(0.0, |u| if u.qs == 1 { (u.q as f64).sqrt() } else { 0.0 }), if n.qs == 1 { (n.q as f64).sqrt() } else { 0.0 });
            let us = u.map_or(0, |u| u.qs);
            let (q, w) = if us == 1 && mode == 0 { (u.unwrap().q, 1) } else if us == 1 || mode == 2 {
                let r = qa + (qb - qa) * t;
                let q = (r * r) as i64;
                (q, if us == 1 { if q >= QEND { 1 } else { 2 } } else if q >= QSTART && us == 0 { 1 } else { us })
            } else { (0, us) };
            out.push(Pt { x, y, h: 0, s: 0, a: ar, q: if w == 1 { q } else { 0 }, w });
        }
        let near: Vec<&Lake> = lakes.iter().filter(|l| { let r = 2.5 * l.r + SP[lv]; (l.x - n.x).abs() < r && (l.y - n.y).abs() < r }).collect();
        let va = self.volc.on && self.volc.a;
        let mut part = |i0: usize, i1: usize, k0: i64, k1: i64, p0: (f64, f64), p1: (f64, f64)| {
            if i1 <= i0 { return; }
            let (mut h0, mut h1, s0, s1) = (k0 >> SB, k1 >> SB, k0 & SM, k1 & SM);
            if va { h0 -= (self.volc.am(p0.0, p0.1) * 256.0) as i64; h1 -= (self.volc.am(p1.0, p1.1) * 256.0) as i64; } // the line is interpolated on what is left of the ground when the cone is taken off, and the cone is put back at every point
            let mut cum = vec![0.0; i1 - i0 + 1];
            let mut st = 1.0;
            for i in i0..i1 {
                let (p, q) = (out[i], out[i + 1]);
                let (mx, my) = ((p.x + q.x) * 0.5, (p.y + q.y) * 0.5);
                if lv <= 1 && (i - i0) % 4 == 0 { st = self.steep(lv, mx, my, self.landv(lv, mx, my).0.max(0.0)); }
                let l = ((p.x - q.x) * (p.x - q.x) + (p.y - q.y) * (p.y - q.y)).sqrt();
                let wet = near.iter().any(|k| k.sdf(mx, my) < 0.0);
                cum[i - i0 + 1] = cum[i - i0] + if wet { 0.0 } else { l * st };
            }
            let tot = cum[i1 - i0];
            let rl = self.rock.mode & 1 != 0 && lv >= 2;
            let (tm, r0, r1) = if rl { let tm = self.tilt((out[i0].x + out[i1].x) * 0.5, (out[i0].y + out[i1].y) * 0.5); (tm, self.rock.r(h0 as f64 / 256.0 - tm), self.rock.r(h1 as f64 / 256.0 - tm)) } else { (0.0, 0.0, 0.0) };
            for i in i0..=i1 {
                let t = (i - i0) as f64 / (i1 - i0) as f64;
                let f = if tot > 0.0 { cum[i - i0] / tot } else { t };
                out[i].h = if !rl { h0 - ((h0 - h1) as f64 * f) as i64 } else if i == i0 { h0 } else if i == i1 { h1 } else { (h0 - ((h0 as f64 / 256.0 - (tm + self.rock.rinv(r0 - (r0 - r1) * f))) * 256.0) as i64).min(h0).max(h1) }; // the drop is spread in R: steeper where the rock is hard
                out[i].s = s0 - ((s0 - s1) as f64 * t) as i64;
                if va { out[i].h += (self.volc.am(out[i].x, out[i].y) * 256.0) as i64; }
            }
        };
        part(0, half, ka, n.key, (ax, ay), (n.x, n.y));
        part(half, steps, n.key, n.mid, (n.x, n.y), (ex, ey));
    }
    /// the window margin of a level in nodes: with a volcano on, the long steady slope of the cone makes heights depend on lines far away, see `vloc` and docs/PHASE3_ARCHITECTURE.md 12.4
    fn margin(&self, lv: usize) -> usize { if self.volc.on && !self.volc.a { [32, 24, 24, 96][lv] } else if self.volc.on && lv == 3 { 24 } else { MARGIN[lv] } }
    /// where the node of a cell lies: a hash of the cell; the cell of the volcano's centre holds a node at the centre itself (on every level from 1), or the lines of the level above would pass under the summit
    /// a position rounded down to 1/256 block, once where a node gets it (the engine keeps nodes as counts of 1/256 block); FIXES only
    fn r256(&self, v: f64) -> f64 { if self.fix { (v * 256.0).floor() / 256.0 } else { v } }
    fn npos(&self, lv: usize, gx: i64, gy: i64) -> (f64, f64) {
        let sp = SP[lv];
        if self.volc.on && lv >= 1 && gx == (self.volc.x / sp).floor() as i64 && gy == (self.volc.y / sp).floor() as i64 { return (self.volc.x, self.volc.y); }
        let h = hash(self.seed + 500 + lv as u64, gx, gy);
        (self.r256((gx as f64 + 0.5 + JIT * (2.0 * lo01(h) - 1.0)) * sp), self.r256((gy as f64 + 0.5 + JIT * (2.0 * hi01(h) - 1.0)) * sp))
    }
    fn compute(&self, lv: usize, x0: i64, y0: i64, n: usize) -> Grid {
        let (s, sp, nn, cell) = (self.seed, SP[lv], n * n, CELLA[lv]);
        let (mut px, mut py) = (vec![0f64; nn], vec![0f64; nn]);
        for v in 0..nn {
            let (gx, gy) = (x0 + (v % n) as i64, y0 + (v / n) as i64);
            (px[v], py[v]) = self.npos(lv, gx, gy);
        }
        // seeds: cells crossed by a parent river take the point where the lowest river leaves them
        let (mut sk, mut sd, mut sa, mut own, mut ended) = (vec![i64::MAX; nn], vec![NONE; nn], vec![0i64; nn], vec![0u32; nn], vec![0u8; nn]);
        let (mut oa, mut pred, mut head) = (vec![0i64; nn], vec![false; nn], vec![false; nn]); // pred: the line came in from another cell; head: the parent river begins here
        let (mut sq, mut sw, mut bas, mut basins) = (vec![0i64; nn], vec![0u8; nn], vec![0u16; nn], Vec::<Basin>::new());
        let mut lakes: Vec<Lake> = vec![];
        if lv > 0 {
            let (qx, qy) = (x0.div_euclid(8) - 3, y0.div_euclid(8) - 3);
            let (qw, qh) = (((x0 + n as i64).div_euclid(8) + 4 - qx) as usize, ((y0 + n as i64).div_euclid(8) + 4 - qy) as usize);
            let p = self.patch(lv - 1, qx, qy, qw, qh);
            let (bx, by, bs) = (x0 as f64 * sp, y0 as f64 * sp, n as f64 * sp);
            lakes = p.lakes.iter().filter(|l| { let r = 2.2 * l.r; l.x > bx - r && l.y > by - r && l.x < bx + bs + r && l.y < by + bs + r }).cloned().collect();
            basins = p.basins.clone();
            let (mut pts, mut id) = (vec![], 0u32);
            for j in 1..qh - 1 { for i in 1..qw - 1 {
                let v = j * qw + i;
                let nd = &p.nodes[v];
                if nd.fl & (SEA | BAD) != 0 { continue; }
                let up = p.ups(v);
                for z in 0..up.k.max(1) {
                    self.curve(lv - 1, if up.k == 0 { None } else { Some(&p.nodes[up.a[z]]) }, nd, z == up.m, p.mode(&up, z), 48, &p.lakes, &mut pts);
                    id += 1;
                    let lastc = { let q = &pts[48]; let (cx, cy) = ((q.x / sp).floor() as i64 - x0, (q.y / sp).floor() as i64 - y0); if cx >= 0 && cy >= 0 && cx < n as i64 && cy < n as i64 { cy as usize * n + cx as usize } else { usize::MAX } }; // the cell the line ends in: the next line begins there
                    let mut prev = usize::MAX;
                    for (iq, q) in pts.iter().enumerate() {
                        let (cx, cy) = ((q.x / sp).floor() as i64 - x0, (q.y / sp).floor() as i64 - y0);
                        let c = if cx >= 0 && cy >= 0 && cx < n as i64 && cy < n as i64 { cy as usize * n + cx as usize } else { usize::MAX };
                        if c != prev && prev != usize::MAX && own[prev] == id && c != usize::MAX {
                            let (ex, ey) = ((c % n) as i64 - (prev % n) as i64, (c / n) as i64 - (prev / n) as i64);
                            sd[prev] = (0..8).find(|&d| DX[d] == ex && DY[d] == ey).unwrap_or(8) as u8;
                        }
                        if c != usize::MAX {
                            let k = (q.h << SB) | q.s;
                            // where one line ends the next begins with the same height: the one that goes on keeps the cell
                            if k < sk[c] || (k == sk[c] && q.a >= oa[c] && ((if self.fix { c != lastc } else { iq < 48 }) || nd.fl & END != 0)) { sk[c] = k; oa[c] = q.a; px[c] = self.r256(q.x); py[c] = self.r256(q.y); own[c] = id; sd[c] = NONE; ended[c] = 0; bas[c] = nd.bas; if c != prev { pred[c] = prev != usize::MAX; head[c] = up.k == 0 && iq == 0; } }
                            sa[c] = sa[c].max(q.a);
                            sq[c] = sq[c].max(q.q);
                            if q.w == 1 || (q.w == 2 && sw[c] == 0) { sw[c] = q.w; }
                        }
                        prev = c;
                    }
                    if nd.fl & END != 0 && prev != usize::MAX && own[prev] == id { ended[prev] = if nd.fl & SINK != 0 { 2 } else { 1 }; }
                }
            } }
        }
        if self.fix && lv > 0 { // the engine's two repairs (VOLCANO/ROCK drafts aside, see the header): rings of seeds give up being seeds; a dead end runs on into the lowest seed that does not lead back
            let to_f = |v: usize, d: u8| { let (i, j) = ((v % n) as i64 + DX[d as usize], (v / n) as i64 + DY[d as usize]); if i < 0 || j < 0 || i >= n as i64 || j >= n as i64 { None } else { Some(j as usize * n + i as usize) } };
            macro_rules! reset { ($c:expr) => {{ let c = $c; (px[c], py[c]) = self.npos(lv, x0 + (c % n) as i64, y0 + (c / n) as i64); sk[c] = i64::MAX; sa[c] = 0; bas[c] = 0; sq[c] = 0; sw[c] = 0; }}; }
            let mut state = vec![0u8; nn]; // 0 not seen, 1 on the path being walked, 2 walked
            let mut path: Vec<usize> = vec![];
            for start in 0..nn {
                if sk[start] == i64::MAX || state[start] != 0 { continue; }
                path.clear();
                let mut v = start;
                loop {
                    if state[v] == 1 {
                        let first = path.iter().position(|&c| c == v).unwrap_or(0);
                        for &c in &path[first..] { reset!(c); sd[c] = NONE; }
                        break;
                    }
                    if state[v] == 2 || sk[v] == i64::MAX || sd[v] >= 8 { break; }
                    state[v] = 1;
                    path.push(v);
                    match to_f(v, sd[v]) { Some(t) => v = t, None => break }
                }
                for &c in &path { state[c] = 2; }
            }
            for v in 0..nn {
                if sk[v] == i64::MAX || sd[v] < 8 || ended[v] != 0 { continue; }
                let mut best: Option<(i64, usize, u8)> = None;
                for d in 0..8u8 {
                    let Some(y) = to_f(v, d) else { continue };
                    if sk[y] == i64::MAX || sk[y] > sk[v] { continue; }
                    let (mut p, mut steps, mut back) = (y, 0, false); // does the course from y lead back to v?
                    while steps <= nn {
                        if p == v { back = true; break; }
                        if sd[p] >= 8 { break; }
                        match to_f(p, sd[p]) { Some(t) if sk[t] != i64::MAX => p = t, _ => break }
                        steps += 1;
                    }
                    if !back && best.map_or(true, |(k, i, _)| (sk[y], y) < (k, i)) { best = Some((sk[y], y, d)); }
                }
                match best { Some((_, _, d)) => sd[v] = d, None => reset!(v) }
            }
        }
        // where a line doubles back or is taken over by a lower one, the rest of it has lost its upper course: drop it down to the next confluence
        let to = |v: usize, d: u8| { let (i, j) = ((v % n) as i64 + DX[d as usize], (v / n) as i64 + DY[d as usize]); if i < 0 || j < 0 || i >= n as i64 || j >= n as i64 { None } else { Some(j as usize * n + i as usize) } };
        let mut inflow = vec![0u8; nn];
        for v in 0..nn { if sk[v] != i64::MAX && sd[v] < 8 { if let Some(t) = to(v, sd[v]) { inflow[t] += 1; } } }
        for v in 0..nn {
            let mut v = v;
            while sk[v] != i64::MAX && pred[v] && inflow[v] == 0 && ended[v] == 0 && sd[v] < 8 {
                let t = to(v, sd[v]);
                let (gx, gy) = (x0 + (v % n) as i64, y0 + (v / n) as i64);
                (px[v], py[v]) = self.npos(lv, gx, gy);
                sk[v] = i64::MAX; sd[v] = NONE; sw[v] = 0; sq[v] = 0; sa[v] = 0; bas[v] = 0;
                if let Some(t) = t { inflow[t] -= 1; v = t; } else { break; }
            }
        }
        let (mut fl, mut c, mut st) = (vec![0u8; nn], vec![0f64; nn], vec![0f64; nn]);
        let (mut li, mut ls) = (vec![0u16; nn], vec![0f32; nn]);
        for v in 0..nn {
            let (cc, inl) = self.landv(lv, px[v], py[v]);
            c[v] = cc;
            if (cc < 0.0 && ended[v] != 2) || ended[v] == 1 {
                fl[v] = SEA | if inl { INLAND } else { 0 };
                c[v] = cc.min(-1e-9);
                continue;
            }
            if sk[v] != i64::MAX { fl[v] = SEED | if ended[v] == 2 { SINK } else { 0 }; }
            st[v] = self.steep(lv, px[v], py[v], cc);
            let mut best = 1e30;
            for (i, l) in lakes.iter().enumerate() {
                if (l.x - px[v]).abs() > 2.5 * l.r + sp || (l.y - py[v]).abs() > 2.5 * l.r + sp { continue; }
                let d = l.sdf(px[v], py[v]);
                if d < best { best = d; li[v] = i as u16 + 1; ls[v] = d as f32; }
            }
            if best < 0.0 { fl[v] |= LAKE; }
        }
        let mut vin = vec![false; nn]; // nodes inside the disc of the volcano
        if self.volc.on && !self.volc.a && lv >= 1 { for v in 0..nn { vin[v] = fl[v] & SEA == 0 && self.volc.inside(px[v], py[v]); } }
        let av: Vec<i64> = if self.volc.on && self.volc.a && lv >= 1 { (0..nn).map(|v| if fl[v] & SEA != 0 { 0 } else { (self.volc.am(px[v], py[v]) * 256.0) as i64 }).collect() } else { vec![0; nn] }; // the cone at every node
        // one diagonal per square, so no two rivers cross
        let mut dt = vec![0u8; nn];
        let mut forced = vec![i64::MAX; nn];
        for v in 0..nn {
            if fl[v] & SEED == 0 || sd[v] == NONE || sd[v] & 1 == 0 { continue; }
            let (q, t) = quad(v, sd[v], n);
            if sk[v] < forced[q] { forced[q] = sk[v]; dt[q] = t; }
        }
        for j in 0..n - 1 { for i in 0..n - 1 {
            let q = j * n + i;
            if forced[q] != i64::MAX { continue; }
            let (a, b, cc, d) = (q, q + 1, q + n + 1, q + n);
            let side = |p: usize, r: usize, t: usize| (px[r] - px[p]) * (py[t] - py[p]) - (py[r] - py[p]) * (px[t] - px[p]);
            let (ok0, ok1) = (side(a, cc, b) * side(a, cc, d) < 0.0, side(b, d, a) * side(b, d, cc) < 0.0);
            let l = |p: usize, r: usize| (px[p] - px[r]) * (px[p] - px[r]) + (py[p] - py[r]) * (py[p] - py[r]);
            dt[q] = if ok0 && ok1 { (l(a, cc) > l(b, d)) as u8 } else { (!ok0) as u8 };
        } }
        // edges: cost of both halves in blocks, and the length; shore = the direct way to the sea
        let mut e: [Vec<[f32; 3]>; 3] = [vec![[f32::INFINITY; 3]; nn], vec![[f32::INFINITY; 3]; nn], vec![[f32::INFINITY; 3]; nn]];
        let (mut sc, mut sf, mut sdir) = (vec![f64::INFINITY; nn], vec![0f32; nn], vec![NONE; nn]);
        for v in 0..nn { for kind in 0..3 {
            let (i, j) = (v % n, v / n);
            if (kind != 1 && i + 1 >= n) || (kind != 0 && j + 1 >= n) { continue; }
            let (a, b, dir, hk) = match kind { 0 => (v, v + 1, 0u8, 0), 1 => (v, v + n, 2, 1), _ => if dt[v] == 0 { (v, v + n + 1, 1, 2) } else { (v + 1, v + n, 3, 3) } };
            let (wa, wb) = (fl[a] & SEA != 0, fl[b] & SEA != 0);
            if wa && wb { continue; }
            let (ex, ey) = (px[b] - px[a], py[b] - py[a]);
            let len = (ex * ex + ey * ey).sqrt();
            let r = (1.0 - RND[lv] + 2.0 * RND[lv] * lo01(hash(s + 300 + (lv * 8 + hk) as u64, x0 + i as i64, y0 + j as i64))) * len;
            let mut shore = |v: usize, cost: f64, f: f64, d: u8| if cost < sc[v] { sc[v] = cost; sf[v] = f as f32; sdir[v] = d; };
            let (mut ha, mut hb);
            if lv <= 1 {
                let m = if lv == 0 { 16 } else if c[a].min(c[b]) < 0.10 { 8 } else { 2 };
                let mut q = [(0.0, true); 16];
                let mut dry = !wa && !wb;
                for (k, z) in q[..m].iter_mut().enumerate() {
                    let t = (k as f64 + 0.5) / m as f64;
                    let (x, y) = (px[a] + t * ex, py[a] + t * ey);
                    let cc = if m > 2 { self.landv(lv, x, y).0 } else { 1.0 };
                    *z = (if cc > 0.0 { self.steep(lv, x, y, cc) } else { 0.0 }, cc > 0.0);
                    dry &= cc > 0.0;
                }
                if !dry {
                    let walk = |rev: bool| { let (mut k, mut sum) = (0, 0.0); while k < m { let z = q[if rev { m - 1 - k } else { k }]; if !z.1 { break; } sum += z.0; k += 1; } ((sum + 0.0002) * r / m as f64, ((k as f64 + 0.25) / m as f64).min(1.0)) };
                    if !wa { let (k, f) = walk(false); shore(a, k, f, dir); }
                    if !wb { let (k, f) = walk(true); shore(b, k, f, dir + 4); }
                    continue;
                }
                ha = q[..m / 2].iter().map(|z| z.0).sum::<f64>() * r / m as f64;
                hb = q[m / 2..m].iter().map(|z| z.0).sum::<f64>() * r / m as f64;
            } else {
                if wa != wb {
                    let (l, w, d) = if wa { (b, a, dir + 4) } else { (a, b, dir) };
                    let t = (c[l] / (c[l] - c[w])).max(0.02);
                    shore(l, st[l] * t * r, t, d);
                    continue;
                }
                ha = 0.25 * (st[a] + st[b]) * r;
                hb = ha;
            }
            if li[a] != 0 && li[a] == li[b] && (ls[a] < 0.0 || ls[b] < 0.0) { // edges inside a lake cost nothing
                if ls[a] < 0.0 && ls[b] < 0.0 { ha = 0.0; hb = 0.0; }
                else {
                    let wet = if ls[a] < 0.0 { ls[a] / (ls[a] - ls[b]) } else { ls[b] / (ls[b] - ls[a]) } as f64;
                    let (near, far) = if ls[a] < 0.0 { (&mut ha, &mut hb) } else { (&mut hb, &mut ha) };
                    *near *= (1.0 - 2.0 * wet).max(0.0);
                    *far *= (2.0 - 2.0 * wet).min(1.0);
                }
            }
            e[kind][v] = [ha as f32, hb as f32, len as f32];
        } }
        let rk = &self.rock;
        let rl = rk.mode & 1 != 0 && lv >= 2; // levels 2 and 3 climb through the rock
        let tl: Vec<f64> = if rl { (0..nn).map(|v| if fl[v] & SEA != 0 { 0.0 } else { self.tilt(px[v], py[v]) }).collect() } else { vec![] };
        let climb = |t: f64, z: i64, cost: f64| -> i64 { ((rk.up(t, z as f64 / 256.0, cost) * 256.0).floor() as i64).max(z) }; // rounded down: monotone in z
        // both halves of an edge, rounded once at the end (as the sum is today): with every layer at hardness 1 this is today's step. tot is the whole cost
        let climb2 = |tv: f64, tu: f64, z: i64, cv: f64, cu: f64, tot: f64| -> i64 {
            let f = if cv + cu > 0.0 { cv / (cv + cu) } else { 0.5 };
            let h1 = rk.up(tv, z as f64 / 256.0, tot * f);
            ((rk.up(tu, h1, tot - tot * f) * 256.0).floor() as i64).max(z)
        };
        let run = |e: &[Vec<[f32; 3]>; 3], fac: &[f64], fl: &[u8], sk: &[i64]| {
            let (mut key, mut dn, mut done, mut ord) = (vec![i64::MAX; nn], vec![NONE; nn], vec![false; nn], Vec::with_capacity(nn));
            let mut heap = BinaryHeap::with_capacity(nn);
            for v in 0..nn {
                if fl[v] & SEA != 0 { key[v] = 0; done[v] = true; continue; }
                if fl[v] & (SEED | SINK) != 0 {
                    key[v] = sk[v];
                    if fl[v] & SINK == 0 && sc[v].is_finite() { key[v] = key[v].min(((if rl { climb(tl[v], 0, sc[v]) << SB } else { ((sc[v] * 256.0) as i64) << SB }) + (av[v] << SB)) | (sk[v] & SM)); }
                } else if sc[v].is_finite() {
                    key[v] = (if rl { climb(tl[v], 0, sc[v] * fac[v]) << SB } else { ((sc[v] * fac[v] * 256.0) as i64) << SB }) + (av[v] << SB) + 1 + (sf[v] as f64 * sp / 8.0) as i64;
                    dn[v] = sdir[v] | 128;
                } else { continue; }
                heap.push(Reverse((key[v], v as u32)));
            }
            while let Some(Reverse((k, v))) = heap.pop() {
                let v = v as usize;
                if done[v] || k != key[v] { continue; }
                done[v] = true;
                ord.push(v as u32);
                let seed = fl[v] & SEED != 0;
                if self.fix && !seed && dn[v] == NONE && fl[v] & SINK == 0 { // lowered by a seed's course that runs into this cell, and no node has reached it yet: its way down is the lowest settled neighbour that does not itself run into it
                    let mut best: Option<(i64, usize, u8)> = None;
                    for d in 0..8u8 {
                        let (u, kind, q) = match edge(v, d, n, &dt) { Some(t) => t, None => continue };
                        let runs_in = fl[u] & SEED != 0 && sd[u] < 8 && (u as i64 + DY[sd[u] as usize] * n as i64 + DX[sd[u] as usize]) as usize == v;
                        if done[u] && !runs_in && e[kind][q][0].is_finite() && best.map_or(true, |b| (key[u], u) < (b.0, b.1)) { best = Some((key[u], u, d)); }
                    }
                    if let Some((_, _, d)) = best { dn[v] = d; }
                }
                if seed && sd[v] < 8 && !vin[v] { // a river that was cut down takes the rest of its course down with it (not inside the disc: on a steady slope it drains the whole flank, see 12.4)
                    let t = (v as i64 + DY[sd[v] as usize] * n as i64 + DX[sd[v] as usize]) as usize;
                    let zt = (k >> SB) + av[t] - av[v];
                    if !done[t] && fl[t] & SINK == 0 && key[t] >> SB > zt { key[t] = (zt << SB) | (sk[t] & SM); heap.push(Reverse((key[t], t as u32))); }
                }
                for d in 0..8u8 {
                    let (u, kind, q) = match edge(v, d, n, &dt) { Some(t) => t, None => continue };
                    if done[u] || fl[u] & SINK != 0 { continue; }
                    let w = e[kind][q];
                    if !w[0].is_finite() { continue; }
                    // the two halves of the edge, from v's side: cost, and the tilt in the middle of each
                    let va = if kind == 2 && dt[q] == 1 { v == q + 1 } else { v == q };
                    let (cv, cu) = if va { (w[0], w[1]) } else { (w[1], w[0]) };
                    let (ff, tv, tu) = (fac[v].max(fac[u]), if rl { 0.75 * tl[v] + 0.25 * tl[u] } else { 0.0 }, if rl { 0.25 * tl[v] + 0.75 * tl[u] } else { 0.0 });
                    if fl[u] & SEED != 0 && vin[u] { continue; } // inside the disc a line keeps the height of the level above
                    if fl[u] & SEED != 0 { // a river is never above the land beside it
                        let z = (if !seed { k >> SB } else if rl { climb2(tv, tu, k >> SB, cv as f64, cu as f64, (w[0] + w[1]) as f64 * ff) } else { (k >> SB) + ((w[0] + w[1]) as f64 * fac[v].max(fac[u]) * 256.0) as i64 }) + av[u] - av[v];
                        if key[u] >> SB > z { key[u] = (z << SB) | (sk[u] & SM); heap.push(Reverse((key[u], u as u32))); }
                        continue;
                    }
                    let k2 = (if rl { (climb2(tv, tu, k >> SB, cv as f64, cu as f64, (w[0] + w[1]) as f64 * ff) << SB) + (k & SM) + 1 + (w[2] as i64 >> 3) } else { k + ((((w[0] + w[1]) as f64 * fac[v].max(fac[u]) * 256.0) as i64) << SB) + 1 + (w[2] as i64 >> 3) }) + ((av[u] - av[v]).max(0) << SB);
                    let g = |z: usize| hash(s + 900, x0 + (z % n) as i64, y0 + (z / n) as i64);
                    if k2 < key[u] || (k2 == key[u] && dn[u] < 8 && g(v) < g((u as i64 + DY[dn[u] as usize] * n as i64 + DX[dn[u] as usize]) as usize)) {
                        key[u] = k2;
                        dn[u] = (d + 4) & 7;
                        heap.push(Reverse((k2, u as u32)));
                    }
                }
            }
            let mut ar: Vec<i64> = (0..nn).map(|v| if fl[v] & SEED != 0 { sa[v] } else { cell }).collect();
            for &v in ord.iter().rev() {
                let v = v as usize;
                if fl[v] & SEED != 0 || dn[v] >= 8 { continue; }
                let u = (v as i64 + DY[dn[v] as usize] * n as i64 + DX[dn[v] as usize]) as usize;
                if fl[u] & (SEED | SEA) == 0 { ar[u] += ar[v]; }
            }
            (key, dn, ar, ord)
        };
        let fac1 = vec![1.0; nn];
        let (key1, dn1, ar1, _) = run(&e, &fac1, &fl, &sk);
        if self.volc.on && lv == 1 { // the crater: the node at the centre becomes a sink with a floor of its own, 2 x 0.09 Hv under the height the climb gave it; the rim is where the climb out of the crater meets the climb up the flank
            let (gx, gy) = ((self.volc.x / sp).floor() as i64, (self.volc.y / sp).floor() as i64);
            if gx >= x0 && gy >= y0 && gx < x0 + n as i64 && gy < y0 + n as i64 {
                let v = (gy - y0) as usize * n + (gx - x0) as usize;
                if fl[v] & SEA == 0 && key1[v] != i64::MAX {
                    let f = ((key1[v] >> SB) - if self.volc.a { 0 } else { (2.0 * 0.09 * self.volc.hv() * 256.0) as i64 }).max(256);
                    sk[v] = (f << SB) | 1;
                    fl[v] |= SINK;
                }
            }
        }
        if lv == 0 { // closed basins: inland nodes of the plains start at a height of their own
            for v in 0..nn {
                if fl[v] & SEA != 0 || key1[v] == i64::MAX || dn1[v] >= 8 || c[v] < 0.20 || (key1[v] >> SB) < 30 * 256 { continue; }
                let h = hash(s + 860, x0 + (v % n) as i64, y0 + (v / n) as i64);
                if lo01(h) >= 0.09 { continue; }
                let (m, _, band, _, _) = self.relief(px[v], py[v]);
                let arid = if self.eng != 0 { 0.5 } else { self.water(px[v], py[v], 100.0).1 };
                if m > 0.12 || band > 0.05 || lo01(h) >= 0.004 + 0.07 * arid { continue; }
                sk[v] = (((key1[v] >> SB) as f64 * (0.15 + 0.2 * hi01(h))) as i64).max(4 * 256) << SB | 1;
                fl[v] |= SINK;
            }
        }
        let mut fac: Vec<f64> = ar1.iter().map(|&a| pow_m04((a as f64 / cell as f64).max(1.0)).max(FLO[lv]).min(1.0)).collect();
        if self.volc.on && lv >= 1 { for v in 0..nn { let k = self.volc.wf(px[v], py[v]); if k > 0.0 { fac[v] += (1.0 - fac[v]) * k; } } } // in the disc the area does not flatten the climb
        let mut lr = vec![0f64; nn];
        for v in 0..nn { // lakes of this level, on its own streams
            let h = hash(s + 800 + lv as u64, x0 + (v % n) as i64, y0 + (v / n) as i64);
            if fl[v] & (SEED | SEA | LAKE | SINK) != 0 || (self.volc.on && self.volc.a && self.volc.rho(px[v], py[v]).0 < 1.15) || dn1[v] >= 8 || ar1[v] < 4 * cell || lo01(h) >= (if self.eng != 0 { 0.0 } else { LAKEP[lv] }) * (1.0 - st[v] * fac[v] / (0.35 * YOUNG[lv])).max(0.0) || c[v] * 130.0 * KM < 1.5 * sp { continue; }
            lr[v] = sp * (0.09 + 0.13 * hi01(h));
            for d in 0..8u8 {
                if let Some((u, kind, q)) = edge(v, d, n, &dt) {
                    let w = &mut e[kind][q];
                    let side = if kind == 2 && dt[q] == 1 { (v != q + 1) as usize } else { (u < v) as usize };
                    w[side] *= (1.0 - 2.6 * lr[v] / w[2] as f64).max(0.0) as f32;
                }
            }
        }
        let (key, dn, ar, ord) = run(&e, &fac, &fl, &sk);
        let nb = |v: usize, d: u8| (v as i64 + DY[d as usize] * n as i64 + DX[d as usize]) as usize;
        // which basin, its rim and its floor
        if lv == 0 { for v in 0..nn { if fl[v] & SINK != 0 {
            let h = hash(s + 861, x0 + (v % n) as i64, y0 + (v / n) as i64);
            basins.push(Basin { id: h | 1, hb: key[v] >> SB, rim: i64::MAX, floor: 0, bb: [i64::MAX, i64::MAX, i64::MIN, i64::MIN], q: 0, e: 1.0, x: px[v], y: py[v] });
            bas[v] = basins.len() as u16;
        } } }
        for &v in &ord { let v = v as usize; if fl[v] & (SEED | SINK) == 0 { bas[v] = if dn[v] < 8 { bas[nb(v, dn[v])] } else { 0 }; } }
        // the pass between two neighbours: a quarter of the way from the higher of the two to where climbing from both sides meets
        let pass = |a: i64, b: i64, c: f64| (3 * a.max(b) + (a + b + (c * 256.0) as i64) / 2) / 4;
        if lv == 0 && !basins.is_empty() {
            for v in 0..nn {
                if key[v] == i64::MAX || fl[v] & SEA != 0 { continue; }
                if bas[v] > 0 {
                    let b = &mut basins[bas[v] as usize - 1];
                    let (gx, gy) = (x0 + (v % n) as i64, y0 + (v / n) as i64);
                    b.bb = [b.bb[0].min(gx), b.bb[1].min(gy), b.bb[2].max(gx), b.bb[3].max(gy)];
                    if sc[v].is_finite() { b.rim = b.rim.min(pass(key[v] >> SB, 0, sc[v] * fac[v])); }
                }
                for d in 0..8u8 { if let Some((u, kind, q)) = edge(v, d, n, &dt) {
                    if bas[u] != bas[v] && bas[v] > 0 && e[kind][q][0].is_finite() && key[u] != i64::MAX { let b = &mut basins[bas[v] as usize - 1]; b.rim = b.rim.min(pass(key[v] >> SB, key[u] >> SB, (e[kind][q][0] + e[kind][q][1]) as f64 * fac[v].max(fac[u]))); }
                } }
            }
            for b in basins.iter_mut() {
                if b.rim == i64::MAX { b.rim = b.hb; }
                let u = lo01(b.id >> 3);
                let want = -((50.0 + 350.0 * u * u) * 256.0) as i64;
                b.floor = if self.fix { // the finer maps find lower passes than the coarsest: the rim is lowered by half the span, at most 32 blocks, so no way in lies under it
                    let pass_span = b.rim - b.hb;
                    b.rim -= (pass_span / 2).min(32 * 256);
                    let span = b.rim - b.hb;
                    if pass_span < 6 * 256 { b.hb } else { want.max(b.rim - 7 * span).min(b.hb) }
                } else if b.rim - b.hb < 6 * 256 { b.hb } else { want.max(b.rim - 7 * (b.rim - b.hb)).min(b.hb) };
            }
        }
        // water: runoff of every node, summed down the tree, less what dry land takes; a dried river stays dry until a wet tributary
        let (mut q, mut qs, mut qi, mut si) = (vec![0i64; nn], vec![0u8; nn], vec![0i64; nn], vec![0u8; nn]);
        for &v in ord.iter().rev() {
            let v = v as usize;
            if fl[v] & SEED != 0 { // the parent's water, unless only dried-up arms arrive here (1 wet, 4 dry parent arm, 8 dry local arm, 16 parent arm without water)
                let i = si[v];
                if sw[v] == 1 && i & 1 == 0 && (i & 4 != 0 || (i & 8 != 0 && (head[v] || i & 16 != 0))) { qs[v] = 2; } else { q[v] = sq[v]; qs[v] = sw[v]; }
                if sd[v] < 8 { si[nb(v, sd[v])] |= match qs[v] { 2 => 4, 1 => 1, _ => 16 }; }
                continue;
            }
            let (f, arid, ev, _) = self.water(px[v], py[v], (key[v] >> SB) as f64 / 256.0 + st[v] * sp);
            let d = dn[v] & 127;
            let sink = fl[v] & SINK != 0;
            let len = if sink || d >= 8 { 0.0 } else { let u = nb(v, d); ((px[u] - px[v]) * (px[u] - px[v]) + (py[u] - py[v]) * (py[u] - py[v])).sqrt() };
            if si[v] & 3 == 2 { qs[v] = 2; } else {
                let r = ((qi[v] + (cell as f64 * f) as i64) as f64).sqrt() - KAPPA * arid * len / KM;
                let w = if r > 0.0 { (r * r) as i64 } else { 0 };
                if si[v] & 1 != 0 { if w >= QEND { q[v] = w; qs[v] = 1; } else { qs[v] = 2; } } else { q[v] = w; qs[v] = (w >= QSTART) as u8; }
            }
            if sink { if bas[v] > 0 { let b = &mut basins[bas[v] as usize - 1]; b.q = qi[v]; b.e = ev; } continue; }
            if dn[v] < 8 { let u = nb(v, d); if fl[u] & (SEED | SEA) == 0 { qi[u] += q[v]; si[u] |= qs[v]; } else if qs[v] == 1 { si[u] |= 1; } else if qs[v] == 2 { si[u] |= 8; } }
        }
        let mut nodes = Vec::with_capacity(nn);
        let (mut und, mut dangling) = ([0usize; 6], 0);
        let m = self.margin(lv).min((n - RN) / 2);
        for v in 0..nn {
            let mut nd = Node { x: px[v], y: py[v], key: key[v], area: ar[v], fl: fl[v], down: NONE, q: q[v], qs: qs[v], bas: bas[v], amp: 1.0, ..Default::default() };
            let (i, j) = (v % n, v / n);
            let inner = i >= m && j >= m && i < n - m && j < n - m;
            if fl[v] & SEA == 0 {
                let seed = fl[v] & SEED != 0;
                let d = if seed { sd[v] } else { dn[v] & 127 };
                let t = (v as i64 + if d < 8 { DY[d as usize] * n as i64 + DX[d as usize] } else { 0 }) as usize;
                if fl[v] & SINK != 0 { nd.fl |= END; nd.mid = key[v]; }
                else if key[v] == i64::MAX || d >= 8 { nd.fl |= BAD; if inner { dangling += 1; } }
                else if dn[v] & 128 != 0 || fl[t] & SEA != 0 {
                    let f = if seed { (c[v] / (c[v] - c[t])).max(0.05) } else { sf[v] as f64 };
                    nd.mx = ((px[t] - px[v]) * f) as f32;
                    nd.my = ((py[t] - py[v]) * f) as f32;
                    nd.tx = 2.0 * nd.mx;
                    nd.ty = 2.0 * nd.my;
                    nd.fl |= END;
                    nd.down = d;
                } else {
                    let (kind, q, hk) = match d & 3 { 0 => (0, v.min(t), 0), 2 => (1, v.min(t), 1), _ => { let (q, ty) = quad(v, d, n); (2, q, 2 + ty as usize) } };
                    let h = hash(s + 700 + (lv * 8 + hk) as u64, x0 + (q % n) as i64, y0 + (q / n) as i64);
                    let (qi, qj) = (q % n, q / n);
                    let first = h & 1 == 0;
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
                    nd.ty = (py[t] - py[v]) as f32;
                    let (mx, my) = ((px[t] + px[v]) * 0.5, (py[t] + py[v]) * 0.5);
                    let flat = 1.0 - c01((st[v] + st[t]) * 0.5 / (0.30 * YOUNG[lv]));
                    nd.amp = (1.0 + 1.2 * flat) as f32;
                    let f = (0.17 + 0.14 * flat) * (0.35 + 0.65 * hi01(h));
                    let (ox, oy) = opp.map_or((0.0, 0.0), |o| ((px[o] - mx) * f, (py[o] - my) * f));
                    nd.mx = (mx + ox - px[v]) as f32;
                    nd.my = (my + oy - py[v]) as f32;
                    nd.down = d;
                    let am_mid = if self.volc.on && self.volc.a && lv >= 1 { (self.volc.am(px[v] + nd.mx as f64, py[v] + nd.my as f64) * 256.0) as i64 } else { 0 };
                    nd.mid = if seed { (((((key[v] >> SB) - av[v]) + ((key[t] >> SB) - av[t])) >> 1) + am_mid << SB) | (((key[v] & SM) + (key[t] & SM)) >> 1) } else {
                        let w = e[kind][q];
                        let va = if hk == 3 { v == q + 1 } else { v == q };
                        if rl { (climb(0.75 * tl[t] + 0.25 * tl[v], key[t] >> SB, (if va { w[1] } else { w[0] }) as f64 * fac[v].max(fac[t])) << SB) + (key[t] & SM) + (w[2] as i64 >> 4) }
                        else { key[t] + ((((if va { w[1] } else { w[0] }) as f64 * fac[v].max(fac[t]) * 256.0) as i64) << SB) + (w[2] as i64 >> 4) + ((am_mid - av[t]).max(0) << SB) }
                    };
                }
                if inner && seed {
                    und[0] += 1;
                    let (mut low, mut at) = (0, v);
                    for d in 0..8u8 { if let Some((u, _, _)) = edge(v, d, n, &dt) { if fl[u] & (SEED | SEA) == 0 && key[u] != i64::MAX { let z = (key[v] >> SB) - (key[u] >> SB); if z > low { low = z; at = u; } } } }
                    if low > 0 {
                        und[1] += 1;
                        und[5] = und[5].max(low as usize);
                        if low > 4 * 256 {
                            und[2] += 1;
                            while fl[at] & SEED == 0 && dn[at] < 8 { at = nb(at, dn[at]); } // what the low land drains to
                            if fl[at] & SEED == 0 { und[3] += 1; } else if sa[at] > sa[v] { und[4] += 1; }
                        }
                    }
                }
                if lr[v] > 0.0 && nd.fl & BAD == 0 {
                    let l = ((nd.tx * nd.tx + nd.ty * nd.ty) as f64).sqrt().max(1e-6);
                    lakes.push(Lake { x: px[v], y: py[v], r: lr[v], ux: nd.tx as f64 / l, uy: nd.ty as f64 / l, h: key[v] >> SB, id: hash(s + 850 + lv as u64, x0 + i as i64, y0 + j as i64), lv: lv as u8,
                        dry: qs[v] != 1 || (q[v] as f64) < 3.0 * lr[v] * lr[v] / 1024.0 * (self.water(px[v], py[v], 0.0).2 - 0.3), bid: if bas[v] > 0 { basins[bas[v] as usize - 1].id } else { 0 } });
                }
            }
            nodes.push(nd);
        }
        Grid { x0, y0, w: n, h: n, nodes, lakes, basins, und, dangling }
    }
    /// (runoff per cell, aridity 0..1, evaporation of open water per cell, moisture of the air); all from two fields and the height
    fn water(&self, x: f64, y: f64, h: f64) -> (f64, f64, f64, f64) {
        let (t0, hum) = self.clim(x, y);
        let up = c01(h / 1500.0);
        let p = hum * (1.0 + 0.5 * up) + 0.12 * up;
        let pet = c01((t0 - 0.0065 * h + 4.0) / 34.0);
        ((1.1 * p - 0.42 * pet).max(0.02 * p), c01((0.45 * pet + 0.08 - p) / 0.3), (1.3 * pet - p).max(0.05), p)
    }
    fn cut(&self, lv: usize, rx: i64, ry: i64, fin: bool) -> Grid {
        let m = if fin { 10 } else { self.margin(lv) };
        let (x0, y0) = (rx * RN as i64, ry * RN as i64);
        let mut g = if fin { self.patch(lv, x0 - m as i64, y0 - m as i64, RN + 2 * m, RN + 2 * m) } else { self.compute(lv, x0 - m as i64, y0 - m as i64, RN + 2 * m) };
        if fin { self.finish(lv, &mut g); }
        let mut nodes = Vec::with_capacity(RN * RN);
        for j in 0..RN { nodes.extend_from_slice(&g.nodes[(j + m) * g.w + m..(j + m) * g.w + m + RN]); }
        let (bx, by, bs) = (x0 as f64 * SP[lv], y0 as f64 * SP[lv], RN as f64 * SP[lv]);
        let lakes = g.lakes.iter().filter(|l| { let r = if l.lv == lv as u8 && !fin { 0.0 } else { 2.2 * l.r }; l.x >= bx - r && l.y >= by - r && l.x < bx + bs + r && l.y < by + bs + r }).cloned().collect();
        let mut basins: Vec<Basin> = vec![];
        for q in nodes.iter_mut() { if q.bas > 0 { q.bas = join_basin(&mut basins, &g.basins[q.bas as usize - 1]); } }
        Grid { x0, y0, w: RN, h: RN, nodes, lakes, basins, und: g.und, dangling: g.dangling }
    }
    fn region(&self, src: usize, rx: i64, ry: i64) -> Arc<OnceLock<Grid>> { // src 0..3 raw levels, 4 and 5 the finished levels 2 and 3
        let c = self.cache[src].lock().unwrap().entry((rx, ry)).or_insert_with(|| Arc::new(OnceLock::new())).clone();
        c.get_or_init(|| if src < 4 { self.cut(src, rx, ry, false) } else { self.cut(src - 2, rx, ry, true) });
        c
    }
    fn patch(&self, src: usize, x0: i64, y0: i64, w: usize, h: usize) -> Grid {
        let mut g = Grid { x0, y0, w, h, nodes: vec![Node::default(); w * h], lakes: vec![], basins: vec![], und: [0; 6], dangling: 0 };
        let r = RN as i64;
        for ry in y0.div_euclid(r)..=(y0 + h as i64 - 1).div_euclid(r) { for rx in x0.div_euclid(r)..=(x0 + w as i64 - 1).div_euclid(r) {
            let c = self.region(src, rx, ry);
            let q = c.get().unwrap();
            let (xa, xb) = (x0.max(rx * r), (x0 + w as i64).min(rx * r + r));
            for y in y0.max(ry * r)..(y0 + h as i64).min(ry * r + r) {
                let (a, b) = (((y - ry * r) * r + xa - rx * r) as usize, ((y - y0) * w as i64 + xa - x0) as usize);
                let k = (xb - xa) as usize;
                g.nodes[b..b + k].copy_from_slice(&q.nodes[a..a + k]);
                if !q.basins.is_empty() { for z in b..b + k { if g.nodes[z].bas > 0 { g.nodes[z].bas = join_basin(&mut g.basins, &q.basins[g.nodes[z].bas as usize - 1]); } } }
            }
            for l in &q.lakes { if !g.lakes.iter().any(|o| o.id == l.id) { g.lakes.push(*l); } }
        } }
        g
    }
    /// water level of a closed basin: the height below which the lake is just large enough to evaporate the inflow
    fn blevel(&self, b: &Basin) -> i64 {
        if let Some(v) = self.lev.lock().unwrap().get(&b.id) { return *v; }
        let (w, h) = (((b.bb[2] - b.bb[0] + 3) * 8) as usize, ((b.bb[3] - b.bb[1] + 3) * 8) as usize);
        let p = self.patch(1, b.bb[0] * 8 - 8, b.bb[1] * 8 - 8, w, h);
        let k = p.basins.iter().position(|q| q.id == b.id).map_or(u16::MAX, |k| k as u16 + 1);
        let mut v: Vec<i64> = p.nodes.iter().filter(|q| q.bas == k).map(|q| b.deepen(q.key >> SB)).collect();
        v.sort();
        let need = b.q as f64 / b.e / CELLA[1] as f64;
        let l = if need < 1.0 || v.is_empty() { i64::MIN / 4 } else { v[(need as usize).min(v.len() - 1)].min(b.rim - 2 * 256) };
        self.lev.lock().unwrap().insert(b.id, l);
        l
    }
    /// the last step on a patch: flat valley floors along large rivers, closed basins deepened, moisture from the rivers
    fn finish(&self, lv: usize, g: &mut Grid) {
        let nn = g.nodes.len();
        let mut h: Vec<f64> = g.nodes.iter().map(|q| if q.key == i64::MAX { 0.0 } else { (q.key >> SB) as f64 / 256.0 }).collect();
        let mut ord: Vec<u32> = (0..nn as u32).filter(|&v| g.nodes[v as usize].key != i64::MAX).collect();
        ord.sort_unstable_by_key(|&v| g.nodes[v as usize].key);
        let sp = SP[lv];
        let mut vals: Vec<[f64; 12]> = vec![]; // x y dx dy l2 h dh w dw side floor slope, width of the water
        if lv >= 2 {
            let f = |a: i64| (a as f64 * sp / SP[1]).floor() as i64;
            let (qx, qy) = (f(g.x0) - 3, f(g.y0) - 3);
            let p = self.patch(1, qx, qy, (f(g.x0 + g.w as i64) + 4 - qx) as usize, (f(g.y0 + g.h as i64) + 4 - qy) as usize);
            let mut pts = vec![];
            for j in 1..p.h - 1 { for i in 1..p.w - 1 {
                let v = j * p.w + i;
                let n = &p.nodes[v];
                if n.fl & (SEA | BAD) != 0 || n.area < BIG { continue; }
                let up = p.ups(v);
                for z in 0..up.k.max(1) {
                    if up.k > 0 && z != up.m && p.nodes[up.a[z]].area < BIG { continue; }
                    self.curve(1, if up.k == 0 { None } else { Some(&p.nodes[up.a[z]]) }, n, z == up.m, p.mode(&up, z), 8, &p.lakes, &mut pts);
                    let wd: Vec<(f64, f64)> = pts.iter().map(|q| {
                        let s3 = self.steep(3, q.x, q.y, 1.0);
                        let flat = 1.0 - c01(s3 / 0.35);
                        ((3.5 + 11.0 * flat) * (q.a as f64 / KM2).sqrt() * (0.5 + gn(self.seed + 75, q.x / 2300.0, q.y / 2300.0) * 0.5 + 0.5), s3)
                    }).collect();
                    for k in 0..8 {
                        let (a, b) = (pts[k], pts[k + 1]);
                        let (dx, dy) = (b.x - a.x, b.y - a.y);
                        vals.push([a.x, a.y, dx, dy, (dx * dx + dy * dy).max(1e-9), a.h as f64 / 256.0, (b.h - a.h) as f64 / 256.0, wd[k].0, wd[k + 1].0 - wd[k].0, (1.05 * wd[k].1).max(0.16), 0.001 + 0.03 * wd[k].1, if b.w == 1 { river_w(b.q as f64 / KM2 * 2.0) } else { 0.0 }]);
                    }
                }
            } }
        }
        let cap = |s: &[f64; 12], x: f64, y: f64| {
            let (px, py) = (x - s[0], y - s[1]);
            let u = c01((px * s[2] + py * s[3]) / s[4]);
            let (qx, qy) = (px - u * s[2], py - u * s[3]);
            let d = (qx * qx + qy * qy).sqrt();
            let e = (d - s[7] - u * s[8]).max(0.0);
            (s[5] + u * s[6] + 0.8 + s[10] * d + s[9] * e * e / (e + 45.0), d, s[5] + u * s[6])
        };
        let green = |w: f64, d: f64, up: f64| (0.28 + 0.42 * c01(w / 14.0)) * c01(1.7 * (1.0 - d / (80.0 + 90.0 * w))) * c01(1.7 * (1.0 - up / (1.5 + 0.11 * w)));
        let mut far = vec![0f64; nn]; // green of the wide rivers
        for s in &vals {
            let r = s[7].max(s[7] + s[8]) + 45.0 + (500.0 / s[9]).min(2500.0);
            let c = |a: f64, o: i64, m: usize| ((a / sp).floor() as i64 - o).max(0).min(m as i64) as usize;
            for j in c(s[1].min(s[1] + s[3]) - r, g.y0, g.h)..c(s[1].max(s[1] + s[3]) + r + sp, g.y0, g.h) { for i in c(s[0].min(s[0] + s[2]) - r, g.x0, g.w)..c(s[0].max(s[0] + s[2]) + r + sp, g.x0, g.w) {
                let v = j * g.w + i;
                let q = &g.nodes[v];
                if q.fl & SEA != 0 { continue; }
                let u = cap(s, q.x, q.y).0;
                if u < h[v] && !(q.fl & SEED != 0 && q.area >= BIG * 9 / 10) { h[v] = u; }
            } }
        }
        for s in &vals {
            if s[11] < 2.5 { continue; }
            let r = 80.0 + 90.0 * s[11];
            let c = |a: f64, o: i64, m: usize| ((a / sp).floor() as i64 - o).max(0).min(m as i64) as usize;
            for j in c(s[1].min(s[1] + s[3]) - r, g.y0, g.h)..c(s[1].max(s[1] + s[3]) + r + sp, g.y0, g.h) { for i in c(s[0].min(s[0] + s[2]) - r, g.x0, g.w)..c(s[0].max(s[0] + s[2]) + r + sp, g.x0, g.w) {
                let v = j * g.w + i;
                if g.nodes[v].fl & SEA != 0 { continue; }
                let (_, d, l) = cap(s, g.nodes[v].x, g.nodes[v].y);
                let (x, y) = (g.nodes[v].x, g.nodes[v].y);
                let k = 0.55 + 1.15 * gn(self.seed + 76, x / 2700.0, y / 2700.0) + 0.45 * gn(self.seed + 77, x / 800.0, y / 800.0); // wide and narrow stretches
                far[v] = far[v].max(green(s[11], d / k.max(0.15), h[v] - l));
            } }
        }
        for l in g.lakes.iter_mut() { for s in &vals { let u = cap(s, l.x, l.y).0; if l.lv > 0 && u * 256.0 < l.h as f64 { l.h = (u * 256.0) as i64; } } }
        let lev: Vec<i64> = g.basins.iter().map(|b| self.blevel(b)).collect();
        let mut src: Vec<(f64, i64, f64)> = vec![(0.0, 0, 0.0); nn]; // the water this node drains to: level, path length, width
        for &v in &ord {
            let v = v as usize;
            let q = g.nodes[v];
            let (i, j) = ((v % g.w) as i64, (v / g.w) as i64);
            let t = if q.down < 8 && q.fl & END == 0 { let (a, b) = (i + DX[q.down as usize], j + DY[q.down as usize]); if a >= 0 && b >= 0 && a < g.w as i64 && b < g.h as i64 { Some((b * g.w as i64 + a) as usize) } else { None } } else { None };
            let mut wet = 0.0;
            if q.fl & LAKE != 0 {
                let mut best = 0.0;
                for l in &g.lakes { let d = l.sdf(q.x, q.y); if d < best { best = d; h[v] = l.h as f64 / 256.0; g.nodes[v].wat = if l.dry { if l.lv < 2 { 3 } else { 0 } } else { wet = [20.0, 8.0, 2.5, 1.0][l.lv as usize]; 1 }; } }
            }
            if let Some(t) = t { if h[v] < h[t] { h[v] = h[t]; } src[v] = src[t]; }
            if q.qs == 1 { wet = river_w(q.q as f64 / KM2 * 2.0).max(wet); }
            let sec = q.key & SM;
            if wet > 0.0 { src[v] = (h[v], sec, wet); }
            let (hr, sr, wr) = src[v];
            let mut m = if wr > 0.0 { green(wr.min(3.5), (sec - sr) as f64 * 8.0, h[v] - hr) } else { 0.0 };
            m = m.max(far[v]);
            g.nodes[v].m = m as f32;
        }
        let fin: Vec<i64> = (0..nn).map(|v| { let z = (h[v] * 256.0) as i64; let b = g.nodes[v].bas; if b > 0 { g.basins[b as usize - 1].deepen(z) } else { z } }).collect();
        for &v in &ord {
            let v = v as usize;
            let q = g.nodes[v];
            let (i, j) = ((v % g.w) as i64, (v / g.w) as i64);
            let sec = q.key & SM;
            let mut hm = fin[v];
            if q.down < 8 && q.fl & END == 0 { let (a, b) = (i + DX[q.down as usize], j + DY[q.down as usize]); if a >= 0 && b >= 0 && a < g.w as i64 && b < g.h as i64 { hm = (hm + fin[(b * g.w as i64 + a) as usize]) >> 1; } }
            let nd = &mut g.nodes[v];
            nd.key = (fin[v] << SB) + sec;
            nd.mid = if q.fl & END != 0 && q.fl & SINK == 0 { 0 } else { (hm << SB) + sec };
            if q.bas > 0 && q.fl & SEA == 0 {
                let b = &g.basins[q.bas as usize - 1];
                let l = lev[q.bas as usize - 1];
                if fin[v] < l { nd.wat = 2; } else if b.e > 0.75 && fin[v] < l.max(b.floor) + (b.rim - b.floor) / 14 { nd.wat = 3; }
            }
        }
        for l in g.lakes.iter_mut() { if l.bid != 0 { if let Some(b) = g.basins.iter().find(|b| b.id == l.bid) { l.h = b.deepen(l.h); } } }
    }
    fn node(&self, src: usize, x: i64, y: i64) -> Node {
        let r = RN as i64;
        self.region(src, x.div_euclid(r), y.div_euclid(r)).get().unwrap().nodes[(y.rem_euclid(r) * r + x.rem_euclid(r)) as usize]
    }
}
const BIG: i64 = 39062; // rivers of 40 km2 and more have a valley floor
fn join_basin(v: &mut Vec<Basin>, b: &Basin) -> u16 {
    if let Some(k) = v.iter().position(|q| q.id == b.id) { return k as u16 + 1; }
    v.push(b.clone());
    v.len() as u16
}
#[inline]
fn quad(v: usize, d: u8, n: usize) -> (usize, u8) { match d { 1 => (v, 0), 5 => (v.wrapping_sub(n + 1), 0), 3 => (v.wrapping_sub(1), 1), _ => (v.wrapping_sub(n), 1) } }
#[inline]
fn edge(v: usize, d: u8, n: usize, dt: &[u8]) -> Option<(usize, usize, usize)> { // neighbour, kind, index
    let (x, y) = (v % n, v / n);
    let (r, l, t, b) = (x + 1 < n, x > 0, y + 1 < n, y > 0);
    match d {
        0 if r => Some((v + 1, 0, v)),
        4 if l => Some((v - 1, 0, v - 1)),
        2 if t => Some((v + n, 1, v)),
        6 if b => Some((v - n, 1, v - n)),
        1 if r && t && dt[v] == 0 => Some((v + n + 1, 2, v)),
        5 if l && b && dt[v - n - 1] == 0 => Some((v - n - 1, 2, v - n - 1)),
        3 if l && t && dt[v - 1] == 1 => Some((v + n - 1, 2, v - 1)),
        7 if r && b && dt[v - n] == 1 => Some((v - n + 1, 2, v - n)),
        _ => None,
    }
}
fn par<T: Send>(n: usize, init: impl Fn() -> T + Sync, f: impl Fn(&mut T, usize) + Sync) -> Vec<T> {
    let k = AtomicUsize::new(0);
    std::thread::scope(|s| {
        let hs: Vec<_> = (0..3).map(|_| s.spawn(|| { let mut t = init(); loop { let i = k.fetch_add(1, Relaxed); if i >= n { break; } f(&mut t, i); } t })).collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

// ---------------------------------------------------------------- climate and colours
type C3 = [f64; 3];
fn mix(a: C3, b: C3, t: f64) -> C3 { let t = c01(t); [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t] }
impl World {
    fn clim(&self, x: f64, y: f64) -> (f64, f64) { // temperature at sea level, humidity 0..1
        let (s, qx, qy) = (self.seed, x / KM, y / KM);
        let (rx, ry) = (0.8 * qx + 0.6 * qy, 0.8 * qy - 0.6 * qx);
        let t = 15.0 + 16.0 * gn(s + 51, rx / 780.0, ry / 780.0) + 2.0 * gn(s + 52, qx / 140.0, qy / 140.0);
        let h = 0.5 + 0.85 * gn(s + 53, rx / 560.0, ry / 560.0) + 0.16 * gn(s + 54, qx / 120.0, qy / 120.0) + 0.05 * gn(s + 55, qx / 22.0, qy / 22.0);
        (t, c01(h))
    }
}
fn cover(t: f64, m: f64, slope: f64) -> C3 {
    let k: [(f64, C3); 6] = [(0.19, [222.0, 196.0, 146.0]), (0.30, [196.0, 182.0, 122.0]), (0.42, [150.0, 168.0, 92.0]), (0.60, [103.0, 141.0, 70.0]), (0.82, [66.0, 110.0, 56.0]), (1.1, [48.0, 96.0, 52.0])];
    let mut c = k[0].1;
    for i in 1..6 { if m > k[i - 1].0 { c = mix(k[i - 1].1, k[i].1, (m - k[i - 1].0) / (k[i].0 - k[i - 1].0)); } }
    c = mix(c, [146.0, 154.0, 108.0], (10.0 - t) / 7.0); // above the trees
    c = mix(c, [134.0, 124.0, 114.0], (slope - 0.60) / 0.75 + (5.0 - t) / 9.0 * c01(slope * 2.0)); // rock
    mix(c, [244.0, 246.0, 250.0], (-1.0 - t) / 4.0 - 0.5 * (slope - 0.7).max(0.0)) // snow
}
fn bmp(path: &str, w: usize, h: usize, f: impl Fn(usize) -> C3) {
    let row = (w * 3 + 3) / 4 * 4;
    let mut b = vec![0u8; 54 + row * h];
    b[0] = b'B'; b[1] = b'M';
    let n = b.len() as u32;
    for (o, v) in [(2, n), (10, 54), (14, 40), (18, w as u32), (22, h as u32), (34, (row * h) as u32)] { b[o..o + 4].copy_from_slice(&v.to_le_bytes()); }
    b[26] = 1; b[28] = 24;
    for y in 0..h { for x in 0..w { let c = f(y * w + x); let o = 54 + (h - 1 - y) * row + x * 3; for k in 0..3 { b[o + k] = c[2 - k].max(0.0).min(255.0) as u8; } } }
    std::fs::write(path, b).unwrap();
    let png = path.replace(".bmp", ".png");
    std::process::Command::new("sips").args(["-s", "format", "png", path, "--out", &png]).output().unwrap();
    std::fs::remove_file(path).ok();
}
const L: usize = 9; // layers: height, count, sea, lake, basin lake, salt, moisture, river, dry bed
struct Acc { v: Vec<[f32; L]> }
#[derive(Clone, Copy)]
struct Frame { x: f64, y: f64, km: f64, w: usize, h: usize } // top left in km, width in km, pixels
impl Frame { fn mpp(&self) -> f64 { self.km * KM / self.w as f64 } fn hkm(&self) -> f64 { self.km * self.h as f64 / self.w as f64 } }
struct Pen<'a> { wet: &'a (dyn Fn(f64) -> f64 + Sync), dry: f64 } // width in pixels for a water size in km2 (0 = none); smallest dry bed in km2
impl Acc {
    fn new(n: usize) -> Acc { Acc { v: vec![[0.0; L]; n] } }
    fn join(v: Vec<Acc>) -> Acc {
        let mut it = v.into_iter();
        let mut a = it.next().unwrap();
        for b in it { for (p, q) in a.v.iter_mut().zip(b.v) { for k in 0..7 { p[k] += q[k]; } for k in 7..9 { p[k] = p[k].max(q[k]); } } }
        a
    }
    fn stamp(&mut self, f: &Frame, x: f64, y: f64, r: f64, k: usize, al: f64) {
        let (px, py) = ((x - f.x * KM) / f.mpp() - 0.5, (y - f.y * KM) / f.mpp() - 0.5);
        for j in (py - r - 1.0).floor() as i64..=(py + r + 1.0).ceil() as i64 { for i in (px - r - 1.0).floor() as i64..=(px + r + 1.0).ceil() as i64 {
            if i < 0 || j < 0 || i >= f.w as i64 || j >= f.h as i64 { continue; }
            let d = ((i as f64 - px) * (i as f64 - px) + (j as f64 - py) * (j as f64 - py)).sqrt();
            let v = (al * c01(r + 0.5 - d) * c01(2.2 * r)) as f32;
            let o = &mut self.v[j as usize * f.w + i as usize][k];
            if v > *o { *o = v; }
        } }
    }
    fn rivers(&mut self, w: &World, lv: usize, g: &Grid, v: usize, f: &Frame, pen: &Pen, pts: &mut Vec<Pt>) {
        let n = &g.nodes[v];
        if n.fl & (SEA | BAD) != 0 || (n.qs != 1 && n.area < (pen.dry * KM2) as i64) { return; }
        let up = g.ups(v);
        let lev = if n.bas > 0 { w.blevel(&g.basins[n.bas as usize - 1]) } else { i64::MIN };
        for z in 0..up.k.max(1) {
            let u = if up.k == 0 { None } else { Some(&g.nodes[up.a[z]]) };
            let mode = g.mode(&up, z);
            if mode == 0 && u.map_or(false, |u| u.qs != 1 && u.area < (pen.dry * KM2) as i64) { continue; }
            let steps = ((SP[lv] / f.mpp() * 1.6) as usize / 2 * 2).max(6).min(60);
            w.curve(lv, u, n, z == up.m, mode, steps, &[], pts);
            for i in 0..steps {
                let (a, b) = (pts[i], pts[i + 1]);
                if a.h < lev { continue; }
                for s in 0..3 {
                    let t = s as f64 / 3.0;
                    let (x, y) = (a.x + t * (b.x - a.x), a.y + t * (b.y - a.y));
                    if a.w == 1 { self.stamp(f, x, y, 0.5 * (pen.wet)((a.q as f64 + t * (b.q - a.q) as f64) / KM2 * 2.0), 7, 1.0); }
                    else if a.a as f64 > pen.dry * KM2 { self.stamp(f, x, y, 0.45 + 0.006 * (a.a as f64 / KM2).sqrt(), 8, if a.w == 2 { 0.8 } else { 0.5 }); }
                }
            }
        }
    }
}
fn compose(w: &World, f: &Frame, v: &[[f32; L]], ex: f64, out: &str) {
    let (pw, ph, mpp) = (f.w, f.h, f.mpp());
    bmp(out, pw, ph, |i| {
        let (x, y) = (i % pw, i / pw);
        let h = |x: usize, y: usize| v[y * pw + x][0] as f64;
        let (gx, gy) = ((h((x + 1).min(pw - 1), y) - h(x.max(1) - 1, y)) / (2.0 * mpp), (h(x, (y + 1).min(ph - 1)) - h(x, y.max(1) - 1)) / (2.0 * mpp));
        let slope = (gx * gx + gy * gy).sqrt();
        let (nx, ny) = (-gx * ex, -gy * ex);
        let l = (nx * -0.55 + ny * -0.55 + 0.63) / ((nx * nx + ny * ny + 1.0).sqrt());
        let shade = 0.36 + 1.02 * l.max(0.0);
        let (wx, wy) = (f.x * KM + (x as f64 + 0.5) * mpp, f.y * KM + (y as f64 + 0.5) * mpp);
        let p = v[i].map(|z| z as f64);
        let t = w.clim(wx, wy).0 - 0.0065 * p[0];
        let air = w.water(wx, wy, p[0].max(0.0)).3;
        let patchy = 0.07 * gn(5, x as f64 / 75.0, y as f64 / 75.0) + 0.06 * gn(6, x as f64 / 19.0, y as f64 / 19.0);
        let mut col = cover(t, air.max(p[6]) + patchy * c01(air.max(p[6]) * 4.0 - 0.6), slope * (1.0 + mpp / 250.0).min(2.4));
        col = mix(col, [236.0, 231.0, 221.0], p[5]);
        col = mix(col, [186.0, 160.0, 118.0], 0.55 * p[8]);
        for k in 0..3 { col[k] *= shade; }
        col = mix(col, [70.0, 122.0, 165.0], p[3]);
        col = mix(col, [96.0, 158.0, 166.0], p[4]);
        col = mix(col, [56.0, 106.0, 156.0], p[7]);
        if p[2] > 0.0 {
            let dep = c01((-w.land(wx, wy).0 * 130.0).max(0.0) / 60.0);
            col = mix(col, mix([112.0, 165.0, 190.0], [38.0, 78.0, 122.0], dep.sqrt()), p[2]);
        }
        col
    });
}
fn node_map(w: &World, lv: usize, f: &Frame, ex: f64, pen: &Pen, out: &str) -> Vec<(i64, i64, i64)> {
    let rs = RN as f64 * SP[lv];
    let r = |a: f64| (a * KM / rs).floor() as i64;
    let mut list = vec![];
    for y in r(f.y)..=r(f.y + f.hkm()) { for x in r(f.x)..=r(f.x + f.km) { list.push((x, y)); } }
    let m = w.margin(lv);
    let res = par(list.len(), || (Acc::new(f.w * f.h), vec![], vec![]), |(a, pts, top), i| {
        let mut g = w.compute(lv, list[i].0 * 64 - m as i64, list[i].1 * 64 - m as i64, 64 + 2 * m);
        w.finish(lv, &mut g);
        let mut best = (0, 0, 0);
        for j in m - 1..m + 65 { for i in m - 1..m + 65 {
            let v = j * g.w + i;
            let n = g.nodes[v];
            a.rivers(w, lv, &g, v, f, pen, pts);
            let (px, py) = ((n.x - f.x * KM) / f.mpp(), (n.y - f.y * KM) / f.mpp());
            if i < m || j < m || i >= m + 64 || j >= m + 64 || px < 0.0 || py < 0.0 || px >= f.w as f64 || py >= f.h as f64 || n.key == i64::MAX { continue; }
            let o = &mut a.v[py as usize * f.w + px as usize];
            let mut h = n.key >> SB;
            if n.wat == 2 { h = h.max(w.blevel(&g.basins[n.bas as usize - 1])); }
            o[0] += h as f32 / 256.0;
            o[1] += 1.0;
            if n.fl & SEA != 0 { o[2] += 1.0; } else if n.wat > 0 { o[2 + n.wat as usize] += 1.0; }
            o[6] += n.m;
            if h > best.0 { best = (h, g.x0 + i as i64, g.y0 + j as i64); }
        } }
        top.push(best);
    });
    let (mut accs, mut tops) = (vec![], vec![]);
    for (a, _, t) in res { accs.push(a); tops.extend(t); }
    let mut a = Acc::join(accs);
    for i in 0..a.v.len() {
        let n = a.v[i][1];
        if n > 0.0 { for k in [0, 2, 3, 4, 5, 6] { a.v[i][k] /= n; } } else if i > 0 { for k in 0..7 { a.v[i][k] = a.v[i - 1][k]; } }
    }
    compose(w, f, &a.v, ex, out);
    tops.sort();
    tops.reverse();
    tops.truncate(12);
    tops
}

// ---------------------------------------------------------------- the rock: a stack of layers, tilted, folded and faulted
// w = h - tilt is the height within the stack; H(w) the hardness of the layer there; R(w) = the sum of dw / H, strictly rising.
// A climb of cost c from height h is up(tilt, h, c) = max(h, tilt + Rinv(R(h - tilt) + c)): in layer space it is today's, in blocks
// it is steep where the rock is hard. All numbers are chosen, not derived.
const WLO: f64 = -5000.0; // the table of layers covers this and
const WHI: f64 = 9000.0; // this; beyond it the rock is uniform
struct Rock { mode: u32, b: Vec<f64>, hd: Vec<f64>, r: Vec<f64>, seed: u64, fa: f64, th: f64 } // mode: 1 the stack, 2 far tilt, 4 folds, 8 faults
impl Rock {
    fn off() -> Rock { Rock { mode: 0, b: vec![], hd: vec![], r: vec![], seed: 0, fa: 1.0, th: 1.0 } }
    fn new(seed: u64, mode: u32, hone: bool) -> Rock {
        let lay = |i: i64| -> (f64, f64) {
            let h = hash(seed + 620, i, 5);
            let t = 12.0 * (150.0f64 / 12.0).powf(lo01(h)); // 12 to 150 blocks, log-spread
            let (c, v) = (hi01(h), lo01(hash(seed + 621, i, 6)));
            (t, if hone { 1.0 } else if c < 1.0 / 3.0 { 0.45 + 0.2 * v } else if c < 2.0 / 3.0 { 0.8 + 0.4 * v } else { 1.6 + 1.2 * v })
        };
        let (mut lo, mut hi): (Vec<(f64, f64)>, Vec<(f64, f64)>) = (vec![], vec![]);
        let (mut x, mut i) = (0.0, 0);
        while x < WHI { let l = lay(i); x += l.0; hi.push(l); i += 1; }
        let (mut x, mut i) = (0.0, -1);
        while x > WLO { let l = lay(i); x -= l.0; lo.push(l); i -= 1; }
        lo.reverse();
        let b0 = -lo.iter().map(|l| l.0).sum::<f64>(); // the lowest boundary (the scaling below changes hardness, not thickness)
        let mut ls = lo; ls.extend(hi);
        // scale the hardnesses so that over every ~600 blocks the mean of 1/H is 1: peaks keep their height
        let mut a = 0usize;
        let (mut len, mut sum) = (0.0, 0.0);
        let mut scale = |ls: &mut Vec<(f64, f64)>, a: usize, z: usize, len: f64, sum: f64| { for l in ls[a..z].iter_mut() { l.1 *= sum / len; } };
        for k in 0..ls.len() { len += ls[k].0; sum += ls[k].0 / ls[k].1; if len >= 600.0 || k + 1 == ls.len() { scale(&mut ls, a, k + 1, len, sum); a = k + 1; len = 0.0; sum = 0.0; } }
        let (mut b, mut hd, mut r) = (vec![b0], vec![], vec![0.0]);
        for l in &ls { b.push(b.last().unwrap() + l.0); hd.push(l.1); r.push(r.last().unwrap() + l.0 / l.1); }
        // R(0) = 0 by shifting
        let r0 = { let k = b.partition_point(|&x| x <= 0.0) - 1; r[k] + (0.0 - b[k]) / hd[k] };
        for v in r.iter_mut() { *v -= r0; }
        Rock { mode, b, hd, r, seed, fa: 1.0, th: 1.0 }
    }
    fn layer(&self, w: f64) -> usize { (self.b.partition_point(|&x| x <= w).max(1) - 1).min(self.hd.len() - 1) }
    fn r(&self, w: f64) -> f64 {
        if w <= self.b[0] { return self.r[0] + (w - self.b[0]); }
        if w >= *self.b.last().unwrap() { return *self.r.last().unwrap() + (w - self.b.last().unwrap()); }
        let k = self.layer(w);
        self.r[k] + (w - self.b[k]) / self.hd[k]
    }
    fn rinv(&self, p: f64) -> f64 {
        if p <= self.r[0] { return self.b[0] + (p - self.r[0]); }
        if p >= *self.r.last().unwrap() { return *self.b.last().unwrap() + (p - self.r.last().unwrap()); }
        let k = (self.r.partition_point(|&x| x <= p).max(1) - 1).min(self.hd.len() - 1);
        self.b[k] + (p - self.r[k]) * self.hd[k]
    }
    fn up(&self, t: f64, h: f64, cost: f64) -> f64 { (t + self.rinv(self.r(h - t) + cost)).max(h) }
    /// faults: long thin lines, a pure function of the 30 km cell they start in. (factor on the steepness, throw in blocks)
    fn fault(&self, x: f64, y: f64, node: f64) -> (f64, f64) {
        const FC: f64 = 30000.0;
        let (ci, cj) = ((x / FC).floor() as i64, (y / FC).floor() as i64);
        let (mut fac, mut thr) = (1.0f64, 0.0f64);
        for j in cj - 1..=cj + 1 { for i in ci - 1..=ci + 1 {
            let h = hash(self.seed + 640, i, j);
            if lo01(h) >= 0.6 { continue; }
            let h2 = hash(self.seed + 641, i, j);
            let (sx, sy) = ((i as f64 + lo01(h2)) * FC, (j as f64 + hi01(h2)) * FC);
            let (a, len) = (std::f64::consts::TAU * hi01(h), 12000.0 + 33000.0 * lo01(hash(self.seed + 642, i, j)));
            let (ux, uy) = (a.cos(), a.sin());
            let (px, py) = (x - sx, y - sy);
            let t = (px * ux + py * uy) / len;
            if t < -0.05 || t > 1.05 { continue; }
            let sd = px * uy - py * ux + 900.0 * gn(self.seed + 645, x / 4200.0, y / 4200.0) + 250.0 * gn(self.seed + 646, x / 1300.0, y / 1300.0); // signed distance to the line, which bends
            let d = sd.abs();
            let wd = 220.0f64.max(0.6 * node);
            let taper = smooth(t.min(1.0 - t) * 5.0);
            let f = 0.3 + 0.2 * lo01(hash(self.seed + 643, i, j));
            fac = fac.min(1.0 - (1.0 - f) * smooth(1.0 - d / wd) * taper);
            let amp = (50.0 + 250.0 * lo01(hash(self.seed + 644, i, j))) * self.th;
            thr += amp * taper * (smooth((sd + 25.0) / 50.0) - 0.5) * smooth(1.0 - d / 1500.0);
        } }
        (fac, thr)
    }
    /// the tilt of the stack at a place: far and slow, folds where ranges rose (weight m, youth age), the throw of faults
    fn tilt(&self, x: f64, y: f64, m: f64, age: f64, node: f64) -> f64 {
        let s = self.seed;
        let mut t = 0.0;
        if self.mode & 2 != 0 { t += self.fa * (1200.0 * gn(s + 601, x / 150000.0, y / 150000.0) + 300.0 * gn(s + 602, x / 40000.0, y / 40000.0)); }
        if self.mode & 4 != 0 && m > 0.0 {
            let (wx, wy) = (x + 900.0 * gn(s + 603, x / 9000.0, y / 9000.0), y + 900.0 * gn(s + 604, x / 9000.0, y / 9000.0));
            let (rx, ry) = (0.8 * wx - 0.6 * wy, 0.6 * wx + 0.8 * wy);
            t += m * (0.3 + 0.7 * age) * (1300.0 * gn(s + 605, rx / 7000.0, ry / 7000.0) + 450.0 * gn(s + 606, wx / 2800.0, wy / 2800.0));
        }
        if self.mode & 8 != 0 { t += self.fault(x, y, node).1; }
        t
    }
}
// ---------------------------------------------------------------- a volcano (#351, decision 4: a trial)
#[derive(Clone, Copy)]
struct Volc { on: bool, a: bool, vm: f64, vv: f64, x: f64, y: f64, r: f64, k: f64, sea: bool, s: u64 } // centre, mean radius R of the disc (blocks), Hv = k R, an island
impl Volc {
    fn off() -> Volc { Volc { on: false, a: false, vm: -0.7, vv: 1.5, x: 0.0, y: 0.0, r: 1.0, k: 0.0, sea: false, s: 0 } }
    fn hv(&self) -> f64 { self.k * self.r }
    /// distance from the centre in units of the radius in that direction (the edge is not a circle: R varies about 12% with the direction), and that radius
    fn rho(&self, x: f64, y: f64) -> (f64, f64) {
        let (dx, dy) = (x - self.x, y - self.y);
        let d = (dx * dx + dy * dy).sqrt();
        if d > 3.0 * self.r { return (99.0, self.r); }
        let (ux, uy) = if d > 1e-9 { (dx / d, dy / d) } else { (0.0, 0.0) };
        let k = smooth(d / (0.3 * self.r)); // the direction means nothing at the centre: the edge's shape fades in from there, or the steepness jumps from cell to cell at the summit
        let rl = self.r * (1.0 + k * (0.10 * gn(self.s + 780, 1.7 * ux + 0.31, 1.7 * uy + 0.57) + 0.04 * gn(self.s + 781, 4.9 * ux + 0.13, 4.9 * uy + 0.77)));
        (d / rl, rl)
    }
    fn inside(&self, x: f64, y: f64) -> bool { self.on && self.rho(x, y).0 < 1.0 }
    /// VA: the cone as a known function A(x, y) = Hv (1 - rho)^2 minus a bowl of 0.36 Hv inside rho 0.09; the climb only works on what is left (cost + max(0, A(v) - A(u))), lines are interpolated as h - A
    fn am(&self, x: f64, y: f64) -> f64 {
        if !self.on || !self.a { return 0.0; }
        let rho = self.rho(x, y).0;
        if rho >= 1.0 { return 0.0; }
        self.prof(rho)
    }
    fn prof(&self, rho: f64) -> f64 { let u = rho / 0.09; self.hv() * ((1.0 - rho) * (1.0 - rho) - if u < 1.0 { 0.36 * (1.0 - u * u) * (1.0 - u * u) } else { 0.0 }) }
    /// rim above floor of A
    fn bowl(&self) -> f64 { (0..=300).map(|i| self.prof(i as f64 * 0.0005)).fold(0.0, f64::max) - self.prof(0.0) }
    /// the height of the cone above its foot: Hv (1 - rho)^2, 0 outside the disc
    fn hc(&self, x: f64, y: f64) -> f64 { if !self.on { return 0.0; } let r = self.rho(x, y).0; if r >= 1.0 { 0.0 } else { self.hv() * (1.0 - r) * (1.0 - r) } }
    /// 1 inside the disc, fading to 0 at 1.25: the area factor (area^-0.406) would flatten a cone along its streams
    fn wf(&self, x: f64, y: f64) -> f64 { if !self.on { return 0.0; } smooth((1.25 - self.rho(x, y).0) / 0.25) }
    /// the land field of an island: positive inside the disc, zero at its foot, the sea floor falling away outside it
    fn lift(&self, x: f64, y: f64) -> f64 {
        let (rho, _) = self.rho(x, y);
        if rho < 1.0 { 0.004 * (1.0 - rho) } else if rho < 2.4 { -0.17 * (rho - 1.0) - 0.5 * (rho - 1.6).max(0.0).powi(2) } else { -1e9 }
    }
}
// ---------------------------------------------------------------- block level
struct Seg { x: f64, y: f64, dx: f64, dy: f64, len: f64, h: f64, g: f64, hw: f64, wet: bool, bed: bool, e0: f64, r2: f64, ci: f64 }
struct Ctx { ns: Vec<(f64, f64, f64, f64, f64, f64, f64, f64)>, segs: Vec<Seg>, lakes: Vec<Lake>, sv: f64, coast: bool }
#[derive(Clone, Copy)]
struct Col { g: f64, water: f64, kind: u8, m: f64, salt: f64 } // ground, water level, 0 dry 1 river 2 lake 3 sea 4 basin lake 5 dry bed
fn river_w(km2: f64) -> f64 { 1.0 + 0.55 * km2.sqrt() }
impl World {
    fn ctx(&self, cx: i64, cy: i64) -> Ctx {
        let (mx, my) = ((cx as f64 + 0.5) * 32.0, (cy as f64 + 0.5) * 32.0);
        let vd = self.volc.on && self.volc.rho(mx, my).0 < 1.2; // on a cone the gullies are deep: a line has to be taken from further away
        let (r, dl) = if vd { let d: i64 = std::env::var("VDL").ok().and_then(|v| v.parse().ok()).unwrap_or(13); (d + 1, d) } else { (7, if self.rock.mode != 0 { 5 } else { 3 }) }; // with rock a soft layer's valley wall reaches further than a cell's context: lines from 5 nodes away, not 3
        let g = self.patch(5, cx - r - 1, cy - r - 1, (2 * r + 3) as usize, (2 * r + 3) as usize);
        let mut c = Ctx { ns: vec![], segs: vec![], lakes: vec![], sv: 0.0, coast: false };
        c.sv = if self.volc.a { self.steep_v(3, mx, my, 1.0, self.volc.vv) } else { self.steep(3, mx, my, 1.0) }; // the valley model wants a steeper side than the climb's cost: the lines are lower than the ground a few cells away by more than the cheap climb allows
        c.lakes = g.lakes.iter().filter(|l| (l.x - mx).abs() < 2.2 * l.r + 60.0 && (l.y - my).abs() < 2.2 * l.r + 60.0).cloned().collect();
        let lev: Vec<f64> = g.basins.iter().map(|b| self.blevel(b) as f64 / 256.0).collect();
        let mut pts = vec![];
        for j in 1..g.h - 1 { for i in 1..g.w - 1 {
            let v = j * g.w + i;
            let n = &g.nodes[v];
            let d = (i as i64 - r - 1).abs().max((j as i64 - r - 1).abs());
            if n.fl & BAD != 0 { continue; }
            if d <= 3 { let hh = (n.key >> SB) as f64 / 256.0;
                let (tt, rho) = if self.rock.mode & 1 != 0 { let tt = self.tilt(n.x, n.y); (tt, self.rock.r(hh - tt)) } else { (0.0, hh) };
                c.ns.push((n.x, n.y, hh, n.m as f64, if n.bas > 0 { lev[n.bas as usize - 1] } else { -1e9 }, (n.wat == 3) as u8 as f64, tt, rho)); c.coast |= n.fl & SEA != 0; }
            if n.fl & SEA != 0 || n.area < 3 || (d > dl && river_w(n.area as f64 / KM2) * 0.5 + 40.0 < (d as f64 - 1.5) * 32.0) { continue; }
            let up = g.ups(v);
            for z in 0..up.k.max(1) {
                let mode = g.mode(&up, z);
                if up.k > 0 && z != up.m && mode != 1 && g.nodes[up.a[z]].area < 3 { continue; }
                self.curve(3, if up.k == 0 { None } else { Some(&g.nodes[up.a[z]]) }, n, z == up.m, mode, 6, &[], &mut pts);
                for q in pts.windows(2) {
                    let a = q[1].a as f64 / KM2;
                    let wet = q[1].w == 1;
                    let bed = !wet && a > 2.0;
                    let hw = if wet { 0.5 * river_w(q[1].q as f64 / KM2 * 2.0) } else if bed { (0.3 * river_w(a)).min(14.0) } else { 0.2 };
                    let (dx, dy) = (q[1].x - q[0].x, q[1].y - q[0].y);
                    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
                    let (a0, a1) = if self.volc.a { (self.volc.am(q[0].x, q[0].y), self.volc.am(q[1].x, q[1].y)) } else { (0.0, 0.0) }; // with VA the line is taken off the cone: its valley is cut in what is left
                    let (g, e0) = (((q[0].h - q[1].h) as f64 / 256.0 - (a0 - a1)) / len, if a > 0.15 { 5.0 + 1.5 * river_w(a) } else { 11.0 });
                    let k = (g / (1.1 * c.sv)).clamp(0.0, 0.95); // how steep the line is against its sides
                    let r = hw + e0 * (1.0 / (1.0 - k).sqrt() - 1.0);
                    c.segs.push(Seg { x: q[0].x, y: q[0].y, dx: dx / len, dy: dy / len, len, h: q[0].h as f64 / 256.0 - a0, g, hw, wet, bed, e0, r2: r * r, ci: 1.0 / (1.0 - k * k) });
                }
            }
        } }
        c
    }
    fn column(&self, c: &Ctx, x: f64, y: f64) -> Col {
        // a plane fitted to the nodes around the point
        let (mut w, mut sx, mut sy, mut sh, mut xx, mut xy, mut yy, mut xh, mut yh) = (1e-12, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let (mut mo, mut sa, mut kb, mut lev) = (0.0, 0.0, 0.0, -1e9);
        for n in &c.ns {
            let (dx, dy) = ((n.0 - x) / 32.0, (n.1 - y) / 32.0);
            let d = 1.0 - (dx * dx + dy * dy) / 2.7;
            if d <= 0.0 { continue; }
            let k = d * d * d;
            if k > kb { kb = k; lev = n.4; }
            mo += k * n.3; sa += k * n.5;
            w += k; sx += k * dx; sy += k * dy; sh += k * n.7;
            xx += k * dx * dx; xy += k * dx * dy; yy += k * dy * dy; xh += k * dx * n.7; yh += k * dy * n.7;
        }
        let (mx, my, mh) = (sx / w, sy / w, sh / w);
        let (a, b, d, e, f) = (xx / w - mx * mx + 0.04, xy / w - mx * my, yy / w - my * my + 0.04, xh / w - mx * mh, yh / w - my * mh);
        let det = a * d - b * b;
        let mut t = mh - (e * d - f * b) / det * mx - (f * a - e * b) / det * my;
        let rk = self.rock.mode & 1 != 0;
        let tx = if rk { self.tilt(x, y) } else { 0.0 };
        if rk { t = tx + self.rock.rinv(t); } // the plane was fitted in R, the stack is turned back with the tilt of this column
        let ac = if self.volc.a { self.volc.am(x, y) } else { 0.0 }; // the cone at this column
        let (mut up, mut near, mut rl, mut hw, mut bed) = (1e9, 1e9, 0.0, 0.0, false);
        for s in &c.segs {
            let (px, py) = (x - s.x, y - s.y);
            let a = px * s.dx + py * s.dy;
            let q2 = (px * px + py * py - a * a).max(0.0);
            // not the nearest point of the line but the cheapest to climb from: further down, the steeper the line
            let b = (a + (s.r2 + q2 * (s.ci - 1.0)).sqrt()).clamp(0.0, s.len);
            let e = ((q2 + (a - b) * (a - b)).sqrt() - s.hw).max(0.0);
            let p = if rk { self.rock.up(tx, s.h - s.g * b + ac, 0.3 + 1.1 * c.sv * e * e / (e + s.e0)) } else { s.h - s.g * b + ac + 0.3 + 1.1 * c.sv * e * e / (e + s.e0) };
            if p < up { up = p; }
            if s.wet || s.bed {
                let b = a.clamp(0.0, s.len);
                let q = (q2 + (a - b) * (a - b)).sqrt() - s.hw;
                if s.wet && q < near { near = q; rl = s.h - s.g * b + ac; hw = s.hw; }
                bed |= s.bed && q < 0.0;
            }
        }
        t += c01((near - 4.0) / 24.0) * (c.sv * 2.0).min(1.0) * (gn(self.seed + 71, x / 27.0, y / 27.0) + 0.4 * gn(self.seed + 72, x / 11.0, y / 11.0));
        t = t.min(up);
        let mut r = Col { g: t, water: -1e9, kind: if bed { 5 } else { 0 }, m: mo / w, salt: sa / w };
        if near <= 0.0 { r.g = rl - 0.6 - 0.35 * hw.sqrt(); r.water = rl; r.kind = 1; } else if near < 10.0 { r.g = t.max(rl + 0.3); }
        for l in &c.lakes {
            let d = l.sdf(x, y);
            let h = l.h as f64 / 256.0;
            if d < 0.0 { if l.dry { r.g = h; r.salt = (l.lv < 2) as u8 as f64; } else { r.g = h - (-d * 0.12).min(40.0) - 0.5; r.water = h; r.kind = 2; } }
            else if r.kind != 1 { if d < 14.0 { r.g = r.g.max(h + 0.3); } r.g = r.g.min(h + 0.4 + 1.2 * c.sv * d * d / (d + 8.0)).max(r.g.min(h + 0.3)); }
        }
        if r.g < lev { r.water = lev; r.kind = 4; }
        if c.coast {
            let k = self.land(x, y).0;
            if k < 0.0 { r.g = k * 130.0 * KM * 0.04; r.water = 0.0; r.kind = 3; } else if r.kind == 0 { r.g = r.g.max(0.3); }
        }
        r
    }
}
fn block_map(w: &World, f: &Frame, ex: f64, pen: Option<&Pen>, out: &str) {
    let mpp = f.mpp();
    let r = |a: f64| (a * KM / 32.0).floor() as i64;
    let (x0, x1, y0, y1) = (r(f.x), r(f.x + f.km), r(f.y), r(f.y + f.hkm()));
    let res = par((y1 - y0 + 1) as usize, || (Acc::new(f.w * f.h), vec![]), |(acc, pts), j| {
        for cx in x0..=x1 {
            let cy = y0 + j as i64;
            let rg = |c: i64, o: f64, n: usize| (((c as f64 * 32.0 - o * KM) / mpp - 0.5).ceil().max(0.0) as usize, (((c + 1) as f64 * 32.0 - o * KM) / mpp - 0.5).ceil().max(0.0).min(n as f64) as usize);
            let ((ia, ib), (ja, jb)) = (rg(cx, f.x, f.w), rg(cy, f.y, f.h));
            if let Some(p) = pen { let g = w.patch(5, cx - 1, cy - 1, 3, 3); acc.rivers(w, 3, &g, 4, f, p, pts); }
            if ia >= ib || ja >= jb { continue; }
            let c = w.ctx(cx, cy);
            for jy in ja..jb { for ix in ia..ib {
                let q = w.column(&c, f.x * KM + (ix as f64 + 0.5) * mpp, f.y * KM + (jy as f64 + 0.5) * mpp);
                let o = &mut acc.v[jy * f.w + ix];
                o[0] = if matches!(q.kind, 1..=4) { q.water } else { q.g } as f32;
                o[5] = q.salt as f32;
                o[6] = q.m as f32;
                match q.kind { 1 => o[7] = 1.0, 2 => o[3] = 1.0, 3 => o[2] = 1.0, 4 => o[4] = 1.0, 5 => o[8] = 0.8, _ => {} }
            } }
        }
    });
    let a = Acc::join(res.into_iter().map(|r| r.0).collect());
    compose(w, f, &a.v, ex, out);
}

// ---------------------------------------------------------------- a view from the ground: rays over the column heights
struct Lvl { res: f64, n: usize, x0: f64, y0: f64, v: Vec<[f32; 4]> } // ground or water surface, water flag, moisture, hardness of the rock
fn fill_level(w: &World, cx: f64, cy: f64, res: f64, n: usize) -> Lvl {
    let (x0, y0) = ((cx / res).floor() * res - n as f64 * res / 2.0, (cy / res).floor() * res - n as f64 * res / 2.0);
    let (c0, c1) = (((x0 / 32.0).floor() as i64), (((x0 + n as f64 * res) / 32.0).floor() as i64));
    let (r0, r1) = (((y0 / 32.0).floor() as i64), (((y0 + n as f64 * res) / 32.0).floor() as i64));
    let rows = (r1 - r0 + 1) as usize;
    let parts = par(rows, Vec::new, |o: &mut Vec<(usize, [f32; 4])>, j| {
        let cy = r0 + j as i64;
        let (ja, jb) = ((((cy as f64 * 32.0 - y0) / res - 0.5).ceil().max(0.0)) as usize, ((((cy + 1) as f64 * 32.0 - y0) / res - 0.5).ceil().max(0.0)).min(n as f64) as usize);
        if ja >= jb { return; }
        for cx in c0..=c1 {
            let (ia, ib) = ((((cx as f64 * 32.0 - x0) / res - 0.5).ceil().max(0.0)) as usize, ((((cx + 1) as f64 * 32.0 - x0) / res - 0.5).ceil().max(0.0)).min(n as f64) as usize);
            if ia >= ib { continue; }
            let c = w.ctx(cx, cy);
            for jy in ja..jb { for ix in ia..ib {
                let (x, y) = (x0 + (ix as f64 + 0.5) * res, y0 + (jy as f64 + 0.5) * res);
                let q = w.column(&c, x, y);
                let wet = matches!(q.kind, 1..=4);
                let hd = if w.rock.mode & 1 != 0 { w.rock.hd[w.rock.layer(q.g - w.tilt(x, y))] } else { 0.0 };
                o.push((jy * n + ix, [(if wet { q.water } else { q.g }) as f32, wet as u8 as f32, q.m as f32, hd as f32]));
            } }
        }
    });
    let mut v = vec![[0f32; 4]; n * n];
    for p in parts { for (i, a) in p { v[i] = a; } }
    if res > 1.0 { // a river is thinner than a sample: a dry sample next to water that lies hardly below it is water too
        let c = v.clone();
        for j in 1..n - 1 { for i in 1..n - 1 {
            if c[j * n + i][1] > 0.5 { continue; }
            let mut best: Option<f32> = None;
            for (a, b) in [(0i64, 1i64), (0, -1), (1, 0), (-1, 0), (1, 1), (1, -1), (-1, 1), (-1, -1)] { let z = c[((j as i64 + b) as usize) * n + (i as i64 + a) as usize]; if z[1] > 0.5 && (best.is_none() || z[0] > best.unwrap()) { best = Some(z[0]); } }
            if let Some(wl) = best { if c[j * n + i][0] < wl + 0.7 { v[j * n + i][0] = wl; v[j * n + i][1] = 1.0; } }
        } }
    }
    Lvl { res, n, x0, y0, v }
}
impl Lvl {
    fn has(&self, x: f64, y: f64, m: f64) -> bool { let e = self.n as f64 * self.res; x > self.x0 + m && y > self.y0 + m && x < self.x0 + e - m && y < self.y0 + e - m }
    fn at(&self, x: f64, y: f64) -> [f64; 4] {
        let (u, v) = ((x - self.x0) / self.res - 0.5, (y - self.y0) / self.res - 0.5);
        let (i, j) = ((u.floor().max(0.0) as usize).min(self.n - 2), (v.floor().max(0.0) as usize).min(self.n - 2));
        let (fu, fv) = (c01(u - i as f64), c01(v - j as f64));
        let g = |a: usize, b: usize| self.v[(j + b) * self.n + i + a];
        let mut o = [0.0; 4];
        for k in 0..4 { o[k] = (1.0 - fv) * ((1.0 - fu) * g(0, 0)[k] as f64 + fu * g(1, 0)[k] as f64) + fv * ((1.0 - fu) * g(0, 1)[k] as f64 + fu * g(1, 1)[k] as f64); }
        if k_is_flag(&g(0, 0), &g(1, 0), &g(0, 1), &g(1, 1)) { o[1] = 1.0 } else { o[1] = 0.0 }
        o
    }
}
fn k_is_flag(a: &[f32; 4], b: &[f32; 4], c: &[f32; 4], d: &[f32; 4]) -> bool { a[1] + b[1] + c[1] + d[1] >= 2.0 }
fn view(w: &World, lv: &[Lvl], fine: Option<&Lvl>, eye: [f64; 3], yaw: f64, pitch: f64, fov: f64, pw: usize, ph: usize, out: &str) {
    let (cy, sy, cp, sp_) = (yaw.to_radians().cos(), yaw.to_radians().sin(), pitch.to_radians().cos(), pitch.to_radians().sin());
    let (fx, fy, fz) = (cy * cp, sy * cp, sp_);
    let (rx, ry) = (-sy, cy); // right
    let (ux, uy, uz) = (-fz * cy, -fz * sy, cp); // up
    let tf = (fov.to_radians() * 0.5).tan();
    let sun = { let (a, b, c): (f64, f64, f64) = (0.55, 0.45, 0.70); let l = (a * a + b * b + c * c).sqrt(); [a / l, b / l, c / l] };
    let sample = |x: f64, y: f64| -> ([f64; 4], f64) { for l in lv { if l.has(x, y, l.res * 2.0) { return (l.at(x, y), l.res); } } let l = lv.last().unwrap(); (l.at(x.max(l.x0 + 20.0).min(l.x0 + l.n as f64 * l.res - 20.0), y.max(l.y0 + 20.0).min(l.y0 + l.n as f64 * l.res - 20.0)), l.res) };
    let horizon = [196.0, 211.0, 226.0];
    let sky = |dz: f64, dx: f64, dy: f64| -> C3 {
        let k = c01(dz * 2.2).sqrt();
        let mut c = mix(horizon, [84.0, 134.0, 200.0], k);
        let s = (dx * sun[0] + dy * sun[1] + dz * sun[2]).max(0.0);
        c = mix(c, [255.0, 244.0, 220.0], s.powi(24) * 0.6);
        c
    };
    // the colour of the ground at a place: cover by climate and slope, and on a steep face the layer of rock
    let albedo = |x: f64, y: f64, a: &[f64; 4], slope: f64| -> C3 {
        let tm = w.clim(x, y).0 - 0.0065 * a[0];
        let air = w.water(x, y, a[0].max(0.0)).3;
        let patchy = 0.07 * gn(5, x / 75.0, y / 75.0) + 0.06 * gn(6, x / 19.0, y / 19.0);
        let mut alb = cover(tm, air.max(a[2]) + patchy * c01(air.max(a[2]) * 4.0 - 0.6), slope * 0.9);
        if a[3] > 0.0 && slope > 0.55 { // hard layers grey-blue, soft ones red-brown
            let k = c01((a[3].ln() + 1.1) / 2.4);
            alb = mix(alb, mix([158.0, 112.0, 88.0], [96.0, 100.0, 112.0], k), c01((slope - 0.55) / 0.5));
        }
        if a[1] > 0.5 { alb = mix([40.0, 86.0, 128.0], [150.0, 180.0, 205.0], 0.25); }
        alb
    };
    let fogc = mix(horizon, [170.0, 190.0, 214.0], 0.3);
    // whole blocks near the eye: the ground rounded down to a block, the sides of the blocks drawn
    let bl = |ix: i64, iy: i64| -> Option<[f64; 4]> { let f = fine?; if ix < 0 || iy < 0 || ix >= f.n as i64 || iy >= f.n as i64 { return None; } let mut a = f.v[iy as usize * f.n + ix as usize].map(|z| z as f64); a[0] = a[0].floor(); Some(a) };
    let mut pix = vec![[0f64; 3]; pw * ph];
    let rows = par(ph, Vec::new, |o: &mut Vec<(usize, Vec<C3>)>, j| {
        let mut row = vec![[0.0; 3]; pw];
        for i in 0..pw {
            let (sx, sy2) = ((2.0 * (i as f64 + 0.5) / pw as f64 - 1.0) * tf * pw as f64 / ph as f64, (1.0 - 2.0 * (j as f64 + 0.5) / ph as f64) * tf);
            let (mut dx, mut dy, mut dz) = (fx + rx * sx + ux * sy2, fy + ry * sx + uy * sy2, fz + uz * sy2);
            let l = (dx * dx + dy * dy + dz * dz).sqrt();
            dx /= l; dy /= l; dz /= l;
            let mut start = 1.0;
            // blocks: 2D digital differential analyser over the columns of the fine grid
            if let Some(f) = fine {
                let (px, py) = (eye[0] - f.x0, eye[1] - f.y0);
                let (mut cx, mut cy) = (px.floor() as i64, py.floor() as i64);
                let (sxn, syn) = (if dx > 0.0 { 1 } else { -1 }, if dy > 0.0 { 1 } else { -1 });
                let (tdx, tdy) = (if dx != 0.0 { (1.0 / dx).abs() } else { 1e30 }, if dy != 0.0 { (1.0 / dy).abs() } else { 1e30 });
                let mut tmx = if dx > 0.0 { (cx as f64 + 1.0 - px) * tdx } else if dx < 0.0 { (px - cx as f64) * tdx } else { 1e30 };
                let mut tmy = if dy > 0.0 { (cy as f64 + 1.0 - py) * tdy } else if dy < 0.0 { (py - cy as f64) * tdy } else { 1e30 };
                let (mut tin, mut face) = (0.0, 0u8);
                let mut got: Option<C3> = None;
                loop {
                    let a = match bl(cx, cy) { Some(a) => a, None => break };
                    let tout = tmx.min(tmy);
                    let top = a[0];
                    let (zin, zout) = (eye[2] + dz * tin, eye[2] + dz * tout);
                    let hit = if tin > 0.0 && zin < top { Some((tin, face)) } else if zout < top { Some((((top - eye[2]) / dz).max(tin), 0u8)) } else { None };
                    if let Some((t, fc)) = hit {
                        let (x, y) = (f.x0 + cx as f64 + 0.5, f.y0 + cy as f64 + 0.5);
                        let gh = |ox: i64, oy: i64| bl(cx + ox, cy + oy).map_or(top, |z| z[0]);
                        let (gx, gy) = ((gh(2, 0) - gh(-2, 0)) / 4.0, (gh(0, 2) - gh(0, -2)) / 4.0);
                        let wet = a[1] > 0.5;
                        let (nx, ny, nz) = match fc { 1 => (-(sxn as f64), 0.0, 0.0), 2 => (0.0, -(syn as f64), 0.0), _ => (0.0, 0.0, 1.0) };
                        let slope = if fc == 0 { (gx * gx + gy * gy).sqrt() } else { (gx * gx + gy * gy).sqrt().max(0.9) };
                        let _ = slope;
                        // the same blocks in every world: grass (by climate) on top, soil on the side of the top 4 blocks, stone below
                        let zhit = eye[2] + dz * t;
                        let alb = if wet { albedo(x, y, &a, 0.0) } else if fc == 0 { albedo(x, y, &[a[0], a[1], a[2], 0.0], 0.0) } else if top - zhit < 4.0 { [104.0, 68.0, 44.0] } else { [128.0, 128.0, 134.0] };
                        let hz = hash(7, cx * 3 + fc as i64, cy * 7 + (eye[2] + dz * t).floor() as i64 * 13);
                        let tex = 1.0 + 0.07 * (lo01(hz) - 0.5);
                        let diff = (nx * sun[0] + ny * sun[1] + nz * sun[2]).max(0.0);
                        let sh = (0.30 + 0.85 * diff + 0.15 * (0.5 + 0.5 * nz)) * tex;
                        let mut c = [alb[0] * sh, alb[1] * sh, alb[2] * sh];
                        if wet { let fr = c01(0.1 + 0.8 * (1.0 - dz.abs()).powi(3)); c = mix(c, sky(-dz, dx, dy), fr); }
                        let fog = 1.0 - (-t / 9000.0).exp();
                        got = Some(mix(c, fogc, fog * 0.9));
                        break;
                    }
                    tin = tout;
                    if tmx < tmy { cx += sxn; tmx += tdx; face = 1; } else { cy += syn; tmy += tdy; face = 2; }
                }
                if let Some(c) = got { row[i] = c; continue; }
                start = tin.max(1.0);
            }
            let (mut t, mut hit) = (start, false);
            let mut tp = start;
            let maxd = 14000.0;
            while t < maxd {
                let (x, y, z) = (eye[0] + dx * t, eye[1] + dy * t, eye[2] + dz * t);
                let (a, res) = sample(x, y);
                let d = z - a[0];
                if d < 0.0 { hit = true; break; }
                if z > 4200.0 && dz > 0.0 { break; }
                tp = t;
                t += (0.45 * d).max(0.6 * res).min(300.0);
            }
            row[i] = if !hit { sky(dz, dx, dy) } else {
                let (mut a0, mut b0) = (tp, t);
                for _ in 0..8 { let m = 0.5 * (a0 + b0); let (x, y, z) = (eye[0] + dx * m, eye[1] + dy * m, eye[2] + dz * m); if z < sample(x, y).0[0] { b0 = m } else { a0 = m } }
                let t = b0;
                let (x, y) = (eye[0] + dx * t, eye[1] + dy * t);
                let (a, res) = sample(x, y);
                let e = res.max(1.0);
                let (hx, hy) = (sample(x + e, y).0[0] - sample(x - e, y).0[0], sample(x, y + e).0[0] - sample(x, y - e).0[0]);
                let wet = a[1] > 0.5;
                let (gx, gy) = (hx / (2.0 * e), hy / (2.0 * e));
                let (nx, ny, nz) = if wet { (0.0, 0.0, 1.0) } else { let l = (gx * gx + gy * gy + 1.0).sqrt(); (-gx / l, -gy / l, 1.0 / l) };
                let alb = albedo(x, y, &a, if wet { 0.0 } else { (gx * gx + gy * gy).sqrt() });
                let diff = (nx * sun[0] + ny * sun[1] + nz * sun[2]).max(0.0);
                let sh = 0.30 + 0.85 * diff + 0.15 * (0.5 + 0.5 * nz);
                let mut c = [alb[0] * sh, alb[1] * sh, alb[2] * sh];
                if wet { let fr = c01(0.1 + 0.8 * (1.0 - dz.abs()).powi(3)); c = mix(c, sky(-dz, dx, dy), fr); }
                let fog = 1.0 - (-t / 9000.0).exp();
                mix(c, fogc, fog * 0.9)
            };
        }
        o.push((j, row));
    });
    for r in rows { for (j, row) in r { for i in 0..pw { pix[j * pw + i] = row[i]; } } }
    bmp(out, pw, ph, |i| pix[i]);
}
/// the numbers of the brief: profile against Hv (1 - rho)^2, height at R/2 against Hv/4, the rim against the floor, water out of the crater
fn vmeas(w: &World) {
    if !w.volc.on { println!("vmeas: VOLC is not set"); return; }
    let (res, n) = (4.0, 2800usize);
    let l = fill_level(w, w.volc.x, w.volc.y, res, n);
    let h = |x: f64, y: f64| l.at(x, y)[0];
    let hv = w.volc.hv();
    // foot: the median ground between rho 1.02 and 1.12 on land
    let mut f: Vec<f64> = vec![];
    for k in 0..720 { let a = k as f64 * std::f64::consts::TAU / 720.0; for rr in [1.03, 1.06, 1.09] {
        let (x, y) = (w.volc.x + a.cos() * w.volc.r * rr, w.volc.y + a.sin() * w.volc.r * rr);
        if w.volc.rho(x, y).0 > 1.0 && l.has(x, y, 20.0) && l.at(x, y)[1] < 0.5 && w.landv(1, x, y).0 > 0.0 { f.push(h(x, y)); }
    } }
    f.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let foot = if f.is_empty() { 0.0 } else { f[f.len() / 2] };
    println!("volcano: R {:.0} Hv {:.0} blocks, foot {:.1} (median of {} samples)", w.volc.r, hv, foot, f.len());
    for rho in [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9] {
        let (mut sum, mut mn, mut mx, mut c) = (0.0, 1e9f64, -1e9f64, 0);
        for k in 0..360 {
            let a = k as f64 * std::f64::consts::TAU / 360.0;
            // along the ray find the point where rho (with the edge's shape) is the wanted one
            let (mut lo, mut hi) = (0.0, 2.0 * w.volc.r);
            for _ in 0..30 { let m = 0.5 * (lo + hi); if w.volc.rho(w.volc.x + a.cos() * m, w.volc.y + a.sin() * m).0 < rho { lo = m } else { hi = m } }
            let z = h(w.volc.x + a.cos() * lo, w.volc.y + a.sin() * lo) - foot;
            sum += z; mn = mn.min(z); mx = mx.max(z); c += 1;
        }
        let want = hv * (1.0 - rho) * (1.0 - rho);
        println!("  rho {rho:.1}: mean {:.0} (min {:.0}, max {:.0}) blocks above the foot, Hv (1-rho)^2 = {:.0}, ratio {:.2}", sum / c as f64, mn, mx, want, sum / c as f64 / want);
    }
    // crater: floor, rim along 72 rays
    let mut floor = 1e9f64;
    let mut fx = (0.0, 0.0);
    for j in 0..n { for i in 0..n { let x = l.x0 + (i as f64 + 0.5) * res; let y = l.y0 + (j as f64 + 0.5) * res; if w.volc.rho(x, y).0 < 0.15 { let z = l.v[j * n + i][0] as f64; if z < floor { floor = z; fx = (x, y); } } } }
    let (mut rims, mut rr) = (vec![], vec![]);
    for k in 0..72 {
        let a = k as f64 * std::f64::consts::TAU / 72.0;
        let (mut best, mut at) = (-1e9, 0.0);
        let mut d = 0.0; while d < 0.3 * w.volc.r { let z = h(w.volc.x + a.cos() * d, w.volc.y + a.sin() * d); if z > best { best = z; at = d; } d += 4.0; }
        rims.push(best); rr.push(at);
    }
    let rmin = rims.iter().cloned().fold(1e9, f64::min); let rmax = rims.iter().cloned().fold(-1e9, f64::max);
    let rmean = rims.iter().sum::<f64>() / 72.0; let rad = rr.iter().sum::<f64>() / 72.0;
    let apex = h(w.volc.x, w.volc.y);
    println!("crater: floor {:.0} at {:.0},{:.0} from the centre, rim lowest {:.0} highest {:.0} mean {:.0}, mean rim radius {:.0} blocks = {:.3} R; depth (lowest rim - floor) {:.0}, (mean rim - floor) {:.0}; ground at the centre {:.0}; rim above the foot {:.0} = {:.2} Hv", floor, fx.0 - w.volc.x, fx.1 - w.volc.y, rmin, rmax, rmean, rad, rad / w.volc.r, rmin - floor, rmean - floor, apex, rmean - foot, (rmean - foot) / hv);
    // water: nodes of level 3 inside the crater whose way down does not end in the sink
    let g = w.patch(3, ((w.volc.x - 0.3 * w.volc.r) / 32.0).floor() as i64, ((w.volc.y - 0.3 * w.volc.r) / 32.0).floor() as i64, (0.6 * w.volc.r / 32.0) as usize, (0.6 * w.volc.r / 32.0) as usize);
    let (mut inn, mut sink_n, mut out_n, mut wet_in, mut wet_out, mut wet_rim) = (0, 0, 0, 0, 0, 0);
    for j in 0..g.h { for i in 0..g.w {
        let nd = &g.nodes[j * g.w + i];
        if nd.fl & SEA != 0 || nd.key == i64::MAX || w.volc.rho(nd.x, nd.y).0 > 0.9 * rad / w.volc.r { continue; }
        inn += 1;
        let (mut a, mut b, mut k) = (i as i64, j as i64, 0);
        let end = loop { let q = &g.nodes[b as usize * g.w + a as usize]; if q.fl & SINK != 0 { break 1; } if q.down >= 8 || q.fl & END != 0 || k > 4000 { break 2; } a += DX[q.down as usize]; b += DY[q.down as usize]; k += 1; if a < 0 || b < 0 || a >= g.w as i64 || b >= g.h as i64 { break 3; } };
        if end == 1 { sink_n += 1; if nd.qs == 1 { wet_in += 1; } } else { out_n += 1; if nd.qs == 1 { wet_out += 1; } }
        if nd.qs == 1 && w.volc.rho(nd.x, nd.y).0 < 0.5 * rad / w.volc.r { wet_rim += 1; }
    } }
    println!("crater water: {inn} nodes of level 3 inside the rim radius: {sink_n} drain to the sink, {out_n} do not; wet nodes: {wet_in} drain to the sink, {wet_out} run out of the crater ({wet_rim} wet in the inner half)");
}
/// the share of flank columns (rho 0.15 to 0.9) with a step of more than 4 blocks to a neighbour (at 1 block), over 5 distances and 6 directions
fn vstep(w: &World) {
    if !w.volc.on { println!("vstep: VOLC is not set"); return; }
    let n = 256usize;
    let bands = [(0.15, 0.3), (0.3, 0.5), (0.5, 0.7), (0.7, 0.9)];
    let (mut tot, mut big) = ([0usize; 4], [0usize; 4]);
    for rr in [0.22, 0.4, 0.55, 0.7, 0.82] { for k in 0..6 {
        let a = k as f64 * 1.047 + 0.3;
        let (cx, cy) = (w.volc.x + a.cos() * w.volc.r * rr, w.volc.y + a.sin() * w.volc.r * rr);
        let l = fill_level(w, cx, cy, 1.0, n);
        let at = |i: usize, j: usize| l.v[j * n + i][0] as f64;
        for j in 1..n - 1 { for i in 1..n - 1 {
            let (x, y) = (l.x0 + i as f64 + 0.5, l.y0 + j as f64 + 0.5);
            let rho = w.volc.rho(x, y).0;
            let Some(b) = bands.iter().position(|b| rho >= b.0 && rho < b.1) else { continue };
            if l.v[j * n + i][1] > 0.5 { continue; }
            tot[b] += 1;
            let d = (at(i + 1, j) - at(i, j)).abs().max((at(i, j + 1) - at(i, j)).abs()).max((at(i - 1, j) - at(i, j)).abs()).max((at(i, j - 1) - at(i, j)).abs());
            if d > 4.0 { big[b] += 1; }
        } }
    } }
    let (t, b): (usize, usize) = (tot.iter().sum(), big.iter().sum());
    println!("steps over 4 blocks to a neighbour, flank columns rho 0.15 to 0.9: {:.3}% of {} ({})", 100.0 * b as f64 / t.max(1) as f64, t, bands.iter().enumerate().map(|(i, b)| format!("{:.2}-{:.2}: {:.3}%", b.0, b.1, 100.0 * big[i] as f64 / tot[i].max(1) as f64)).collect::<Vec<_>>().join(", "));
}
/// the most the ground rises above any place within 1152 blocks (a square of 2305), over the whole disc, at 8 blocks
fn vrise(w: &World) {
    if !w.volc.on { println!("vrise: VOLC is not set"); return; }
    let (n, k) = (1300usize, 144usize); // 10.4 km, 1152 blocks = 144 cells
    let l = fill_level(w, w.volc.x, w.volc.y, 8.0, n);
    let h: Vec<f32> = (0..n * n).map(|i| l.v[i][0]).collect();
    let mut m1 = h.clone();
    for j in 0..n { for i in 0..n { let (a, b) = (i.saturating_sub(k), (i + k).min(n - 1)); m1[j * n + i] = (a..=b).map(|x| h[j * n + x]).fold(f32::MAX, f32::min); } }
    let (mut best, mut at, mut sl) = (0f32, (0usize, 0usize), 0f64);
    for j in 0..n { for i in 0..n {
        let (a, b) = (j.saturating_sub(k), (j + k).min(n - 1));
        let lo = (a..=b).map(|y| m1[y * n + i]).fold(f32::MAX, f32::min);
        let (x, y) = (l.x0 + (i as f64 + 0.5) * 8.0, l.y0 + (j as f64 + 0.5) * 8.0);
        if w.volc.rho(x, y).0 > 1.1 || l.v[j * n + i][1] > 0.5 { continue; }
        if h[j * n + i] - lo > best { best = h[j * n + i] - lo; at = (i, j); sl = w.volc.rho(x, y).0; }
    } }
    println!("the most the ground rises above any place within 1152 blocks (square): {:.0} blocks at rho {:.2} ({:.0},{:.0} from the centre); a cone of Hv {:.0} on a plain gives at most 2 Hv/R x 1152 = {:.0}", best, sl, l.x0 + at.0 as f64 * 8.0 - w.volc.x, l.y0 + at.1 as f64 * 8.0 - w.volc.y, w.volc.hv(), 2.0 * w.volc.hv() / w.volc.r * 1152.0);
}
/// what a level 3 region (64 x 64 nodes) costs: inside the disc against well outside it; the levels under it are warm
fn vcost(w: &World) {
    if !w.volc.on { println!("vcost: VOLC is not set"); return; }
    let one = |x: f64, y: f64, name: &str| {
        let (rx, ry) = ((x / 32.0 / RN as f64).floor() as i64, (y / 32.0 / RN as f64).floor() as i64);
        let _ = w.cut(3, rx, ry, false);
        let t = Instant::now();
        let g = w.cut(3, rx, ry, false);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let c = cpu(); let _ = c;
        println!("level 3 region {name}: {:.0} ms (second run, lower levels cached), {} nodes", ms, g.nodes.len());
    };
    one(w.volc.x + 0.3 * w.volc.r, w.volc.y + 0.1 * w.volc.r, "inside the disc");
    one(w.volc.x + 3.0 * w.volc.r, w.volc.y, "3 R away");
}
/// does the grid of 32 block cells show? In rings of rho around the centre, at 1 block: the step of the ground across a cell border against the steps inside the cells
fn vgrid(w: &World) {
    if !w.volc.on { println!("vgrid: VOLC is not set"); return; }
    let n = 2400usize; // 2.4 km square around the centre (in the sea case the ground of the island)
    let l = fill_level(w, w.volc.x, w.volc.y, 1.0, n);
    let at = |i: usize, j: usize| l.v[j * n + i][0] as f64;
    for (lo, hi) in [(0.0, 0.1), (0.1, 0.2), (0.2, 0.3), (0.3, 0.4)] {
        let (mut sb, mut nb, mut si, mut ni, mut big) = (0.0, 0usize, 0.0, 0usize, 0usize);
        for j in 2..n - 2 { for i in 2..n - 2 {
            let (x, y) = (l.x0 + i as f64 + 0.5, l.y0 + j as f64 + 0.5);
            let rho = w.volc.rho(x, y).0;
            if rho < lo || rho >= hi || l.v[j * n + i][1] > 0.5 { continue; }
            for (di, dj) in [(1usize, 0usize), (0, 1)] {
                let d = (at(i + di, j + dj) - at(i, j)).abs();
                let (gx, gy) = (((l.x0 + i as f64 + 1.0) / 32.0).floor() as i64 - ((l.x0 + i as f64) / 32.0).floor() as i64, ((l.y0 + j as f64 + 1.0) / 32.0).floor() as i64 - ((l.y0 + j as f64) / 32.0).floor() as i64);
                let border = if di == 1 { gx != 0 } else { gy != 0 };
                if border { sb += d; nb += 1; big += (d > 3.0) as usize; } else { si += d; ni += 1; }
            }
        } }
        println!("grid rho {lo:.1} to {hi:.1}: step across a cell border {:.3} blocks, inside a cell {:.3} ({} borders), borders with a step over 3 blocks: {:.2}%", sb / nb.max(1) as f64, si / ni.max(1) as f64, nb, 100.0 * big as f64 / nb.max(1) as f64);
    }
}
/// locality with the volcano on: the same nodes from two windows 17 nodes apart, with the centre of the disc somewhere in them (the check of `test` looks at random places)
fn vloc(w: &World) {
    if !w.volc.on { println!("vloc: VOLC is not set"); return; }
    for lv in 1..4usize {
        let mg: &[usize] = if lv == 3 { &[16, 20, 24, 32, 48, 96] } else { &[8, 16, 24, 32] };
        let (cx, cy) = ((w.volc.x / SP[lv]).floor() as i64, (w.volc.y / SP[lv]).floor() as i64);
        let mut line = String::new();
        let mut cnt = 0;
        for &m in mg {
            let r = par(24, || [0usize; 6], |t, i| {
                let h = hash(5252 + lv as u64, i as i64, 0);
                let (ox, oy) = (20 + (lo01(h) * 40.0) as i64, 20 + (hi01(h) * 40.0) as i64);
                let (x, y) = (cx - ox, cy - oy);
                let (k, n) = (m as i64, 64 + 2 * m);
                let (a, b) = (w.compute(lv, x - k, y - k, n), w.compute(lv, x + 17 - k, y + 17 - k, n));
                for j in 17..64 { for i in 17..64 {
                    let (p, q) = (&a.nodes[(j + m) * n + i + m], &b.nodes[(j + m - 17) * n + i + m - 17]);
                    if p.fl & SEA != 0 && q.fl & SEA != 0 { continue; }
                    t[0] += 1;
                    t[1] += (p.key >> SB != q.key >> SB) as usize;
                    t[2] += (p.down != q.down) as usize;
                    t[3] += (p.area != q.area) as usize;
                    t[4] += (p.q != q.q || p.qs != q.qs) as usize;
                    t[5] += (p.key != q.key || p.down != q.down || p.area != q.area || p.q != q.q || p.mx != q.mx || p.mid != q.mid) as usize;
                } }
            });
            let t = r.iter().fold([0; 6], |mut a, b| { for k in 0..6 { a[k] += b[k]; } a });
            cnt = t[0];
            line += &format!(" | {}: {} {} {} {} any {}", m, t[1], t[2], t[3], t[4], t[5]);
        }
        println!("1 volcano locality L{lv}, {cnt} land nodes; margin: wrong height/down/area/water{line}");
        // how far apart the wrong heights are (blocks), at margin 16 and 32
        for &m in &[16usize, 32] {
            let r = par(24, Vec::new, |t: &mut Vec<f64>, i| {
                let h = hash(5252 + lv as u64, i as i64, 0);
                let (ox, oy) = (20 + (lo01(h) * 40.0) as i64, 20 + (hi01(h) * 40.0) as i64);
                let (x, y) = (cx - ox, cy - oy);
                let (k, n) = (m as i64, 64 + 2 * m);
                let (a, b) = (w.compute(lv, x - k, y - k, n), w.compute(lv, x + 17 - k, y + 17 - k, n));
                for j in 17..64 { for i in 17..64 {
                    let (p, q) = (&a.nodes[(j + m) * n + i + m], &b.nodes[(j + m - 17) * n + i + m - 17]);
                    if p.fl & SEA != 0 && q.fl & SEA != 0 { continue; }
                    let d = ((p.key >> SB) - (q.key >> SB)).abs() as f64 / 256.0;
                    if d > 0.0 { t.push(d); }
                } }
            });
            let mut v: Vec<f64> = r.into_iter().flatten().collect();
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let pk = |p: f64| if v.is_empty() { 0.0 } else { v[((v.len() - 1) as f64 * p) as usize] };
            println!("   L{lv} margin {m}: {} nodes with another height, difference in blocks p50 {:.2} p90 {:.2} p99 {:.2} max {:.2}", v.len(), pk(0.5), pk(0.9), pk(0.99), pk(1.0));
        }
    }
}
/// numbers for the rock: in the best young range within 1,500 km of the origin, a 6 km square at 4 blocks:
/// the share of mountain columns steeper than 45 and 60 degrees over 4 blocks, the spread of valley depth and of ridge distance
fn stats(w: &World) {
    let mut best = (0.0, 0.0, 0.0);
    for j in -60..60i64 { for i in -60..60i64 {
        let (x, y) = (i as f64 * 25.0 * KM, j as f64 * 25.0 * KM);
        if w.land(x, y).0 < 0.15 { continue; }
        let (m, age, _, _, _) = w.relief(x, y);
        let sc = m * (0.3 + age) - 1e-6 * (i * i + j * j) as f64;
        if sc > best.0 { best = (sc, x, y); }
    } }
    let (n, res) = (1500usize, 4.0);
    let t = Instant::now();
    let l = fill_level(w, best.1, best.2, res, n);
    let secs = t.elapsed().as_secs_f64();
    let h = |i: usize, j: usize| l.v[j * n + i][0] as f64;
    let (mut cnt, mut s45, mut s60) = (0usize, 0usize, 0usize);
    let mut mask = vec![false; n * n];
    let mut mk = vec![false; (n / 4 + 1) * (n / 4 + 1)]; // mountain, decided once per 4 x 4 samples
    for j in 0..n / 4 { for i in 0..n / 4 { mk[j * (n / 4 + 1) + i] = w.relief(l.x0 + (i * 4 + 2) as f64 * res, l.y0 + (j * 4 + 2) as f64 * res).0 > 0.5; } }
    for j in 1..n - 1 { for i in 1..n - 1 {
        let (x, y) = (l.x0 + (i as f64 + 0.5) * res, l.y0 + (j as f64 + 0.5) * res);
        if l.v[j * n + i][1] > 0.5 { continue; }
        if !mk[(j / 4) * (n / 4 + 1) + i / 4] { continue; }
        mask[j * n + i] = true;
        let c = h(i, j);
        let d = [h(i + 1, j), h(i - 1, j), h(i, j + 1), h(i, j - 1)].iter().map(|a| (a - c).abs() / res).fold(0.0, f64::max);
        cnt += 1; s45 += (d > 1.0) as usize; s60 += (d > 1.7320508) as usize;
    } }
    let (mut vd, mut rd): (Vec<f64>, Vec<f64>) = (vec![], vec![]);
    let mut series = |get: &dyn Fn(usize) -> (f64, bool)| {
        let v: Vec<(f64, bool)> = (0..n).map(|k| get(k)).collect();
        let sm: Vec<f64> = (0..n).map(|k| { let (a, b) = (k.max(16) - 16, (k + 16).min(n - 1)); v[a..=b].iter().map(|z| z.0).sum::<f64>() / (b - a + 1) as f64 }).collect();
        // zigzag with a hysteresis of 30 blocks: alternating ridges and valleys
        let (mut dir, mut hi, mut lo) = (0i32, (sm[0], 0usize), (sm[0], 0usize));
        let mut ext: Vec<(f64, usize, bool)> = vec![];
        for k in 1..n {
            let z = sm[k];
            if dir == 0 {
                if z > hi.0 { hi = (z, k); } if z < lo.0 { lo = (z, k); }
                if z > lo.0 + 30.0 { ext.push((lo.0, lo.1, false)); dir = 1; hi = (z, k); } else if z < hi.0 - 30.0 { ext.push((hi.0, hi.1, true)); dir = -1; lo = (z, k); }
            } else if dir > 0 {
                if z > hi.0 { hi = (z, k); } else if hi.0 - z > 30.0 { ext.push((hi.0, hi.1, true)); dir = -1; lo = (z, k); }
            } else if z < lo.0 { lo = (z, k); } else if z - lo.0 > 30.0 { ext.push((lo.0, lo.1, false)); dir = 1; hi = (z, k); }
        }
        for z in ext.windows(2) { if v[z[0].1].1 && v[z[1].1].1 { vd.push((z[0].0 - z[1].0).abs()); } }
        let r: Vec<&(f64, usize, bool)> = ext.iter().filter(|z| z.2 && v[z.1].1).collect();
        for z in r.windows(2) { rd.push((z[1].1 as f64 - z[0].1 as f64).abs() * res); }
    };
    for j in (8..n - 8).step_by(12) { series(&|k| (h(k, j), mask[j * n + k] || mask[j * n + k.min(n - 2).max(1)])); }
    for i in (8..n - 8).step_by(12) { series(&|k| (h(i, k), mask[k * n + i])); }
    let pick = |v: &mut Vec<f64>, p: f64| { if v.is_empty() { return 0.0; } v.sort_by(|a, b| a.partial_cmp(b).unwrap()); v[((v.len() - 1) as f64 * p) as usize] };
    let top = l.v.iter().map(|z| z[0] as f64).fold(f64::MIN, f64::max);
    println!("stats seed {} range at ({:.0}, {:.0}) km, {cnt} mountain columns: over 45 deg {:.1}%, over 60 deg {:.1}%; valley depth p10/50/90 {:.0} {:.0} {:.0} ({} pairs); ridge distance {:.0} {:.0} {:.0} blocks ({}); highest column {top:.0}; filled in {secs:.0} s",
        w.seed / 1000, best.1 / KM, best.2 / KM, 100.0 * s45 as f64 / cnt as f64, 100.0 * s60 as f64 / cnt as f64, pick(&mut vd, 0.1), pick(&mut vd, 0.5), pick(&mut vd, 0.9), vd.len(), pick(&mut rd, 0.1), pick(&mut rd, 0.5), pick(&mut rd, 0.9), rd.len());
}

/// where a plain has a low step in it (a layer that comes up): candidates every 20 km, a 1 km square each at 4 blocks
fn plains(w: &World) {
    let mut v: Vec<(f64, f64, f64, f64, f64)> = vec![];
    for j in -12..12i64 { for i in -12..12i64 {
        let (x, y) = (i as f64 * 20.0 * KM, j as f64 * 20.0 * KM);
        if w.land(x, y).0 < 0.25 { continue; }
        let r = w.relief(x, y);
        if r.0 > 0.0 || r.2 > 0.0 || w.clim(x, y).1 < 0.5 { continue; }
        let l = fill_level(w, x, y, 4.0, 250);
        let n = 250;
        let (mut cnt, mut step, mut wet, mut hmin, mut hmax) = (0, 0.0f64, 0, f64::MAX, f64::MIN);
        for jj in 1..n - 1 { for ii in 1..n - 1 { let c = l.v[jj * n + ii]; if c[1] > 0.5 { wet += 1; } let h = c[0] as f64; hmin = hmin.min(h); hmax = hmax.max(h); let d = (l.v[jj * n + ii + 1][0] as f64 - h).abs().max((l.v[(jj + 1) * n + ii][0] as f64 - h).abs()); if d > 1.5 { cnt += 1; step = step.max(d); } } }
        if wet < 3000 && cnt > 6 && cnt < 3000 { v.push((cnt as f64, x / KM, y / KM, step, hmax - hmin)); }
    } }
    v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().reverse());
    for z in v.iter().take(8) { println!("plain candidate at ({:.1}, {:.1}) km: {} columns with a step over 1.5 blocks per 4, biggest {:.0}, range {:.0}", z.1, z.2, z.0, z.3, z.4); }
}

/// a section through the land along a line, the rock in its layers (hard grey-blue, soft red-brown), 1 block to a pixel across
fn section(w: &World, a: (f64, f64), b: (f64, f64), out: &str) {
    let (pw, ph) = (1600usize, 800usize);
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let mut cols: Vec<(f64, f64, f64, f64)> = vec![]; // ground, water, tilt, x
    let (mut cc, mut ctx) = ((i64::MIN, i64::MIN), None);
    for i in 0..pw {
        let t = (i as f64 + 0.5) / pw as f64;
        let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        let c = ((x / 32.0).floor() as i64, (y / 32.0).floor() as i64);
        if c != cc { ctx = Some(w.ctx(c.0, c.1)); cc = c; }
        let q = w.column(ctx.as_ref().unwrap(), x, y);
        cols.push((q.g, if matches!(q.kind, 1..=4) { q.water } else { -1e9 }, w.tilt(x, y), i as f64 * len / pw as f64));
    }
    let (lo, hi) = (cols.iter().map(|c| c.0).fold(f64::MAX, f64::min), cols.iter().map(|c| c.0).fold(f64::MIN, f64::max));
    let zmin = lo - 40.0;
    let sc = ((hi - lo + 120.0) / ph as f64).max(len / pw as f64); // blocks per pixel, vertical; never finer than across
    println!("section {:.0} blocks long, ground {lo:.0} to {hi:.0}, {:.2} blocks a pixel across, {sc:.2} down", len, len / pw as f64);
    bmp(out, pw, ph, |i| {
        let (px, py) = (i % pw, i / pw);
        let z = zmin + (ph - 1 - py) as f64 * sc;
        let (g, wt, t, _) = cols[px];
        if z > g.max(wt) { return mix([214.0, 226.0, 240.0], [170.0, 196.0, 225.0], py as f64 / ph as f64); }
        if z > g { return [58.0, 110.0, 160.0]; }
        if w.rock.mode & 1 == 0 { return [128.0, 118.0, 108.0]; }
        let k = w.rock.layer(z - t);
        let k1 = w.rock.layer(z - 0.5 * sc - t);
        let hd = w.rock.hd[k];
        let kk = c01((hd.ln() + 1.1) / 2.4);
        let mut c = mix([176.0, 120.0, 92.0], [96.0, 104.0, 120.0], kk);
        c = mix(c, [c[0] * 0.8, c[1] * 0.8, c[2] * 0.8], (k % 2) as f64 * 0.5);
        if k != k1 { c = [c[0] * 0.55, c[1] * 0.55, c[2] * 0.55]; }
        if z > g - 1.0 * sc { c = mix(c, [60.0, 90.0, 52.0], 0.7); }
        c
    });
}

/// specks: columns that stand out of their neighbours by 2 blocks or more (1 block columns, a 1 km square): real ledges or fit noise?
fn specks(w: &World, x: f64, y: f64) {
    let n = 1024;
    let l = fill_level(w, x * KM, y * KM, 1.0, n);
    let h = |i: usize, j: usize| l.v[j * n + i][0].floor() as f64;
    let (mut c, mut sp, mut spg, mut ledge) = (0usize, 0usize, 0usize, 0usize);
    for j in 2..n - 2 { for i in 2..n - 2 {
        if l.v[j * n + i][1] > 0.5 { continue; }
        c += 1;
        let (a, b) = (h(i - 1, j) + h(i + 1, j) - 2.0 * h(i, j), h(i, j - 1) + h(i, j + 1) - 2.0 * h(i, j));
        let gr = ((h(i + 2, j) - h(i - 2, j)).abs() + (h(i, j + 2) - h(i, j - 2)).abs()) / 4.0;
        if a.abs() >= 2.0 || b.abs() >= 2.0 { sp += 1; if gr < 0.35 { spg += 1; } }
        // a ledge: the same height two columns in a row on one side and 2 or more lower on the other
        if (h(i + 1, j) - h(i, j)).abs() >= 2.0 && (h(i, j) - h(i - 1, j)).abs() < 1.0 && (h(i + 2, j) - h(i + 1, j)).abs() < 1.0 { ledge += 1; }
    } }
    println!("specks at ({x}, {y}) km, {c} dry columns: {sp} stand out by 2 blocks or more ({:.2}%), {spg} of them on a gentle slope; {ledge} one-column-wide ledges of 2 blocks or more", 100.0 * sp as f64 / c as f64);
}

/// the dip of the layers in the ranges: percentiles of the angle of the tilt's gradient (degrees), where the range weight is over 0.5
fn dips(w: &World, cx: f64, cy: f64) {
    let mut v: Vec<f64> = vec![];
    for j in 0..120 { for i in 0..120 {
        let (x, y) = (cx * KM + (i as f64 - 60.0) * 100.0, cy * KM + (j as f64 - 60.0) * 100.0);
        if w.relief(x, y).0 < 0.5 { continue; }
        let (gx, gy) = ((w.tilt(x + 25.0, y) - w.tilt(x - 25.0, y)) / 50.0, (w.tilt(x, y + 25.0) - w.tilt(x, y - 25.0)) / 50.0);
        v.push((gx * gx + gy * gy).sqrt().atan().to_degrees());
    } }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p = |q: f64| if v.is_empty() { 0.0 } else { v[((v.len() - 1) as f64 * q) as usize] };
    println!("dip in the ranges at ({cx}, {cy}) km, {} places: p10/50/90/99 {:.1} {:.1} {:.1} {:.1} degrees", v.len(), p(0.1), p(0.5), p(0.9), p(0.99));
}

/// places in a 16 km frame where the dip is about 20 degrees: a line along the dip direction, for a section that shows slanted layers
fn dipfind(w: &World, x0: f64, y0: f64) {
    let mut n = 0;
    for j in 0..40 { for i in 0..40 {
        let (x, y) = ((x0 + 0.2 + 0.4 * i as f64) * KM, (y0 + 0.2 + 0.4 * j as f64) * KM);
        if w.relief(x, y).0 < 0.7 { continue; }
        let (gx, gy) = ((w.tilt(x + 25.0, y) - w.tilt(x - 25.0, y)) / 50.0, (w.tilt(x, y + 25.0) - w.tilt(x, y - 25.0)) / 50.0);
        let d = (gx * gx + gy * gy).sqrt();
        if d.atan().to_degrees() < 18.0 || d.atan().to_degrees() > 26.0 { continue; }
        // does the dip hold along 500 blocks each side?
        let (ux, uy) = (gx / d, gy / d);
        let ok = (-10..=10).all(|k| { let (a, b) = (x + ux * 50.0 * k as f64, y + uy * 50.0 * k as f64); let (hx, hy) = ((w.tilt(a + 25.0, b) - w.tilt(a - 25.0, b)) / 50.0, (w.tilt(a, b + 25.0) - w.tilt(a, b - 25.0)) / 50.0); let z = (hx * hx + hy * hy).sqrt().atan().to_degrees(); z > 12.0 && z < 32.0 });
        if ok && n < 8 { n += 1; println!("dip {:.0} deg at ({:.3}, {:.3}) km along ({:.3}, {:.3}) -> section from ({:.3}, {:.3}) to ({:.3}, {:.3})", d.atan().to_degrees(), x / KM, y / KM, ux, uy, (x - 500.0 * ux) / KM, (y - 500.0 * uy) / KM, (x + 500.0 * ux) / KM, (y + 500.0 * uy) / KM); }
    } }
}
// ---------------------------------------------------------------- tests
extern "C" { fn clock_gettime(id: i32, t: *mut [i64; 2]) -> i32; }
fn cpu() -> f64 { let mut t = [0i64; 2]; unsafe { clock_gettime(16, &mut t); } t[0] as f64 * 1e3 + t[1] as f64 / 1e6 } // processor time of this thread in ms (macOS)
fn tests(w: &World, f: &Frame, f2: &Frame, f3: &Frame, fb: &Frame, nile: &Frame) {
    let ix = |a: f64, lv: usize| (a * KM / SP[lv]).floor() as i64;
    // 1 locality: the same nodes from two windows 17 nodes apart
    for lv in if std::env::var("ONLY6").is_ok() { 4 } else { std::env::var("LOC").ok().and_then(|v| v.parse().ok()).unwrap_or(0) }..4usize {
        let mg: &[usize] = if lv == 0 { &[8, 16, 24, 32, 48, 64] } else { &[4, 8, 12, 16, 20, 24] };
        let places = if lv == 0 { 10 } else { 40 };
        let mut line = String::new();
        let mut cnt = 0;
        for &m in mg {
            let r = par(places, || [0usize; 6], |t, i| {
                let h = hash(4242 + lv as u64, i as i64, 0);
                let (x, y) = if lv == 0 { (ix(-3000.0 + 6000.0 * lo01(h), 0), ix(-3000.0 + 6000.0 * hi01(h), 0)) } else { (ix(f.x + f.km * lo01(h), lv), ix(f.y + f.hkm() * hi01(h), lv)) };
                let (k, n) = (m as i64, 64 + 2 * m);
                let (a, b) = (w.compute(lv, x - k, y - k, n), w.compute(lv, x + 17 - k, y + 17 - k, n));
                for j in 17..64 { for i in 17..64 {
                    let (p, q) = (&a.nodes[(j + m) * n + i + m], &b.nodes[(j + m - 17) * n + i + m - 17]);
                    if p.fl & SEA != 0 && q.fl & SEA != 0 { continue; }
                    t[0] += 1;
                    t[1] += (p.key >> SB != q.key >> SB) as usize;
                    t[2] += (p.down != q.down) as usize;
                    t[3] += (p.area != q.area) as usize;
                    t[4] += (p.q != q.q || p.qs != q.qs) as usize;
                    t[5] += (p.key != q.key || p.down != q.down || p.area != q.area || p.q != q.q || p.mx != q.mx || p.mid != q.mid) as usize;
                } }
            });
            let t = r.iter().fold([0; 6], |mut a, b| { for k in 0..6 { a[k] += b[k]; } a });
            cnt = t[0];
            line += &format!(" | {}: {} {} {} {} any {}", m, t[1], t[2], t[3], t[4], t[5]);
        }
        println!("1 locality L{lv}, {cnt} land nodes; margin: wrong height/down/area/water{line}");
    }
    // 8 hardness one everywhere (every layer 1, the whole rock code on, tilt and faults off) against no rock: the node heights agree
    if w.rock.mode == 0 {
        let mut w1 = World::new(w.seed);
        w1.rock = Rock::new(w.seed, 1, true);
        for lv in 2..4usize {
            let (mut n, mut same, mut worst, mut down) = (0usize, 0usize, 0i64, 0usize);
            for k in 0..6i64 {
                let h = hash(4343 + lv as u64, k, 0);
                let (x, y) = (ix(f2.x + f2.km * lo01(h), lv), ix(f2.y + f2.hkm() * hi01(h), lv));
                let (a, b) = (w.compute(lv, x - 16, y - 16, 96), w1.compute(lv, x - 16, y - 16, 96));
                for (p, q) in a.nodes.iter().zip(b.nodes.iter()) {
                    if p.fl & SEA != 0 || p.key == i64::MAX { continue; }
                    n += 1;
                    let d = ((p.key >> SB) - (q.key >> SB)).abs();
                    same += (d == 0) as usize; worst = worst.max(d); down += (p.down != q.down) as usize;
                }
            }
            println!("8 hardness one L{lv}: {n} land nodes, {same} with the same height, at most {worst} (1/256 block) apart, {down} with another way down");
        }
    }
    if std::env::var("LOC").is_ok() { return; } // LOC=1: the locality check only
    // 2 downhill, ends; 6 one line of water
    for (name, src, g) in [("L1 1000 km", 1usize, f), ("L2 128 km", 4, f2), ("L3 16 km", 5, f3), ("L2 nile", 4, nile)] {
        let lv = if src < 4 { src } else { src - 2 };
        let (x0, y0, x1, y1) = (ix(g.x, lv), ix(g.y, lv), ix(g.x + g.km, lv), ix(g.y + g.hkm(), lv));
        let mut memo: HashMap<(i64, i64), u8> = HashMap::new(); // 1 sea 2 inland sea 3 closed basin 4 stuck 5 loop
        let (mut n, mut uphill, mut ends) = (0, 0, [0usize; 6]);
        let mut rg: HashMap<(i64, i64), Arc<OnceLock<Grid>>> = HashMap::new();
        let mut get = |x: i64, y: i64| { let k = (x.div_euclid(64), y.div_euclid(64)); let g = rg.entry(k).or_insert_with(|| w.region(src, k.0, k.1)); g.get().unwrap().nodes[(y.rem_euclid(64) * 64 + x.rem_euclid(64)) as usize] };
        for y in y0..y1 { for x in x0..x1 {
            if get(x, y).fl & SEA != 0 { continue; }
            n += 1;
            let (mut p, mut path) = ((x, y), vec![]);
            let e = loop {
                if let Some(e) = memo.get(&p) { break *e; }
                if path.len() > 60000 { break 5; }
                let q = get(p.0, p.1);
                path.push(p);
                if q.fl & SINK != 0 { break 3; }
                if q.down >= 8 || q.fl & BAD != 0 { break 4; }
                if q.fl & END != 0 { break if w.land(q.x + 1.6 * q.mx as f64, q.y + 1.6 * q.my as f64).1 { 2 } else { 1 }; }
                let t = (p.0 + DX[q.down as usize], p.1 + DY[q.down as usize]);
                if get(t.0, t.1).key >> SB > q.key >> SB { uphill += 1; }
                p = t;
            };
            for p in path { memo.insert(p, e); }
            ends[e as usize] += 1;
        } }
        println!("2 downhill {name}: {n} land nodes, {} steps checked, uphill {uphill}; ends in sea {} inland sea {} closed basin {} stuck {} loop {}", memo.len(), ends[1], ends[2], ends[3], ends[4], ends[5]);
        let g = w.patch(src, x0, y0, (x1 - x0) as usize, (y1 - y0) as usize);
        let (mut wet, mut dried, mut again) = (0, 0, 0);
        for j in 1..g.h - 1 { for i in 1..g.w - 1 {
            let v = j * g.w + i;
            let up = g.ups(v);
            let any = |s: u8| (0..up.k).any(|z| g.nodes[up.a[z]].qs == s);
            let q = &g.nodes[v];
            if q.fl & (SEA | BAD) != 0 { continue; }
            wet += (q.qs == 1) as usize;
            dried += (q.qs == 2 && any(1)) as usize;
            if q.qs == 1 && any(2) && !any(1) {
                again += 1;
                let dry: Vec<bool> = (0..up.k).filter(|&z| g.nodes[up.a[z]].qs == 2).map(|z| g.nodes[up.a[z]].fl & SEED != 0).collect();
                println!("  again at {:.0} {:.0} km: on a parent river {}, the dry arms on a parent river {:?}, node in region {} {}", q.x / KM, q.y / KM, q.fl & SEED != 0, dry, (x0 + i as i64).rem_euclid(64), (y0 + j as i64).rem_euclid(64));
            }
        } }
        println!("6 one line {name}: {wet} nodes with water, {dried} places where a river dries up, {again} where it starts again without a tributary");
    }
    if std::env::var("ONLY6").is_ok() { return; }
    // 3 never undercut
    for lv in 1..4 {
        let (mut a, mut d) = ([0usize; 6], 0);
        for g in w.cache[lv].lock().unwrap().values() { if let Some(g) = g.get() { for k in 0..5 { a[k] += g.und[k]; } a[5] = a[5].max(g.und[5]); d += g.dangling; } }
        println!("3 undercut L{lv}: {} nodes on a parent river, {} with lower land beside them, {} more than 4 blocks (coast {}, beside a larger river {}), at most {:.1}; {d} without a way down", a[0], a[1], a[2], a[3], a[4], a[5] as f64 / 256.0);
    }
    let (bx, by) = ((fb.x * KM / 32.0) as i64, (fb.y * KM / 32.0) as i64);
    let r = par(32, || [0usize; 3], |t, j| { for i in 0..32 {
        let c = w.ctx(bx + i, by + j as i64);
        let (ox, oy) = ((bx + i) as f64 * 32.0, (by + j as i64) as f64 * 32.0);
        let q: Vec<Col> = (0..34 * 34).map(|k| w.column(&c, ox + (k % 34) as f64 - 0.5, oy + (k / 34) as f64 - 0.5)).collect();
        for y in 1..33 { for x in 1..33 {
            let v = y * 34 + x;
            if !matches!(q[v].kind, 1 | 2 | 4) { continue; }
            t[0] += 1;
            for u in [v - 1, v + 1, v - 34, v + 34] { if q[u].kind == 0 || q[u].kind == 5 { t[1] += 1; if q[u].g < q[v].water - 0.5 { t[2] += 1; } } }
        } }
    } });
    let t = r.iter().fold([0; 3], |mut a, b| { for k in 0..3 { a[k] += b[k]; } a });
    println!("3 blocks, 1 x 1 km: {} water columns, {} banks, {} banks lower than the water", t[0], t[1], t[2]);
    // seams: the same column from the context of the cell left and right of the border
    let r = par(400, || [0f64; 4], |t, i| {
        let (cx, cy) = (bx + (i % 20) as i64, by + (i / 20) as i64);
        let (a, b) = (w.ctx(cx, cy), w.ctx(cx + 1, cy));
        for z in 0..32 { let (x, y) = ((cx + 1) as f64 * 32.0, cy as f64 * 32.0 + z as f64 + 0.5); let d = (w.column(&a, x, y).g - w.column(&b, x, y).g).abs(); t[0] += 1.0; t[1] += (d > 0.01) as u8 as f64; t[2] += (d > 0.5) as u8 as f64; t[3] = t[3].max(d); }
    });
    println!("3 seams between cells of 32 blocks: {} columns on a border, {} differ, {} by more than half a block, at most {:.2}", r.iter().map(|t| t[0]).sum::<f64>(), r.iter().map(|t| t[1]).sum::<f64>(), r.iter().map(|t| t[2]).sum::<f64>(), r.iter().fold(0.0, |a: f64, t| a.max(t[3])));
    // 4 cost: processor time of one thread, parents cached
    for lv in 0..4usize {
        let n = if lv == 0 { 4 } else { 24 };
        let (x, y) = (ix(f2.x + 20.0, lv).div_euclid(64), ix(f2.y + 10.0, lv).div_euclid(64));
        for i in 0..n { w.region(lv, x + i % 5, y + i / 5); if lv >= 2 { w.region(lv + 2, x + i % 5, y + i / 5); } }
        let t = cpu();
        for i in 0..n { w.cut(lv, x + i % 5, y + i / 5, false); }
        let a = (cpu() - t) / n as f64;
        let t = cpu();
        if lv >= 2 { for i in 0..n { w.cut(lv, x + i % 5, y + i / 5, true); } }
        println!("4 cost L{lv}: {a:.1} ms per region of 64 x 64, finishing {:.1} ms; {} bytes here, {} packed", (cpu() - t) / n as f64, 4096 * std::mem::size_of::<Node>(), 4096 * 20);
    }
    let t = cpu();
    for k in 0..1000i64 { std::hint::black_box(w.ctx(bx + k % 32, by + k / 32)); }
    println!("4 cost blocks: {:.0} us to prepare a cell of 32 x 32", cpu() - t);
    for _ in 0..2 {
        let t = cpu();
        let mut s = 0.0;
        for k in 0..1000i64 { let c = w.ctx(bx + k % 32, by + k / 32); for z in 0..256 { s += w.column(&c, (bx + k % 32) as f64 * 32.0 + (z % 16) as f64 + 0.5, (by + k / 32) as f64 * 32.0 + (z / 16) as f64 + 0.5).g; } }
        println!("4 cost blocks: {:.0} us per 16 x 16 tile ({:.0})", (cpu() - t), s / 256000.0);
    }
    // 5 the longest river of the large map, followed at level 2
    let g = w.patch(1, ix(f.x, 1), ix(f.y, 1), (ix(f.x + f.km, 1) - ix(f.x, 1)) as usize, (ix(f.y + f.hkm(), 1) - ix(f.y, 1)) as usize);
    let s = g.nodes.iter().filter(|n| n.fl & (SEA | BAD) == 0 && n.qs == 1).max_by_key(|n| n.key & SM).unwrap();
    let (mut x, mut y) = ((s.x / 256.0).floor() as i64, (s.y / 256.0).floor() as i64);
    let (mut len, mut pr) = (0.0, vec![]);
    loop {
        let q = w.node(4, x, y);
        pr.push((len, (q.key >> SB) as f64 / 256.0, q.q as f64 / 488.0));
        if q.down >= 8 || q.fl & (END | SEA | BAD) != 0 { break; }
        let t = w.node(4, x + DX[q.down as usize], y + DY[q.down as usize]);
        len += ((t.x - q.x) * (t.x - q.x) + (t.y - q.y) * (t.y - q.y)).sqrt() / KM;
        x += DX[q.down as usize];
        y += DY[q.down as usize];
    }
    let l: Vec<String> = (0..10).map(|k| { let d = len * k as f64 / 9.0; let p = pr.iter().find(|p| p.0 >= d - 1e-9).unwrap_or(pr.last().unwrap()); format!("{:.0} km {:.0}", p.0, p.1) }).collect();
    println!("5 long river: {len:.0} km from ({:.0}, {:.0}), source {:.0}, water at the mouth {:.0} km2; profile {}", s.x / KM, s.y / KM, pr[0].1, pr.last().unwrap().2, l.join(", "));
    // the highest peak of the large map: the best level 2 nodes, then blocks
    let (rx, ry) = ((ix(f.x, 2).div_euclid(64), ix(f.x + f.km, 2).div_euclid(64)), (ix(f.y, 2).div_euclid(64), ix(f.y + f.hkm(), 2).div_euclid(64)));
    let nx = (rx.1 - rx.0 + 1) as usize;
    let tops = par(nx * (ry.1 - ry.0 + 1) as usize, Vec::new, |o: &mut Vec<(i64, i64, i64)>, i| { let g = w.cut(2, rx.0 + (i % nx) as i64, ry.0 + (i / nx) as i64, false); let n = g.nodes.iter().max_by_key(|n| if n.key == i64::MAX { 0 } else { n.key }).unwrap(); o.push((n.key >> SB, n.x as i64, n.y as i64)); });
    let mut tops: Vec<_> = tops.into_iter().flatten().collect();
    tops.sort(); tops.reverse();
    let mut best = (0.0, 0.0, 0.0);
    for t in tops.iter().take(8) {
        let g = w.patch(5, t.1.div_euclid(32) - 20, t.2.div_euclid(32) - 20, 40, 40);
        let n = g.nodes.iter().max_by_key(|n| n.key).unwrap();
        let (cx, cy) = ((n.x / 32.0).floor() as i64, (n.y / 32.0).floor() as i64);
        for j in -1..=1 { for i in -1..=1 { let c = w.ctx(cx + i, cy + j); for z in 0..1024 { let (x, y) = ((cx + i) as f64 * 32.0 + (z % 32) as f64 + 0.5, (cy + j) as f64 * 32.0 + (z / 32) as f64 + 0.5); let h = w.column(&c, x, y).g; if h > best.0 { best = (h, x / KM, y / KM); } } } }
    }
    println!("5 highest peak: {:.0} blocks at ({:.1}, {:.1}) km", best.0, best.1, best.2);
    // 7 closed basins: lowest way from the sea to the floor, on the deepened surface
    for (src, box_) in [(1usize, [2000.0, -2000.0, 4000.0]), (4, [f.x, f.y, f.km]), (4, [3230.0, 1350.0, 260.0])] {
        let lv = if src < 4 { src } else { src - 2 };
        let l0 = w.patch(0, ix(box_[0], 0), ix(box_[1], 0), (box_[2] * KM / SP[0]) as usize, (box_[2] * KM / SP[0]) as usize);
        let bs: Vec<&Basin> = l0.basins.iter().filter(|b| b.floor < 0 && b.rim - b.hb >= 6 * 256 && b.x > (box_[0] + 60.0) * KM && b.y > (box_[1] + 60.0) * KM && b.x < (box_[0] + box_[2] - 60.0) * KM && b.y < (box_[1] + box_[2] - 60.0) * KM).take(if src == 1 { 999 } else { 10 }).collect();
        let r = par(bs.len(), Vec::new, |o: &mut Vec<(f64, f64, f64, f64)>, i| {
            let b = bs[i];
            let k = (SP[0] / SP[lv]) as i64;
            let (bw, bh) = (((b.bb[2] - b.bb[0] + 7) * k) as usize, ((b.bb[3] - b.bb[1] + 7) * k) as usize);
            let g = w.patch(src, (b.bb[0] - 3) * k, (b.bb[1] - 3) * k, bw, bh);
            let id = g.basins.iter().position(|q| q.id == b.id).unwrap() as u16 + 1;
            let h: Vec<i64> = g.nodes.iter().map(|n| if src == 1 && n.bas > 0 { g.basins[n.bas as usize - 1].deepen(n.key >> SB) } else { n.key >> SB }).collect();
            let mut spill = vec![i64::MAX; h.len()];
            let mut heap = BinaryHeap::new();
            for v in 0..h.len() { let (i, j) = (v % bw, v / bw); if g.nodes[v].bas != id && (g.nodes[v].fl & SEA != 0 || i == 0 || j == 0 || i == bw - 1 || j == bh - 1) { spill[v] = h[v]; heap.push(Reverse((h[v], v))); } }
            while let Some(Reverse((k, v))) = heap.pop() {
                if k > spill[v] { continue; }
                let (i, j) = ((v % bw) as i64, (v / bw) as i64);
                for d in 0..8 { let (a, c) = (i + DX[d], j + DY[d]); if a < 0 || c < 0 || a >= bw as i64 || c >= bh as i64 { continue; } let u = c as usize * bw + a as usize; let z = k.max(h[u]); if z < spill[u] { spill[u] = z; heap.push(Reverse((z, u))); } }
            }
            let (mut sp, mut low, mut lake) = (i64::MAX, i64::MAX, 0.0);
            let lev = w.blevel(b);
            for v in 0..h.len() { if g.nodes[v].bas == id { if h[v] < low { low = h[v]; sp = spill[v]; } if h[v] < lev { lake += CELLA[lv] as f64; } } }
            o.push((sp as f64 / 256.0 - b.rim as f64 / 256.0, sp as f64 / 256.0, low as f64 / 256.0, if b.q > 0 && lev > b.floor && lev < b.rim - 600 { lake * b.e / b.q as f64 } else { 0.0 }));
        });
        let mut a: Vec<_> = r.into_iter().flatten().collect();
        a.sort_by(|p, q| p.0.partial_cmp(&q.0).unwrap());
        let bal: Vec<String> = a.iter().filter(|z| z.3 > 0.0).map(|z| format!("{:.2}", z.3)).collect();
        println!("7 basins L{lv}: {} with a floor below the sea, deepest {:.0}; way in below sea level {}, way in below the rim {} (worst {:.1} blocks under it); evaporation / inflow of the half full ones {}", a.len(), a.iter().map(|z| z.2).fold(0.0, f64::min), a.iter().filter(|z| z.1 <= 0.0).count(), a.iter().filter(|z| z.0 < 0.0).count(), a.first().map_or(0.0, |z| -z.0.min(0.0)), bal.join(" "));
    }
}
fn put(o: &mut Vec<u8>, b: &[u8]) { o.extend_from_slice(b); }
fn dump_region(g: &Grid) -> Vec<u8> {
    let mut o = vec![];
    for n in &g.nodes {
        put(&mut o, &n.x.to_le_bytes()); put(&mut o, &n.y.to_le_bytes());
        put(&mut o, &n.key.to_le_bytes()); put(&mut o, &n.mid.to_le_bytes()); put(&mut o, &n.area.to_le_bytes());
        for f in [n.mx, n.my, n.tx, n.ty, n.amp] { put(&mut o, &f.to_le_bytes()); }
        put(&mut o, &n.bas.to_le_bytes()); o.push(n.down); o.push(n.fl);
    }
    put(&mut o, &(g.basins.len() as u32).to_le_bytes());
    for b in &g.basins { for v in [b.id as i64, b.hb, b.rim, b.floor] { put(&mut o, &v.to_le_bytes()); } }
    o
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let num = |i: usize, d: f64| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    if a[1] == "dump" { // dump seed lv rx ry file: one raw region, every node and basin as bytes (the comparison with the engine's regions); the seed is the real one (1000, 2000, ...)
        let (lv, rx, ry) = (num(3, 0.0) as usize, num(4, 0.0) as i64, num(5, 0.0) as i64);
        let w = World::new(num(2, 1.0) as u64);
        let r = w.region(lv, rx, ry);
        std::fs::write(&a[6], dump_region(r.get().unwrap())).unwrap();
        return;
    }
    if a[1] == "dumpw" { // dumpw seed lv rx ry file: the water of one raw region, per node the water (i64), its state (u8: 0 never wet, 1 wet, 2 dried up) and the flags (u8), in the order of `dump` (#353)
        let (lv, rx, ry) = (num(3, 0.0) as usize, num(4, 0.0) as i64, num(5, 0.0) as i64);
        let w = World::new(num(2, 1.0) as u64);
        let r = w.region(lv, rx, ry);
        let mut o = vec![];
        for n in &r.get().unwrap().nodes { put(&mut o, &n.q.to_le_bytes()); o.push(n.qs); o.push(n.fl); }
        std::fs::write(&a[6], o).unwrap();
        return;
    }
    let t = Instant::now();
    let mut w = World::new(num(2, 1.0) as u64 * 1000);
    let rm: u32 = std::env::var("ROCK").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    if rm != 0 { w.rock = Rock::new(w.seed, rm, std::env::var("ROCKH1").is_ok()); w.rock.fa = std::env::var("FARK").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0); }
    if let Ok(v) = std::env::var("VOLC") {
        let p: Vec<&str> = v.split(',').collect();
        let f = |i: usize| p.get(i).and_then(|z| z.parse::<f64>().ok()).unwrap_or(0.0);
        w.volc = Volc { on: true, a: std::env::var("VA").is_ok(), vm: std::env::var("VSM").ok().and_then(|v| v.parse().ok()).unwrap_or(-0.7), vv: std::env::var("VSV").ok().and_then(|v| v.parse().ok()).unwrap_or(1.5), x: f(0) * KM, y: f(1) * KM, r: f(2) * KM, k: if f(3) > 0.0 { f(3) } else { 0.32 }, sea: p.get(4).map_or(false, |z| z.starts_with('s')), s: w.seed + 3 };
    }
    let fw: usize = std::env::var("FW").ok().and_then(|v| v.parse().ok()).unwrap_or(1200);
    let f = Frame { x: num(3, 0.0), y: num(4, 0.0), km: num(5, 1000.0), w: fw, h: fw * 3 / 4 };
    match a[1].as_str() {
        "n" => { // node map: level, km2 of water where a line starts, exaggeration, width factor, file
            let (lv, thr, ex, k) = (num(6, 2.0) as usize, num(7, 400.0), num(8, 5.0), num(9, 0.013));
            let wet = move |q: f64| if q < thr { 0.0 } else { 0.45 + k * q.sqrt() };
            let top = node_map(&w, lv, &f, ex, &Pen { wet: &wet, dry: num(11, thr) }, &a[10]);
            println!("top {:?}", top.iter().take(3).map(|t| (t.0 / 256, t.1, t.2)).collect::<Vec<_>>());
        }
        "b" => { // block map: km2 of water where a drawn line starts (0 = only the real water), exaggeration, file
            let (mpp, thr) = (f.mpp(), num(6, 0.0));
            let wet = move |q: f64| if q < thr { 0.0 } else { (river_w(q) / mpp).max(0.5 + 0.05 * q.sqrt()) };
            let pen = Pen { wet: &wet, dry: num(9, 1e9) };
            block_map(&w, &f, num(7, 1.0), if thr > 0.0 { Some(&pen) } else { None }, &a[8]);
        }
        "test" => {
            let g = |x: f64, y: f64, km: f64| Frame { x, y, km, w: 1200, h: 900 };
            tests(&w, &g(2780.0, -1230.0, 1000.0), &g(3352.0, -905.0, 128.0), &g(3420.0, -848.0, 16.0), &g(3427.5, -841.6, 1.0), &g(3282.0, -877.0, 64.0));
        }
        "pick" => { // a river of 8 to 40 km2 with high land around it
            let k = |a: f64| (a * KM / 256.0) as i64;
            let g = w.patch(4, k(f.x), k(f.y), k(f.km) as usize - 0, k(f.hkm()) as usize);
            let mut v: Vec<(i64, i64, i64)> = vec![];
            for j in 6..g.h - 6 { for i in 6..g.w - 6 { let n = &g.nodes[j * g.w + i]; if n.qs == 1 && n.q > 8 * 488 && n.q < 40 * 488 {
                let top = (0..121).map(|z| g.nodes[(j + z / 11 - 5) * g.w + i + z % 11 - 5].key).max().unwrap();
                v.push(((top - n.key) >> SB >> 8, (n.x) as i64, (n.y) as i64));
            } } }
            v.sort(); v.reverse();
            println!("pick (relief, x, y) {:?}", v.iter().take(4).collect::<Vec<_>>());
        }
        "find" => { // large rivers in dry land, and the closed basins
            par(64, || (), |_, i| { w.region(0, i as i64 % 8 - 4, i as i64 / 8 - 4); });
            let g = w.patch(0, -256, -256, 512, 512);
            let mut v: Vec<(i64, i64, i64, i64)> = vec![];
            for n in &g.nodes { if n.qs == 1 && n.key != i64::MAX && w.water(n.x, n.y, 50.0).1 > 0.75 { v.push((n.q / 488, (n.x / KM) as i64, (n.y / KM) as i64, n.key >> SB >> 8)); } }
            v.sort_by_key(|z| -z.0);
            let mut got: Vec<(i64, i64, i64, i64)> = vec![];
            for z in v { if got.len() < 12 && got.iter().all(|g| (g.1 - z.1).abs() + (g.2 - z.2).abs() > 120) { got.push(z); } }
            println!("desert rivers (km2 of water, x, y, height): {:?}", got);
            let (mut full, mut half, mut dry, mut low) = (0, 0, 0, 0);
            let mut best: Vec<(i64, String)> = vec![];
            for b in &g.basins {
                let l = w.blevel(b);
                low += (b.floor < 0) as i32;
                if l < b.floor { dry += 1; } else if l >= b.rim - 600 { full += 1; } else {
                    half += 1;
                    best.push((-b.q, format!("{:.0} {:.0} start {} rim {} floor {} lake {} inflow {} km2", b.x / KM, b.y / KM, b.hb >> 8, b.rim >> 8, b.floor >> 8, l >> 8, b.q / 488)));
                }
            }
            best.sort();
            println!("basins {}: floor below the sea {low}, full {full}, half {half}, dry {dry}", g.basins.len());
            for b in best.iter().take(7) { println!("  {}", b.1); }
            println!("largest river {} km2, longest {} km", g.nodes.iter().filter(|n| n.key != i64::MAX).map(|n| n.area).max().unwrap() / 977, g.nodes.iter().filter(|n| n.key != i64::MAX).map(|n| n.key & SM).max().unwrap() * 8 / 1000);
        }
        "v" => { // view: x km, y km, eye height above the ground, yaw, pitch, file; FOV env; the grids are 1, 3 and 9 blocks
            let (ex, ey) = (num(3, 0.0) * KM, num(4, 0.0) * KM);
            let t = Instant::now();
            // GC=x,y km: where the grids are centred (default the camera), GCACHE=file: written once, read after, so a new camera costs seconds
            let (gcx, gcy) = std::env::var("GC").ok().and_then(|v| { let p: Vec<f64> = v.split(',').filter_map(|z| z.parse().ok()).collect(); if p.len() == 2 { Some((p[0] * KM, p[1] * KM)) } else { None } }).unwrap_or((ex, ey));
            let cache = std::env::var("GCACHE").ok();
            let lv: Vec<Lvl> = match cache.as_ref().and_then(|c| std::fs::read(c).ok()) {
                Some(b) => { let mut o = vec![]; let mut p = 0; while p < b.len() { let f = |k: usize| f64::from_le_bytes(b[p + 8 * k..p + 8 * k + 8].try_into().unwrap()); let (res, n, x0, y0) = (f(0), f(1) as usize, f(2), f(3)); p += 32; let mut v = vec![[0f32; 4]; n * n]; for z in v.iter_mut() { for k in 0..4 { z[k] = f32::from_le_bytes(b[p..p + 4].try_into().unwrap()); p += 4; } } o.push(Lvl { res, n, x0, y0, v }); } o }
                None => {
                    let o: Vec<Lvl> = [(2.0, 2048), (6.0, 1600), (16.0, 1200)].iter().map(|&(r, n)| fill_level(&w, gcx, gcy, r, n)).collect();
                    if let Some(c) = &cache { let mut b = vec![]; for l in &o { for z in [l.res, l.n as f64, l.x0, l.y0] { b.extend_from_slice(&z.to_le_bytes()); } for z in &l.v { for k in 0..4 { b.extend_from_slice(&z[k].to_le_bytes()); } } } std::fs::write(c, b).unwrap(); }
                    o
                }
            };
            println!("grids {:.1} s", t.elapsed().as_secs_f64());
            let g = lv[0].at(ex, ey)[0];
            let fov = std::env::var("FOV").ok().and_then(|v| v.parse().ok()).unwrap_or(75.0);
            let ez: f64 = std::env::var("EZ").ok().and_then(|v| v.parse().ok()).unwrap_or(g + num(5, 2.0)); // EZ: the eye's height in blocks, the same in both worlds
            let fine = if std::env::var("BLOCKS").is_ok() { Some(fill_level(&w, ex, ey, 1.0, 800)) } else { None };
            view(&w, &lv, fine.as_ref(), [ex, ey, ez], num(6, 0.0), num(7, 0.0), fov, 1600, 900, &a[8]);
            println!("ground at the camera {g:.1}");
        }
        "ov" => { // overview of the land field: x y km (top left), FW pixels wide; sea by depth, land by range weight, the volcano's disc ringed
            let (pw, ph) = (f.w, f.h);
            let mpp = f.mpp();
            bmp(&a[6], pw, ph, |i| {
                let (x, y) = (f.x * KM + ((i % pw) as f64 + 0.5) * mpp, f.y * KM + ((i / pw) as f64 + 0.5) * mpp);
                let (c, inl) = w.landv(1, x, y);
                let mut col = if c < 0.0 { mix([120.0, 170.0, 200.0], [30.0, 70.0, 120.0], (-c * 130.0 / 120.0).sqrt()) } else {
                    let (m, age, band, _, _) = w.relief(x, y);
                    let wt = w.water(x, y, 100.0).3;
                    mix(mix([196.0, 180.0, 120.0], [70.0, 130.0, 60.0], wt * 1.4), mix([150.0, 140.0, 130.0], [60.0, 50.0, 50.0], age), (m * 1.3).max(band));
                    let base = mix([196.0, 180.0, 120.0], [70.0, 130.0, 60.0], wt * 1.4);
                    mix(base, mix([150.0, 140.0, 130.0], [60.0, 50.0, 50.0], age), (m * 1.3).max(band))
                };
                if inl { col = mix(col, [60.0, 110.0, 170.0], 0.3); }
                if w.volc.on { let (rho, _) = w.volc.rho(x, y); if (rho - 1.0).abs() < 0.03 / (mpp / 100.0).max(1.0) { col = [255.0, 0.0, 0.0]; } }
                col
            });
        }
        "vloc" => vloc(&w),
        "vgrid" => vgrid(&w),
        "vstep" => vstep(&w),
        "vcol" => { // debug: steps of more than 3 blocks along a north-south line, at 1 block
            let (x, y) = (num(3, 0.0) * KM, num(4, 0.0) * KM);
            let l = fill_level(&w, x, y, 1.0, 1024);
            let (i, _) = (((x - l.x0) as usize).min(1023), 0);
            for j in 1..1023 { let d = l.v[(j + 1) * 1024 + i][0] - l.v[j * 1024 + i][0]; if d.abs() > 3.0 { println!("y {:.0} (cell {}): step {:.1} (ground {:.1}, rho {:.2})", l.y0 + j as f64, ((l.y0 + j as f64) / 32.0).floor(), d, l.v[j * 1024 + i][0], w.volc.rho(x, l.y0 + j as f64).0); } }
        }
        "vray" => { // debug: ground, the cone, and the level 3 node nearest, along a ray
            let a: f64 = num(3, 0.0);
            let l = fill_level(&w, w.volc.x, w.volc.y, 4.0, 2800);
            for i in 0..=24 {
                let rho = 0.02 + i as f64 * 0.02;
                let (mut lo, mut hi) = (0.0, 2.0 * w.volc.r);
                for _ in 0..30 { let m = 0.5 * (lo + hi); if w.volc.rho(w.volc.x + a.cos() * m, w.volc.y + a.sin() * m).0 < rho { lo = m } else { hi = m } }
                let (x, y) = (w.volc.x + a.cos() * lo, w.volc.y + a.sin() * lo);
                let g = w.patch(5, (x / 32.0).floor() as i64 - 1, (y / 32.0).floor() as i64 - 1, 3, 3);
                let nd = &g.nodes[4];
                println!("rho {rho:.2}: ground {:.0}, A {:.0}, node key {:.0} bas {} fl {} down {}", l.at(x, y)[0], w.volc.am(x, y), (nd.key >> SB) as f64 / 256.0, nd.bas, nd.fl, nd.down);
            }
        }
        "vrise" => vrise(&w),
        "vcost" => vcost(&w),
        "vmeas" => vmeas(&w),
        "vprof" => { // debug: node heights of each level against the cone, along rays from the centre
            for lv in [1usize, 2, 3] {
                let sp = SP[lv];
                let (cx, cy) = ((w.volc.x / sp).floor() as i64, (w.volc.y / sp).floor() as i64);
                let g = w.patch(lv, cx - 60, cy - 60, 121, 121);
                let mut rows: Vec<(f64, f64, f64)> = vec![];
                for n in &g.nodes { if n.fl & SEA != 0 || n.key == i64::MAX { continue; } let (rho, _) = w.volc.rho(n.x, n.y); if rho < 1.2 { rows.push((rho, (n.key >> SB) as f64 / 256.0, w.volc.hc(n.x, n.y))); } }
                rows.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                if lv == 1 { for n in &g.nodes { let (rho, _) = w.volc.rho(n.x, n.y); if rho < 1.3 && n.fl & SEA == 0 { println!("   L1 node {:.0},{:.0} rho {:.3} key {:.1} mid {:.1} cone {:.1} fl {} down {} area {}", n.x - w.volc.x, n.y - w.volc.y, rho, (n.key >> SB) as f64 / 256.0, (n.mid >> SB) as f64 / 256.0, w.volc.hc(n.x, n.y), n.fl, n.down, n.area); } } }
                if lv == 2 { for n in &g.nodes { let (rho, _) = w.volc.rho(n.x, n.y); if rho < 0.12 && n.fl & SEED != 0 { println!("   seed {:.0},{:.0} rho {:.3} key {:.1} cone {:.1} down {} area {}", n.x - w.volc.x, n.y - w.volc.y, rho, (n.key >> SB) as f64 / 256.0, w.volc.hc(n.x, n.y), n.down, n.area); } } }
                if lv >= 2 { for sd in [true, false] {
                    let mut o = String::new();
                    for b in [0.05, 0.15, 0.3, 0.5, 0.7] {
                        let sel: Vec<f64> = g.nodes.iter().filter(|n| n.fl & SEA == 0 && n.key != i64::MAX && (n.fl & SEED != 0) == sd && (w.volc.rho(n.x, n.y).0 - b).abs() < 0.05).map(|n| (n.key >> SB) as f64 / 256.0 - w.volc.hc(n.x, n.y)).collect();
                        if !sel.is_empty() { o += &format!(" rho {b}: {} nodes {:.0};", sel.len(), sel.iter().sum::<f64>() / sel.len() as f64); }
                    }
                    println!("   level {lv} {}: height minus cone{o}", if sd { "seeds" } else { "others" });
                } }
                if lv == 99 { for n in &g.nodes { let (rho, _) = w.volc.rho(n.x, n.y); if rho < 0.16 && n.fl & SEA == 0 { println!("   node {:.0},{:.0} rho {:.3} key {:.1} cone {:.1} fl {} down {} area {}", n.x - w.volc.x, n.y - w.volc.y, rho, (n.key >> SB) as f64 / 256.0, w.volc.hc(n.x, n.y), n.fl, n.down, n.area); } } }
                println!("level {lv}: {} nodes", rows.len());
                for b in [0.05, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1] {
                    let sel: Vec<&(f64, f64, f64)> = rows.iter().filter(|r| (r.0 - b).abs() < 0.025).collect();
                    if sel.is_empty() { continue; }
                    let m = |f: &dyn Fn(&(f64, f64, f64)) -> f64| sel.iter().map(|r| f(r)).sum::<f64>() / sel.len() as f64;
                    println!("  rho {b:.2}: {} nodes, height mean {:.0}, cone {:.0}, minus the cone {:.0}", sel.len(), m(&|r| r.1), m(&|r| r.2), m(&|r| r.1 - r.2));
                }
            }
        }
        "vdbg2" => { // debug: the same window with another margin, and the window moved by one node
            let lv = 3usize;
            let (cx, cy) = ((w.volc.x / SP[lv]).floor() as i64, (w.volc.y / SP[lv]).floor() as i64);
            let (x, y) = (cx - 40, cy - 40);
            let cmp = |m1: i64, dx: i64, m2: i64, name: &str| {
                let (n1, n2) = (64 + 2 * m1 as usize, 64 + 2 * m2 as usize);
                let (a, b) = (w.compute(lv, x - m1, y - m1, n1), w.compute(lv, x + dx - m2, y + dx - m2, n2));
                let (mut bad, mut mx, mut tot) = (0, 0i64, 0);
                for j in 20..44i64 { for i in 20..44i64 {
                    let p = &a.nodes[((j + m1) as usize) * n1 + (i + m1) as usize];
                    let q = &b.nodes[((j + m2 - dx) as usize) * n2 + (i + m2 - dx) as usize];
                    tot += 1;
                    let d = ((p.key >> SB) - (q.key >> SB)).abs();
                    if d > 0 { bad += 1; mx = mx.max(d); }
                } }
                println!("{name}: {bad} of {tot} differ, at most {:.2} blocks", mx as f64 / 256.0);
            };
            {
                let (m1, dx) = (32i64, 17i64);
                let n1 = 64 + 2 * m1 as usize;
                let (a, b) = (w.compute(lv, x - m1, y - m1, n1), w.compute(lv, x + dx - m1, y + dx - m1, n1));
                let (mut sa, mut sb, mut both, mut shown) = (0, 0, 0, 0);
                for j in 20..44i64 { for i in 20..44i64 {
                    let p = &a.nodes[((j + m1) as usize) * n1 + (i + m1) as usize];
                    let q = &b.nodes[((j + m1 - dx) as usize) * n1 + (i + m1 - dx) as usize];
                    let (s1, s2) = (p.fl & SEED != 0, q.fl & SEED != 0);
                    sa += s1 as usize; sb += s2 as usize; both += (s1 && s2) as usize;
                    if (s1 || s2) && shown < 12 { shown += 1; println!("  cell {i},{j}: A seed {s1} key {:.2} area {} down {}  | B seed {s2} key {:.2} area {} down {}", (p.key >> SB) as f64 / 256.0, p.area, p.down, (q.key >> SB) as f64 / 256.0, q.area, q.down); }
                } }
                println!("seeds in 24 x 24 cells: A {sa} B {sb} both {both}");
            }
            cmp(32, 0, 40, "margin 32 against 40, same origin");
            cmp(32, 0, 32, "same window twice");
            cmp(32, 1, 32, "moved by one node");
            cmp(32, 17, 32, "moved by 17");
            cmp(32, 32, 32, "moved by 32");
        }
        "vdbg" => { // debug
            let lv = 3usize; let m = 32usize;
            let (cx, cy) = ((w.volc.x / SP[lv]).floor() as i64, (w.volc.y / SP[lv]).floor() as i64);
            let (ox, oy) = (40i64, 40i64);
            let (x, y) = (cx - ox, cy - oy);
            let (k, n) = (m as i64, 64 + 2 * m);
            let (aa, bb) = (w.compute(lv, x - k, y - k, n), w.compute(lv, x + 17 - k, y + 17 - k, n));
            let mut worst = (0i64, 0usize, 0usize);
            for j in 17..64 { for i in 17..64 {
                let (p, q) = (&aa.nodes[(j + m) * n + i + m], &bb.nodes[(j + m - 17) * n + i + m - 17]);
                let d = ((p.key >> SB) - (q.key >> SB)).abs();
                if d > worst.0 { worst = (d, i, j); }
            } }
            println!("worst {:?}", worst);
            let (mut i0, mut j0) = (worst.1, worst.2);
            if std::env::var("AT").is_ok() { i0 = (ox + 1) as usize; j0 = (oy + 1) as usize; }
            for dj in -3i64..=3 { let mut l = String::new(); for di in -3i64..=3 {
                let (i, j) = ((i0 as i64 + di) as usize, (j0 as i64 + dj) as usize);
                let (p, q) = (&aa.nodes[(j + m) * n + i + m], &bb.nodes[(j + m - 17) * n + i + m - 17]);
                l += &format!(" {:5.1}/{:5.1}[{}{}]", (p.key >> SB) as f64 / 256.0, (q.key >> SB) as f64 / 256.0, if p.fl & SEED != 0 { 'S' } else { '.' }, if q.fl & SEED != 0 { 'S' } else { '.' });
            } println!("{l}"); }
        }
        "s" => stats(&w),
        "dipfind" => dipfind(&w, num(3, 0.0), num(4, 0.0)),
        "dip" => dips(&w, num(3, 0.0), num(4, 0.0)),
        "sp" => specks(&w, num(3, 0.0), num(4, 0.0)),
        "sec" => section(&w, (num(3, 0.0) * KM, num(4, 0.0) * KM), (num(5, 0.0) * KM, num(6, 0.0) * KM), &a[7]),
        "pl" => plains(&w),
        "rise" => rise(&w),
        _ => {}
    }
    println!("{:.1} s", t.elapsed().as_secs_f64());
}

/// How far the mean of a finer level lies above the coarser one, per cell of the coarser grid, and how well
/// `c * steepness of the finer level * spacing of the coarser one` says so beforehand.
fn rise(w: &World) {
    let bad = SEA | LAKE | END | INLAND | BAD | SINK;
    let pick = |v: &mut Vec<f64>, p: f64| { if v.is_empty() { return 0.0; } v.sort_by(|a, b| a.partial_cmp(b).unwrap()); v[((v.len() - 1) as f64 * p) as usize] };
    for lv in 0..3usize {
        let ch = lv + 1;
        let acc = par([150, 900, 1800][lv], Vec::new, |o: &mut Vec<[f64; 5]>, i| {
            let h = hash(4242 + lv as u64, i as i64, 3);
            let (x, y) = ((lo01(h) - 0.5) * 1_600_000.0, (hi01(h) - 0.5) * 1_600_000.0);
            if w.land(x, y).0 < 0.04 { return; }
            let (px, py) = ((x / SP[lv]).floor() as i64, (y / SP[lv]).floor() as i64);
            let (p, c) = (w.patch(lv, px, py, 4, 4), w.patch(ch, px * 8, py * 8, 32, 32));
            for j in 0..4usize { for k in 0..4usize {
                let n = &p.nodes[j * 4 + k];
                if n.fl & bad != 0 || n.key == i64::MAX { continue; }
                let (mut m, mut top, mut ok) = (0.0, f64::MIN, true);
                for b in 0..8 { for a in 0..8 {
                    let q = &c.nodes[(j * 8 + b) * 32 + k * 8 + a];
                    if q.fl & (SEA | LAKE | BAD | SINK) != 0 || q.key == i64::MAX { ok = false; continue; }
                    let e = (q.key >> SB) as f64 / 256.0;
                    m += e; top = top.max(e);
                } }
                if !ok { continue; }
                let hp = (n.key >> SB) as f64 / 256.0;
                let (rw, age, band, _, _) = w.relief(n.x, n.y);
                let cls = if band > 0.4 { 3.0 } else if rw < 0.15 { 0.0 } else if rw > 0.5 && age < 0.4 { 1.0 } else if rw > 0.5 && age > 0.6 { 2.0 } else { 4.0 };
                o.push([w.steep(ch, n.x, n.y, w.land(n.x, n.y).0) * SP[lv], m / 64.0 - hp, top - hp, hp, cls]);
            } }
        });
        let rows: Vec<[f64; 5]> = acc.into_iter().flatten().collect();
        let c = pick(&mut rows.iter().map(|r| r[1] / r[0]).collect(), 0.5);
        println!("level {lv} ({} blocks) against level {ch} ({} blocks): {} cells, one factor for all {c:.3}", SP[lv], SP[ch], rows.len());
        for (k, name) in ["plain", "old range", "young range", "plateau edge", "between"].iter().enumerate() {
            let r: Vec<&[f64; 5]> = rows.iter().filter(|r| r[4] == k as f64).collect();
            if r.len() < 30 { continue; }
            let mut d: Vec<f64> = r.iter().map(|r| r[1]).collect();
            let mut q: Vec<f64> = r.iter().map(|r| r[1] / r[0]).collect();
            let cc = pick(&mut q, 0.5);
            let mut e: Vec<f64> = r.iter().map(|r| (r[1] - c * r[0]).abs()).collect();
            let mut f: Vec<f64> = r.iter().map(|r| (r[1] - cc * r[0]).abs()).collect();
            let mut t: Vec<f64> = r.iter().map(|r| r[2]).collect();
            println!("  {name:12} {:5} cells | rise p10/50/90 {:.1} {:.1} {:.1} | factor {:.3} ({:.3}-{:.3}) | left after one factor p50/90/99 {:.1} {:.1} {:.1} | after its own {:.1} {:.1} {:.1} | highest p50/90 {:.1} {:.1}",
                r.len(), pick(&mut d, 0.1), pick(&mut d, 0.5), pick(&mut d, 0.9), cc, pick(&mut q, 0.1), pick(&mut q, 0.9),
                pick(&mut e, 0.5), pick(&mut e, 0.9), pick(&mut e, 0.99), pick(&mut f, 0.5), pick(&mut f, 0.9), pick(&mut f, 0.99), pick(&mut t, 0.5), pick(&mut t, 0.9));
        }
    }
}
