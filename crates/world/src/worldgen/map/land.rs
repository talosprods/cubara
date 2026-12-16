//! The land field: where the sea is and where the land is.
//!
//! One smooth field, positive on land and negative at sea
//! (`docs/PHASE3_ARCHITECTURE.md` §12.4): warped gradient noise of eleven
//! octaves, with **inland seas** cut into it. The field is a function of the
//! seed and the place alone; the sea's share of the world is the constant
//! [`SEA_BIAS`](super::provisional::SEA_BIAS), not something found by sampling
//! the world.
//!
//! An inland sea is a function of its own 196 km cell (§12.8, #350 decision 1):
//! the cell's hash gives a jittered centre and a radius, and the sea exists only
//! if the whole disc around the centre is land, so it never cuts a coast. A cell
//! is decided once per [`LandField`] and remembered, because the decision costs
//! a few hundred samples of the field.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use super::gradient::gradient_noise;
use super::hashing::{hash, hi01, lo01};
use super::provisional::{INLAND_DISC_STEPS, SEA_BIAS};

/// Blocks per kilometre: positions are in blocks, the field is written in km.
const KM: f64 = 1000.0;
/// One inland-sea candidate per cell of this many km.
const CELL_KM: f64 = 196.0;
/// Octave gain of the base field.
const GAIN: f64 = 0.48;

/// The land field of one seed, with the inland-sea cells it has decided so far.
///
/// The remembered cells are a private accelerator behind a mutex (§3): it could
/// be empty at any time and every answer would be the same, so any number of
/// threads may share one field.
pub struct LandField {
    seed: u64,
    /// The rule's disc: how many 16.4 km steps (a circle of this many) must lie
    /// on land around an inland sea's centre.
    disc_steps: i64,
    inland: Mutex<BTreeMap<(i64, i64), Option<InlandSea>>>,
}

/// An inland sea: centre and radius in km.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InlandSea {
    pub cx: f64,
    pub cz: f64,
    pub radius: f64,
}

impl LandField {
    pub fn new(seed: u64) -> Self {
        Self::with_inland_disc(seed, INLAND_DISC_STEPS)
    }

    /// A field whose inland-sea rule asks for a disc of `steps` steps of 16.4 km
    /// instead of [`INLAND_DISC_STEPS`]; a test uses it to see how the rule
    /// reacts to the disc.
    pub fn with_inland_disc(seed: u64, steps: i64) -> Self {
        Self {
            seed,
            disc_steps: steps,
            inland: Mutex::new(BTreeMap::new()),
        }
    }

    /// The base field at `(qx, qz)` km, summed over `octaves`.
    ///
    /// With `cut`, the sum stops as soon as the octaves still to come can no
    /// longer change its sign by more than a margin: far from a coast the
    /// field is cheap.
    pub fn base(&self, qx: f64, qz: f64, octaves: u64, cut: bool) -> f64 {
        let s = self.seed;
        let wx = qx
            + 75.0 * gradient_noise(s + 1, qx / 310.0, qz / 310.0)
            + 16.0 * gradient_noise(s + 2, qx / 75.0, qz / 75.0);
        let wz = qz
            + 75.0 * gradient_noise(s + 3, qx / 310.0, qz / 310.0)
            + 16.0 * gradient_noise(s + 4, qx / 75.0, qz / 75.0);
        let (mut u, mut v, mut a, mut c) = (wx / 260.0, wz / 260.0, 1.0, SEA_BIAS);
        for i in 0..octaves {
            c += a * gradient_noise(s + 10 + i, u, v);
            a *= GAIN;
            if cut && c.abs() > a / (1.0 - GAIN) + 0.12 {
                break;
            }
            // Each octave is the last one, turned and doubled.
            let t = (0.8 * u - 0.6 * v) * 2.0 + 17.3;
            v = (0.6 * u + 0.8 * v) * 2.0 - 9.1;
            u = t;
        }
        c
    }

