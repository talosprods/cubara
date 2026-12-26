//! The fits of map level 3's lattice that the jobs of a world have in common,
//! each made once ([`Maps::tile`](super::maps::Maps::tile)).
//!
//! A column's ground is the mix of the four fits round it, on a lattice of
//! [`LATTICE`] blocks, and a job over an area makes its fits before it starts
//! ([`Tile`](super::maps::Tile)). Nearly all of them have been made before:
//! the nodes over one another stand on the same columns, every node reads a
//! border of its neighbours', a parent is made for its children's colours, and
//! a place goes through all the levels as the eye comes nearer. In a flight at
//! 125 blocks a second making them was 37% of the mesh workers' time
//! (2026-12-16, on the M3). So they are kept here, in patches of 64 x 64
//! blocks of ground.
//!
//! **An accelerator only** (`docs/PHASE3_ARCHITECTURE.md` §3): a fit is a pure
//! function of the seed and its place, so a job finds what it would have made
//! itself (`a_tile_of_kept_fits_is_the_one_a_view_makes`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::maps::LATTICE;

/// Fits along a side of a patch: 64 blocks of ground, the width of a level-2
/// node. A chunk's job reads one to four patches, a level-3 node's sixteen to
/// twenty-five.
const SIDE: i32 = 16;

/// Patches kept before the ones used longest ago go: 4,096 of 1 KB, the
/// ground of three times the box the voxels are drawn in. **Chosen**: a
/// flight reads a patch for the last time when the coarsest node over it
/// merges behind the eye, one box after it was made.
pub const KEEP: usize = 4096;

/// One patch: the fits of `SIDE` x `SIDE` lattice points, row after row, made
/// by whichever job first reads it while the others wait for it.
type Patch = Arc<OnceLock<Vec<i32>>>;

pub struct Fits {
    kept: Mutex<Kept>,
    keep: usize,
    /// Patches made, for the tests that count them.
    made: AtomicU64,
}

#[derive(Default)]
struct Kept {
    /// By patch, with the count of `uses` at its last one.
    patches: BTreeMap<(i32, i32), (u64, Patch)>,
    uses: u64,
}

impl Fits {
    pub fn new(keep: usize) -> Self {
        Self {
            kept: Mutex::default(),
            keep,
            made: AtomicU64::new(0),
        }
    }

    /// The `w` x `h` fits from lattice point `(i0, j0)` on, row after row.
    /// `make(min, max)` makes the ones over an area in blocks, as
    /// [`View::tile`](super::maps::View::tile) does: it is asked for the
    /// patches nobody has made yet.
    pub fn over(
        &self,
        (i0, j0): (i32, i32),
        (w, h): (usize, usize),
        make: impl Fn([i32; 2], [i32; 2]) -> Vec<i32>,
    ) -> Vec<i32> {
        let patch_of = |i: i32| i.div_euclid(SIDE);
        let (a0, b0) = (patch_of(i0), patch_of(j0));
        let (a1, b1) = (patch_of(i0 + w as i32 - 1), patch_of(j0 + h as i32 - 1));
        let across = (a1 - a0 + 1) as usize;
        let patches = self.patches((a0, b0), (a1, b1));
        for (n, patch) in patches.iter().enumerate() {
            let (a, b) = (a0 + (n % across) as i32, b0 + (n / across) as i32);
            patch.get_or_init(|| {
                self.made.fetch_add(1, Ordering::Relaxed);
                // A tile over `[min, max]` holds the point past `max` too.
                let min = [a * SIDE * LATTICE, b * SIDE * LATTICE];
                let made = make(min, min.map(|m| m + (SIDE - 1) * LATTICE - 1));
                assert_eq!(made.len(), (SIDE * SIDE) as usize, "a patch of fits");
                made
            });
        }
        let mut out = Vec::with_capacity(w * h);
        for j in j0..j0 + h as i32 {
            let row = (j.rem_euclid(SIDE) * SIDE) as usize;
            let of_row = &patches[(patch_of(j) - b0) as usize * across..][..across];
            for (a, patch) in (a0..=a1).zip(of_row) {
                let fits = patch.get().expect("made above");
                let from = (i0.max(a * SIDE) - a * SIDE) as usize;
                let to = ((i0 + w as i32).min((a + 1) * SIDE) - a * SIDE) as usize;
                out.extend_from_slice(&fits[row + from..row + to]);
            }
        }
        out
    }

    /// The patches from `p0` to `p1`, both included, row after row, each made
    /// or not. One lock for a job.
    fn patches(&self, p0: (i32, i32), p1: (i32, i32)) -> Vec<Patch> {
        let mut kept = self.kept.lock().expect("the fits' lock");
        kept.uses += 1;
        let used = kept.uses;
        let mut out = Vec::new();
        for b in p0.1..=p1.1 {
            for a in p0.0..=p1.0 {
                let slot = kept.patches.entry((a, b)).or_default();
                slot.0 = used;
                out.push(Arc::clone(&slot.1));
            }
        }
        if kept.patches.len() > self.keep {
            // A quarter at a time, so that a flight does not look for the
            // oldest at every patch. (A job that holds one still has it.)
            let mut stamps: Vec<u64> = kept.patches.values().map(|&(used, _)| used).collect();
            let (_, &mut oldest, _) = stamps.select_nth_unstable(self.keep / 4);
            kept.patches.retain(|_, &mut (used, _)| used > oldest);
        }
        out
    }

    /// The fits at the four corners of the lattice's cell `(i, j)`, `[00, 10, 01, 11]`, where
    /// jobs have made the patches they lie in: for a column asked alone. Makes none, and counts
    /// for no use of a patch.
    pub fn peek(&self, (i, j): (i32, i32)) -> Option<[i32; 4]> {
        let kept = self.kept.lock().expect("the fits' lock");
        let fit = |i: i32, j: i32| {
            let (_, patch) = kept
                .patches
                .get(&(i.div_euclid(SIDE), j.div_euclid(SIDE)))?;
            Some(patch.get()?[(j.rem_euclid(SIDE) * SIDE + i.rem_euclid(SIDE)) as usize])
        };
        Some([
            fit(i, j)?,
            fit(i + 1, j)?,
            fit(i, j + 1)?,
            fit(i + 1, j + 1)?,
        ])
    }

    /// How many patches were made.
    pub fn made(&self) -> u64 {
        self.made.load(Ordering::Relaxed)
    }
}
