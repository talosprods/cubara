//! The ground of a canyon (`docs/PHASE3_ARCHITECTURE.md` §12.21.2): the land
//! lifted by `U * P`, cut by the terms of the lines.
//!
//! **Winners, not every line.** At every point of the lattice of [`WIN`] blocks
//! the piece whose wall is lowest there wins ([`Walls::winner`]). A column takes
//! the lowest term of the winners at its square's four corners, and of the
//! winner at the square's middle where those differ: at most five terms, each
//! worked out exactly. Nothing is interpolated, so a cliff stays a cliff, and
//! a tile ([`Patch`]) and a lone column agree by construction: both ask the same
//! lattice points the same question.
//!
//! **A job works a column out once** (§12.21.7). A node job reads a column's
//! ground three to six times (its neighbours read it too), so a [`Patch`]
//! keeps every column it has worked out, and each square's winners are found
//! once for the job, not once a column. And where one piece wins at all four
//! corners of a square, the patch knows from those corners alone whether every
//! column of the square stands on that piece's floor (the land's own ground) or
//! under its wall's foot by more than the wall can climb inside the square (the
//! lifted land): both exact, so such a square reads no term.

use std::sync::Arc;

use super::walls::Walls;
use super::{Canyon, CellPlan};

/// The lattice the winners are found on, blocks (§12.21.4).
pub const WIN: i32 = 8;

// A square's middle is not a corner of another square: a lattice point is
// one or the other.
const _: () = assert!(WIN >= 2 && WIN % 2 == 0);

/// No winner: no piece reaches the point.
const NONE: u32 = u32::MAX;

/// A column of a patch not yet worked out.
const UNSET: i32 = i32::MIN;

/// The most columns a patch keeps the ground of: a node job's area at map
/// level 3 is 257 x 257. A wider area (a far patch's) reads a column once or
/// twice and keeps none. Chosen, not derived.
const KEEP_COLUMNS: usize = 300 * 300;

/// What a square of [`WIN`] with one winner at its four corners says of its
/// columns ([`Part::class`]).
pub(crate) mod class {
    /// Every column needs the terms.
    pub const TERMS: u8 = 0;
    /// Every column stands on the winner's floor: the land's own ground.
    pub const FLOOR: u8 = 1;
    /// Every column whose lifted land stands no higher than the square's
    /// `low` is the lifted land.
    pub const LIFTED: u8 = 2;
}

/// The ground at column `(x, z)`, whose ground without canyons is `g` and
/// which a canyon lifts by `lift` (`U * P`; both 1/256 block): `g` where the
/// lift is 0, else the lower of the lifted land and the winners' terms.
/// `walls` is `None` where only the lift is read (the far quads wider than a
/// tile, until §12.21.11's last pull request).
pub(crate) fn ground_in(
    lift: i32,
    walls: Option<&Walls>,
    winner: &mut dyn FnMut(i32, i32) -> Option<u32>,
    g: i32,
    x: i32,
    z: i32,
) -> i32 {
    if lift == 0 {
        return g;
    }
    let plateau = g.saturating_add(lift);
    let Some(walls) = walls else {
        return plateau;
    };
    let (x0, z0) = (x.div_euclid(WIN) * WIN, z.div_euclid(WIN) * WIN);
    let corners = [
        winner(x0, z0),
        winner(x0 + WIN, z0),
        winner(x0, z0 + WIN),
        winner(x0 + WIN, z0 + WIN),
    ];
    let mut terms = [NONE; 5];
    let mut n = 0;
    let add = |w: Option<u32>, terms: &mut [u32; 5], n: &mut usize| {
        if let Some(w) = w {
            if !terms[..*n].contains(&w) {
                terms[*n] = w;
                *n += 1;
            }
        }
    };
    for w in corners {
        add(w, &mut terms, &mut n);
    }
    if corners.iter().any(|w| *w != corners[0]) {
        add(winner(x0 + WIN / 2, z0 + WIN / 2), &mut terms, &mut n);
    }
    let mut out = plateau;
    for &w in &terms[..n] {
        out = out.min(walls.term(w, g, x, z));
    }
    out
}

/// What a job over an area reads of the canyons (§12.21.4): the canyons whose
/// lifted land meets it, their walls, and the winners on the lattice of
/// [`WIN`] over it, found once for the job.
#[derive(Debug)]
pub struct Patch {
    min: [i32; 2],
    max: [i32; 2],
    parts: Vec<Part>,
    /// The ground of every column worked out so far ([`UNSET`] before), when
    /// a part has walls and the area is small enough: a column's ground is a
    /// function of the column, so any thread may store it, and every one
    /// stores the same.
    done: Vec<std::sync::atomic::AtomicI32>,
}