    /// The inland sea of cell `(i, j)`, if the rule puts one there.
    ///
    /// The rule: a centre jittered inside the cell, a radius of 22 to 38 km, and
    /// the whole disc of about 100 km (`INLAND_DISC_STEPS`) around the centre on land.
    pub fn inland_sea(&self, i: i64, j: i64) -> Option<InlandSea> {
        if let Some(found) = self.inland.lock().unwrap().get(&(i, j)) {
            return *found;
        }
        let h = hash(self.seed + 98, i, j);
        let (cx, cz) = (
            (i as f64 + 0.3 + 0.4 * lo01(h)) * CELL_KM,
            (j as f64 + 0.3 + 0.4 * hi01(h)) * CELL_KM,
        );
        let mut whole_disc_is_land = true;
        let steps = self.disc_steps;
        'disc: for a in -steps..=steps {
            for b in -steps..=steps {
                if a * a + b * b <= steps * steps
                    && self.base(cx + a as f64 * 16.4, cz + b as f64 * 16.4, 5, true) < 0.0
                {
                    whole_disc_is_land = false;
                    break 'disc;
                }
            }
        }
        let found = whole_disc_is_land.then(|| InlandSea {
            cx,
            cz,
            radius: 22.0 + 16.0 * lo01(h >> 7),
        });
        self.inland.lock().unwrap().insert((i, j), found);
        found
    }

    /// The place nearest the origin, on a lattice of `step` blocks, whose field
    /// lies in `[lo, hi]`: a place a fixed distance inland (or at a coast), for
    /// the tests and the pictures to stand on. Rings of the lattice outward from
    /// the origin, each in a fixed order, so the answer is a function of the seed.
    pub fn find_place(&self, lo: f64, hi: f64, step: f64) -> Option<(f64, f64)> {
        for ring in 0..2000i64 {
            for k in -ring..=ring {
                for (i, j) in [(k, -ring), (k, ring), (-ring, k), (ring, k)] {
                    let (x, z) = (i as f64 * step, j as f64 * step);
                    let c = self.sample(x, z).0;
                    if c >= lo && c <= hi {
                        return Some((x, z));
                    }
                }
            }
        }
        None
    }

    /// The field at a place in blocks: land above zero, sea below, and whether
    /// the sea there is an inland one.
    pub fn sample(&self, x: f64, z: f64) -> (f64, bool) {
        self.sample_with(x, z, |i, j| NearList::Nine(self.nine(i, j)))
    }

    /// [`sample`](Self::sample) with the inland seas round the place taken from
    /// `near` when the place lies in the area it was made for: the same answer bit
    /// for bit, without the field's lock. A place outside the area takes the
    /// shared path, so the area is a speed and never a result.
    pub fn sample_near(&self, near: &NearSeas, x: f64, z: f64) -> (f64, bool) {
        self.sample_with(x, z, |i, j| match near.get(self, i, j) {
            Some(list) => NearList::Kept(list),
            None => NearList::Nine(self.nine(i, j)),
        })
    }

    /// The inland seas of the nine cells round `(i, j)`, in the order the field
    /// looks at them: rows outer, columns inner.
    fn nine(&self, i: i64, j: i64) -> Vec<InlandSea> {
        let mut out = Vec::new();
        for b in j - 1..=j + 1 {
            for a in i - 1..=i + 1 {
                if let Some(sea) = self.inland_sea(a, b) {
                    out.push(sea);
                }
            }
        }
        out
    }

    fn sample_with<'s>(
        &'s self,
        x: f64,
        z: f64,
        near: impl FnOnce(i64, i64) -> NearList<'s>,
    ) -> (f64, bool) {
        let (qx, qz) = (x / KM, z / KM);
        let c = self.base(qx, qz, 11, true);
        // Far enough inland that no inland sea can reach: skip the cells.
        if c < 0.12 {
            return (c, false);
        }
        let (i, j) = ((qx / CELL_KM).floor() as i64, (qz / CELL_KM).floor() as i64);
        for sea in near(i, j).as_slice() {
            let d = ((qx - sea.cx) * (qx - sea.cx) + (qz - sea.cz) * (qz - sea.cz)).sqrt();
            if d < 3.0 * sea.radius {
                let mut f = 0.0;
                let (mut g, mut u, mut v) = (0.30, qx / 44.0, qz / 44.0);
                for o in 0..8 {
                    f += g * gradient_noise(self.seed + 60 + o, u, v);
                    g *= 0.5;
                    let t = (0.8 * u - 0.6 * v) * 2.0;
                    v = (0.6 * u + 0.8 * v) * 2.0;
                    u = t;
                }
                let k = (d / sea.radius - 1.0 + f) * 0.25;
                if k < c {
                    return (k, true);
                }
            }
        }
        (c, false)
    }
}

/// The seas a sample reads: kept in a [`NearSeas`], or looked up for this one.
enum NearList<'a> {
    Kept(&'a [InlandSea]),
    Nine(Vec<InlandSea>),
}

impl NearList<'_> {
    fn as_slice(&self) -> &[InlandSea] {
        match self {
            NearList::Kept(s) => s,
            NearList::Nine(v) => v,
        }
    }
}

/// What a computation remembers of the land field's inland seas, without a
/// reference to the field: for every 196 km cell an area touches, the seas of the
/// nine cells round it, filled when first asked. `Send + Sync`, so a view that
/// owns one can be kept and sent to workers; any number of threads may ask.
#[derive(Debug)]
pub struct NearSeas {
    i0: i64,
    j0: i64,
    nx: i64,
    nz: i64,
    cells: Vec<OnceLock<Vec<InlandSea>>>,
}

impl NearSeas {
    /// For the cells that the rectangle `[min, max]` (blocks) touches.
    pub fn over(min: [i32; 2], max: [i32; 2]) -> Self {
        let cell = |v: i32| (v as f64 / KM / CELL_KM).floor() as i64;
        let (i0, j0) = (cell(min[0]), cell(min[1]));
        let (nx, nz) = (cell(max[0]) - i0 + 1, cell(max[1]) - j0 + 1);
        Self {
            i0,
            j0,
            nx,
            nz,
            cells: (0..nx * nz).map(|_| OnceLock::new()).collect(),
        }
    }

    fn get(&self, field: &LandField, i: i64, j: i64) -> Option<&[InlandSea]> {
        let (di, dj) = (i - self.i0, j - self.j0);
        if di < 0 || dj < 0 || di >= self.nx || dj >= self.nz {
            return None;
        }
        Some(self.cells[(dj * self.nx + di) as usize].get_or_init(|| field.nine(i, j)))
    }
}

/// A field and the seas kept for one computation: what the river lines ask the
/// land of.
pub struct LandSampler<'a> {
    field: &'a LandField,
    near: &'a NearSeas,
}

impl<'a> LandSampler<'a> {
    pub fn new(field: &'a LandField, near: &'a NearSeas) -> Self {
        Self { field, near }
    }

    /// As [`LandField::sample`], bit for bit.
    pub fn sample(&self, x: f64, z: f64) -> (f64, bool) {
        self.field.sample_near(self.near, x, z)
    }
}