/// One canyon of a patch.
#[derive(Debug)]
struct Part {
    plan: Arc<CellPlan>,
    k: usize,
    walls: Option<Arc<Walls>>,
    /// The lattice point of the first corner, in units of [`WIN`], and how
    /// many squares a row holds.
    i0: i32,
    j0: i32,
    w: usize,
    /// Per square, the pieces its columns read: its corners' winners and,
    /// where they differ, its middle's, each once, [`NONE`] after the last.
    /// The same as [`ground_in`] finds for each column, found once.
    wins: Vec<[u32; 5]>,
    /// Per square, what its corners say of its columns ([`class`]), and for
    /// [`class::LIFTED`] the height (1/256 block) no column's term can be under.
    class: Vec<u8>,
    low: Vec<i32>,
}

impl Part {
    fn canyon(&self) -> &Canyon {
        &self.plan.canyons[self.k]
    }

    /// The ground at a column of the patch that the canyon lifts by `lift`
    /// (not 0): what [`ground_in`] gives, from the square's winners.
    fn ground(&self, lift: i32, g: i32, x: i32, z: i32) -> i32 {
        let plateau = g.saturating_add(lift);
        let Some(walls) = self.walls.as_deref() else {
            return plateau;
        };
        let (i, j) = (
            (x.div_euclid(WIN) - self.i0) as usize,
            (z.div_euclid(WIN) - self.j0) as usize,
        );
        let sq = j * self.w + i;
        match self.class[sq] {
            class::FLOOR => return g,
            class::LIFTED if plateau <= self.low[sq] => return plateau,
            _ => {}
        }
        let mut out = plateau;
        for &p in self.wins[sq].iter().take_while(|p| **p != NONE) {
            out = out.min(walls.term(p, g, x, z));
        }
        out
    }
}

/// Adds piece `p` to a square's winners unless it is none or there already.
fn push_winner(wins: &mut [u32; 5], p: u32) {
    if p == NONE || wins.contains(&p) {
        return;
    }
    let slot = wins
        .iter()
        .position(|w| *w == NONE)
        .expect("at most five winners");
    wins[slot] = p;
}

/// What the four corners of a square of [`WIN`] say of its columns when one
/// piece `w` wins at all of them, `d` being each corner's distance to it: the
/// [`class`], and for [`class::LIFTED`] the height (1/256 block) no column's
/// term of `w` can be under. A column lies at most half the square's diagonal
/// from its nearest corner, so it is at most that much nearer the piece, or
/// farther, than every corner.
pub(crate) fn square_class(walls: &Walls, w: u32, d: [f64; 4]) -> (u8, i32) {
    let half_diagonal = f64::from(WIN / 2) * std::f64::consts::SQRT_2;
    let p = &walls.pieces()[w as usize];
    if d.iter().all(|d| d + half_diagonal <= p.fmin) {
        return (class::FLOOR, 0);
    }
    // Off the floor at every column: a column on it is the land's own
    // ground, under any lifted land.
    if d.iter().any(|d| d - half_diagonal <= p.fmax) {
        return (class::TERMS, 0);
    }
    let least = d
        .iter()
        .map(|d| walls.least_key(w, d - half_diagonal))
        .fold(f64::MAX, f64::min);
    if least > f64::from(i32::MIN) {
        (class::LIFTED, least.floor().min(f64::from(i32::MAX)) as i32)
    } else {
        (class::TERMS, 0)
    }
}

impl Patch {
    /// The patch over `[min, max]` (blocks, inclusive) of `canyons`, each with
    /// its walls or without (the lift alone).
    pub(crate) fn new(
        min: [i32; 2],
        max: [i32; 2],
        canyons: Vec<(Arc<CellPlan>, usize, Option<Arc<Walls>>)>,
    ) -> Patch {
        let parts: Vec<Part> = canyons
            .into_iter()
            .map(|(plan, k, walls)| {
                let (i0, j0) = (min[0].div_euclid(WIN), min[1].div_euclid(WIN));
                let (i1, j1) = (max[0].div_euclid(WIN) + 1, max[1].div_euclid(WIN) + 1);
                let (w, h) = ((i1 - i0 + 1) as usize, (j1 - j0 + 1) as usize);
                let (mut wins, mut class, mut low) = (Vec::new(), Vec::new(), Vec::new());
                if let Some(walls) = &walls {
                    let mut corners = Vec::with_capacity(w * h);
                    let mut near = Vec::with_capacity(w * h);
                    for j in 0..h as i32 {
                        for i in 0..w as i32 {
                            let p = walls.winner_near((i0 + i) * WIN, (j0 + j) * WIN);
                            corners.push(p.map_or(NONE, |(i, _)| i));
                            near.push(p.map(|(_, n)| n));
                        }
                    }
                    wins = vec![[NONE; 5]; (w - 1) * (h - 1)];
                    class = vec![class::TERMS; (w - 1) * (h - 1)];
                    low = vec![0; (w - 1) * (h - 1)];
                    for j in 0..h - 1 {
                        for i in 0..w - 1 {
                            let at = [
                                j * w + i,
                                j * w + i + 1,
                                (j + 1) * w + i,
                                (j + 1) * w + i + 1,
                            ];
                            let c = at.map(|a| corners[a]);
                            let sq = j * (w - 1) + i;
                            for p in c {
                                push_winner(&mut wins[sq], p);
                            }
                            if c.iter().any(|v| *v != c[0]) {
                                let (x, z) = (
                                    (i0 + i as i32) * WIN + WIN / 2,
                                    (j0 + j as i32) * WIN + WIN / 2,
                                );
                                push_winner(&mut wins[sq], walls.winner(x, z).unwrap_or(NONE));
                                continue;
                            }
                            if c[0] == NONE {
                                continue;
                            }
                            let d = at.map(|a| near[a].expect("a winner").d);
                            (class[sq], low[sq]) = square_class(walls, c[0], d);
                        }
                    }
                }
                Part {
                    plan,
                    k,
                    walls,
                    i0,
                    j0,
                    w: w - 1,
                    wins,
                    class,
                    low,
                }
            })
            .collect();
        let columns = (i64::from(max[0] - min[0]) + 1) * (i64::from(max[1] - min[1]) + 1);
        let keep = parts.iter().any(|p| p.walls.is_some()) && columns <= KEEP_COLUMNS as i64;
        let done = if keep {
            (0..columns)
                .map(|_| std::sync::atomic::AtomicI32::new(UNSET))
                .collect()
        } else {
            Vec::new()
        };
        Patch {
            min,
            max,
            parts,
            done,
        }
    }

    /// Whether the patch was made for column `(x, z)`.
    pub fn covers(&self, x: i32, z: i32) -> bool {
        (self.min[0]..=self.max[0]).contains(&x) && (self.min[1]..=self.max[1]).contains(&z)
    }

    /// How many canyons the patch holds.
    pub fn canyons(&self) -> usize {
        self.parts.len()
    }

    /// The ground at a column the patch covers, `g` without canyons.
    pub fn ground(&self, g: i32, x: i32, z: i32) -> i32 {
        use std::sync::atomic::Ordering::Relaxed;
        let slot = (!self.done.is_empty()).then(|| {
            let w = (self.max[0] - self.min[0] + 1) as usize;
            &self.done[(z - self.min[1]) as usize * w + (x - self.min[0]) as usize]
        });
        if let Some(v) = slot.map(|s| s.load(Relaxed)).filter(|v| *v != UNSET) {
            return v;
        }
        let mut out = g;
        for part in &self.parts {
            let lift = part.canyon().lift_at(x, z);
            if lift != 0 {
                out = part.ground(lift, g, x, z);
                break;
            }
        }
        if let Some(s) = slot {
            s.store(out, Relaxed);
        }
        out
    }
}

/// The ground at one column with no patch: the winners found for it alone,
/// which are the patch's at the same lattice points.
pub(crate) fn ground_alone(canyon: &Canyon, walls: &Walls, g: i32, x: i32, z: i32) -> i32 {
    let lift = canyon.lift_at(x, z);
    ground_in(
        lift,
        Some(walls),
        &mut |px, pz| walls.winner(px, pz),
        g,
        x,
        z,
    )
}

#[cfg(test)]
impl Patch {
    /// Checks every square's winners against the walls' own search at its
    /// corners and, where they differ, its middle, and counts its squares by
    /// [`class`]: what the tests compare the patch's shortcuts by.
    pub(crate) fn checked(&self) -> [usize; 3] {
        let mut classes = [0; 3];
        for part in &self.parts {
            let Some(walls) = &part.walls else {
                continue;
            };
            for (sq, have) in part.wins.iter().enumerate() {
                classes[part.class[sq] as usize] += 1;
                let (i, j) = ((sq % part.w) as i32, (sq / part.w) as i32);
                let (x0, z0) = ((part.i0 + i) * WIN, (part.j0 + j) * WIN);
                let c = [(0, 0), (WIN, 0), (0, WIN), (WIN, WIN)]
                    .map(|(dx, dz)| walls.winner(x0 + dx, z0 + dz));
                let mut want: Vec<u32> = c.iter().flatten().copied().collect();
                if c.iter().any(|w| *w != c[0]) {
                    want.extend(walls.winner(x0 + WIN / 2, z0 + WIN / 2));
                }
                want.sort_unstable();
                want.dedup();
                let mut have: Vec<u32> = have.iter().copied().filter(|p| *p != NONE).collect();
                have.sort_unstable();
                assert_eq!(have, want, "the square at {x0} {z0}");
            }
        }
        classes
    }
}
