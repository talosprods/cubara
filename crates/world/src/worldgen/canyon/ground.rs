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
//! once for the job, not once a column, and only for the squares it reads: a
//! job's area is wider than the columns it reads (a level-0 job reads about a
//! fifth of its squares). And where one piece wins at all four
//! corners of a square, the patch knows from those corners alone whether every
//! column of the square stands on that piece's floor (the land's own ground) or
//! under its wall's foot by more than the wall can climb inside the square (the
//! lifted land): both exact, so such a square reads no term.
//!
//! **A column's tilt is read once** ([`Walls::tilt`]), and only where a term is
//! worked out: every term of the column climbs the stack at it.
//!
//! **The canyon's own floor comes first** (§12.21.13, [`super::floor`]): the ground
//! the terms start from is the floor's where the canyon has one there, with what it
//! wears and the water that stands on it ([`Shaped`]).

use std::sync::{Arc, OnceLock};

use super::floor::{Under, Water};
use super::walls::Walls;
use super::{Canyon, CellPlan};
use crate::worldgen::Cover;

/// The lattice the winners are found on, blocks (§12.21.4).
pub const WIN: i32 = 8;

// A square's middle is not a corner of another square: a lattice point is
// one or the other.
const _: () = assert!(WIN >= 2 && WIN % 2 == 0);

/// No winner: no piece reaches the point.
const NONE: u32 = u32::MAX;

/// A column of a patch not yet worked out.
const UNSET: i64 = i64::MIN;

/// A kept tilt of a column no canyon lifts.
const NO_ROCK: i64 = i64::MAX;

/// **What the canyons make of a column**: its ground, what that wears, and what they say
/// of the water on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shaped {
    /// The ground, 1/256 block above the sea.
    pub ground: i32,
    pub cover: Cover,
    /// [`Water::Land`]: a river of the land stands here where the ground is its own bed.
    /// Else the canyon alone says what stands here ([`Water::meets`]).
    pub water: Water,
}

impl Shaped {
    /// The land as it is, at `ground`.
    pub fn land(ground: i32) -> Shaped {
        Shaped {
            ground,
            cover: Cover::Land,
            water: Water::Land,
        }
    }

    /// The canyon's floor, or the land lifted to `plateau` where that is no higher.
    fn floor(under: &Under, plateau: i32) -> Shaped {
        if under.ground >= plateau {
            return Shaped::land(plateau);
        }
        Shaped {
            ground: under.ground,
            cover: under.cover,
            water: under.water,
        }
    }

    /// In one word, as a patch keeps it: the cover's byte, the water's 32 bits, and from
    /// bit 40 on the ground.
    fn pack(self) -> i64 {
        debug_assert!(self.ground >> 23 == 0 || self.ground >> 23 == -1);
        i64::from(self.ground) << 40 | i64::from(self.water.pack()) << 8 | self.cover as i64
    }

    fn unpack(v: i64) -> Shaped {
        Shaped {
            ground: (v >> 40) as i32,
            cover: Cover::from_u8((v & 0xff) as u8),
            water: Water::unpack((v >> 8) as u32),
        }
    }
}

/// The lowest of the terms of pieces `wins` and the lifted land `plateau` at a
/// column of tilt `t` over a floor `under`: the floor where a term of the land gives
/// it, and else the wall. On the trunk's own floor that floor goes first, whichever
/// line won the column's square: a side canyon's line runs on over it to the river. What
/// the floor says of the water holds at the wall's foot too, or a river of the land would
/// stand there beside it.
fn settle(
    walls: &Walls,
    wins: &[u32],
    under: &Under,
    plateau: i32,
    x: i32,
    z: i32,
    t: i64,
) -> Shaped {
    if under.inside {
        return Shaped::floor(under, plateau);
    }
    let (ground, cover) = lowest(walls, wins, [under.land, under.ground], plateau, x, z, t);
    // A lifted side canyon's floor stands over the land's: it is not the trunk's.
    if ground == under.ground && cover == Cover::Land {
        return Shaped::floor(under, plateau);
    }
    Shaped {
        ground: under.held(ground),
        cover,
        water: under.water.at_a_wall(under.beyond),
    }
}

/// The ground and cover of a column of tilt `t` whose ground is `g`, without canyons
/// and on the trunk's floor ([`Walls::term_of`]), and whose lifted land is `plateau`,
/// from the terms of pieces `wins`: the lowest, and the land's own cover where the
/// lifted land or a term of the land (a floor, lifted by its `u`) gives it, else the
/// wall's ([`Walls::cover`]): of two walls that meet on a ledge, the one whose line lies
/// lower, which has the wider ledge.
pub(super) fn lowest(
    walls: &Walls,
    wins: &[u32],
    g: [i32; 2],
    plateau: i32,
    x: i32,
    z: i32,
    t: i64,
) -> (i32, Cover) {
    // The level of the wall's line, `None` for the land.
    let (mut out, mut from) = (plateau, None);
    for &w in wins {
        let (v, l) = walls.term_of(w, g, x, z, t);
        if v < out {
            (out, from) = (v, l);
        } else if v == out {
            from = from.min(l);
        }
    }
    (out, from.map_or(Cover::Land, |l| walls.cover(out, l, t)))
}

/// The most columns a patch keeps the ground of: a node job's area at map
/// level 3 is 257 x 257. A wider area (a far patch's) reads a column once or
/// twice and keeps none. Chosen, not derived.
const KEEP_COLUMNS: usize = 300 * 300;

/// What a square of [`WIN`] with one winner at its four corners says of its
/// columns ([`Part::class`]).
pub(crate) mod class {
    /// Every column needs the terms.
    pub const TERMS: u8 = 0;
    /// Every column stands on the winner's floor, and the winner keeps its
    /// level: the land's own ground.
    pub const FLOOR: u8 = 1;
    /// Every column whose lifted land stands no higher than the square's
    /// `low` is the lifted land.
    pub const LIFTED: u8 = 2;
}

/// The ground at column `(x, z)`, whose ground without canyons is `g` and
/// which a canyon lifts by `lift` (`U * P`; both 1/256 block): `g` where the
/// lift is 0, else the lower of the lifted land and the winners' terms.
/// `walls` is `None` where only the lift is read (the far quads of map levels 1
/// and 2, until parts 1 and 2 hold their lines, §12.21.11).
pub(crate) fn ground_in(
    lift: i32,
    walls: Option<&Walls>,
    winner: &mut dyn FnMut(i32, i32) -> Option<u32>,
    g: i32,
    x: i32,
    z: i32,
) -> Shaped {
    if lift == 0 {
        return Shaped::land(g);
    }
    let plateau = g.saturating_add(lift);
    let Some(walls) = walls else {
        return Shaped::land(plateau);
    };
    let (terms, n) = winners(winner, x, z);
    if n == 0 {
        return Shaped::land(plateau);
    }
    let under = under(walls, g, x, z);
    settle(walls, &terms[..n], &under, plateau, x, z, walls.tilt(x, z))
}

/// The pieces that win the corners of a column's square and, where those are not one, its
/// middle, and how many they are.
fn winners(winner: &mut dyn FnMut(i32, i32) -> Option<u32>, x: i32, z: i32) -> ([u32; 5], usize) {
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
    (terms, n)
}

/// What the walls' rule starts from at a column whose ground without canyons is
/// `g`: the canyon's own floor where it has one, else that ground.
#[inline]
fn under(walls: &Walls, g: i32, x: i32, z: i32) -> Under {
    match walls.floor() {
        Some(floor) => floor.under(g, x, z),
        None => Under::valley(g),
    }
}

/// What a job over an area reads of the canyons (§12.21.4): the canyons whose
/// lifted land meets it, their walls, and the winners on the lattice of
/// [`WIN`] over it, found once for the job.
#[derive(Debug)]
pub struct Patch {
    min: [i32; 2],
    max: [i32; 2],
    parts: Vec<Part>,
    /// The ground and cover of every column worked out so far ([`UNSET`]
    /// before, [`Shaped::pack`]ed), when a part has walls and the area is small
    /// enough: a column's are a function of the column, so any thread may
    /// store them, and every one stores the same.
    done: Vec<std::sync::atomic::AtomicI64>,
    /// The rock's tilt at the same columns ([`Patch::rock_tilt`]; [`UNSET`]
    /// before, [`NO_ROCK`] for none), made when one is first asked: every
    /// block of rock in a column asks for it.
    tilts: OnceLock<Vec<std::sync::atomic::AtomicI64>>,
}

/// What a square of [`WIN`] of a part says of its columns.
#[derive(Clone, Copy, Debug)]
struct Square {
    /// The pieces its columns read: its corners' winners and, where they
    /// differ, its middle's, each once, [`NONE`] after the last. The same as
    /// [`ground_in`] finds for each column, found once.
    wins: [u32; 5],
    /// What its corners say of its columns ([`class`]), and for
    /// [`class::LIFTED`] the height (1/256 block) no column's term can be under.
    class: u8,
    low: i32,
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
    /// The least a line's canyon is across, rim to rim, where the part keeps
    /// its term (§12.21.5): 0 for a tile's, which keeps every line; above 0
    /// for a far quad's, whose columns lie a lattice cell or more apart and
    /// find their winners alone.
    min_w: f64,
    /// Per lattice point, its winner and the distance to it, and per square,
    /// what it says of its columns: each found the first time a column of the
    /// job needs it, once, by whichever thread asks first (all find the same).
    corners: Vec<OnceLock<Option<(u32, f64)>>>,
    squares: Vec<OnceLock<Square>>,
}

impl Part {
    fn canyon(&self) -> &Canyon {
        &self.plan.canyons[self.k]
    }

    /// The winner at lattice point `(i, j)` of the part and its distance.
    fn corner(&self, walls: &Walls, i: usize, j: usize) -> Option<(u32, f64)> {
        *self.corners[j * (self.w + 1) + i].get_or_init(|| {
            walls
                .winner_near((self.i0 + i as i32) * WIN, (self.j0 + j as i32) * WIN)
                .map(|(p, n)| (p, n.d))
        })
    }

    /// Square `(i, j)` of the part.
    fn square(&self, walls: &Walls, i: usize, j: usize) -> Square {
        *self.squares[j * self.w + i].get_or_init(|| {
            let near =
                [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| self.corner(walls, i + a, j + b));
            let c = near.map(|n| n.map_or(NONE, |(p, _)| p));
            let mut out = Square {
                wins: [NONE; 5],
                class: class::TERMS,
                low: 0,
            };
            for p in c {
                push_winner(&mut out.wins, p);
            }
            let (x, z) = ((self.i0 + i as i32) * WIN, (self.j0 + j as i32) * WIN);
            if c.iter().any(|v| *v != c[0]) {
                let middle = walls.winner(x + WIN / 2, z + WIN / 2);
                push_winner(&mut out.wins, middle.unwrap_or(NONE));
            } else if c[0] != NONE {
                let d = near.map(|n| n.expect("a winner").1);
                (out.class, out.low) = square_class(walls, c[0], d, walls.tilts_in(x, z, WIN));
            }
            out
        })
    }

    /// The ground at a column of the patch that the canyon lifts by `lift`
    /// (not 0): what [`ground_in`] gives, from the square's winners.
    fn ground(&self, lift: i32, g: i32, x: i32, z: i32) -> Shaped {
        let plateau = g.saturating_add(lift);
        let Some(walls) = self.walls.as_deref() else {
            return Shaped::land(plateau);
        };
        if self.min_w > 0.0 {
            let min_w = self.min_w;
            let mut winner = |px, pz| walls.winner_wide(px, pz, min_w);
            return ground_in(lift, Some(walls), &mut winner, g, x, z);
        }
        let (i, j) = (
            (x.div_euclid(WIN) - self.i0) as usize,
            (z.div_euclid(WIN) - self.j0) as usize,
        );
        let sq = self.square(walls, i, j);
        if sq.wins[0] == NONE || (sq.class == class::LIFTED && plateau <= sq.low) {
            return Shaped::land(plateau);
        }
        let under = under(walls, g, x, z);
        if sq.class == class::FLOOR {
            return Shaped::floor(&under, plateau);
        }
        let n = sq.wins.iter().take_while(|p| **p != NONE).count();
        let t = walls.tilt(x, z);
        settle(walls, &sq.wins[..n], &under, plateau, x, z, t)
    }
}

/// `n` columns with nothing worked out.
fn unset(n: usize) -> Vec<std::sync::atomic::AtomicI64> {
    (0..n)
        .map(|_| std::sync::atomic::AtomicI64::new(UNSET))
        .collect()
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
/// piece `w` wins at all of them, `d` being each corner's distance to it and
/// `tilts` the least and most tilt of its columns (`None`: any): the
/// [`class`], and for [`class::LIFTED`] the height (1/256 block) no column's
/// term of `w` can be under. A column lies at most half the square's diagonal
/// from its nearest corner, so it is at most that much nearer the piece, or
/// farther, than every corner.
pub(crate) fn square_class(
    walls: &Walls,
    w: u32,
    d: [f64; 4],
    tilts: Option<(i64, i64)>,
) -> (u8, i32) {
    let half_diagonal = f64::from(WIN / 2) * std::f64::consts::SQRT_2;
    let p = &walls.pieces()[w as usize];
    // On the floor of a line that keeps its level the term is the land's own
    // ground, the lowest any term is; a lifted floor is not.
    if p.umax == 0.0 && d.iter().all(|d| d + half_diagonal <= p.fmin) {
        return (class::FLOOR, 0);
    }
    // Off the floor at every column: a column on it is the land's own
    // ground, under any lifted land.
    if d.iter().any(|d| d - half_diagonal <= p.fmax) {
        return (class::TERMS, 0);
    }
    let nearest = d.iter().copied().fold(f64::MAX, f64::min);
    let least = walls.least_key(w, nearest - half_diagonal, tilts);
    if least > f64::from(i32::MIN) {
        (class::LIFTED, least.floor().min(f64::from(i32::MAX)) as i32)
    } else {
        (class::TERMS, 0)
    }
}

impl Patch {
    /// The patch over `[min, max]` (blocks, inclusive) of `canyons`, each with
    /// its walls or without (the lift alone), a line's term kept only where its
    /// canyon is at least `min_w` across (0: every line).
    pub(crate) fn new(
        min: [i32; 2],
        max: [i32; 2],
        canyons: Vec<(Arc<CellPlan>, usize, Option<Arc<Walls>>)>,
        min_w: f64,
    ) -> Patch {
        let parts: Vec<Part> = canyons
            .into_iter()
            .map(|(plan, k, walls)| {
                let (i0, j0) = (min[0].div_euclid(WIN), min[1].div_euclid(WIN));
                let (i1, j1) = (max[0].div_euclid(WIN) + 1, max[1].div_euclid(WIN) + 1);
                let (w, h) = ((i1 - i0 + 1) as usize, (j1 - j0 + 1) as usize);
                // Found when first asked (`Part::square`); none for a far
                // quad's part.
                let on_lattice = walls.is_some() && min_w == 0.0;
                let lattice = if on_lattice { w * h } else { 0 };
                let squares = if on_lattice { (w - 1) * (h - 1) } else { 0 };
                Part {
                    plan,
                    k,
                    walls,
                    i0,
                    j0,
                    w: w - 1,
                    min_w,
                    corners: (0..lattice).map(|_| OnceLock::new()).collect(),
                    squares: (0..squares).map(|_| OnceLock::new()).collect(),
                }
            })
            .collect();
        let columns = (i64::from(max[0] - min[0]) + 1) * (i64::from(max[1] - min[1]) + 1);
        let keep = parts.iter().any(|p| p.walls.is_some()) && columns <= KEEP_COLUMNS as i64;
        let done = unset(if keep { columns as usize } else { 0 });
        Patch {
            min,
            max,
            parts,
            done,
            tilts: OnceLock::new(),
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

    /// **The tilt of a canyon's rock at a column the patch covers**, 1/256
    /// block (§12.21.9): `None` where no canyon lifts the land, and there rock
    /// is stone -- the ground rule's own test of whether a column is a
    /// canyon's ([`column`](Self::column)). The walls' tilt
    /// ([`Walls::tilt`]: 0 in a cell no piece reaches, where the bands lie
    /// level), and 0 for a part without its walls (a far quad of 512 or
    /// wider, which reads the lift alone).
    #[inline]
    pub fn rock_tilt(&self, x: i32, z: i32) -> Option<i64> {
        use std::sync::atomic::Ordering::Relaxed;
        let slot = self
            .slot(x, z)
            .map(|i| &self.tilts.get_or_init(|| unset(self.done.len()))[i]);
        match slot.map_or(UNSET, |s| s.load(Relaxed)) {
            UNSET => {}
            NO_ROCK => return None,
            tilt => return Some(tilt),
        }
        let part = self
            .parts
            .iter()
            .find(|part| part.canyon().lift_at(x, z) != 0);
        let tilt = part.map(|part| part.walls.as_ref().map_or(0, |walls| walls.tilt(x, z)));
        if let Some(s) = slot {
            s.store(tilt.unwrap_or(NO_ROCK), Relaxed);
        }
        tilt
    }

    /// Where a column's answers are kept, `None` in a patch that keeps none.
    fn slot(&self, x: i32, z: i32) -> Option<usize> {
        (!self.done.is_empty()).then(|| {
            let w = (self.max[0] - self.min[0] + 1) as usize;
            (z - self.min[1]) as usize * w + (x - self.min[0]) as usize
        })
    }

    /// The ground at a column the patch covers, `g` without canyons.
    pub fn ground(&self, g: i32, x: i32, z: i32) -> i32 {
        self.column(g, x, z).0
    }

    /// The ground at a column the patch covers, `g` without canyons, and what
    /// it wears.
    pub fn column(&self, g: i32, x: i32, z: i32) -> (i32, Cover) {
        let shaped = self.shaped(g, x, z);
        (shaped.ground, shaped.cover)
    }

    /// Whether a canyon of the patch has a floor of its own.
    pub(crate) fn has_floor(&self) -> bool {
        let floor = |p: &Part| p.walls.as_ref().is_some_and(|w| w.floor().is_some());
        self.parts.iter().any(floor)
    }

    /// The highest the canyons' own water stands over the patch, blocks above the
    /// sea; `None` where they have none.
    pub(crate) fn highest_water(&self) -> Option<i32> {
        let floors = self.parts.iter().filter_map(|p| p.walls.as_ref()?.floor());
        floors
            .filter_map(|floor| floor.highest_water(self.min, self.max))
            .max()
    }

    /// What the canyons make of a column the patch covers, `g` without them.
    pub fn shaped(&self, g: i32, x: i32, z: i32) -> Shaped {
        use std::sync::atomic::Ordering::Relaxed;
        let slot = self.slot(x, z).map(|i| &self.done[i]);
        if let Some(v) = slot.map(|s| s.load(Relaxed)).filter(|v| *v != UNSET) {
            return Shaped::unpack(v);
        }
        let mut out = Shaped::land(g);
        for part in &self.parts {
            let lift = part.canyon().lift_at(x, z);
            if lift != 0 {
                out = part.ground(lift, g, x, z);
                break;
            }
        }
        if let Some(s) = slot {
            s.store(out.pack(), Relaxed);
        }
        out
    }
}

/// The ground at one column with no patch, and what it wears: the winners
/// found for it alone, which are the patch's at the same lattice points.
pub(crate) fn ground_alone(canyon: &Canyon, walls: &Walls, g: i32, x: i32, z: i32) -> Shaped {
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

/// The ground at one column over the valley's own, whatever floor the canyon has
/// (§12.21.13): where the canyon's river runs, that river's.
pub(crate) fn valley_alone(canyon: &Canyon, walls: &Walls, g: i32, x: i32, z: i32) -> i32 {
    let plateau = g.saturating_add(canyon.lift_at(x, z));
    let (terms, n) = winners(&mut |px, pz| walls.winner(px, pz), x, z);
    if n == 0 {
        return plateau;
    }
    let (under, t) = (Under::valley(g), walls.tilt(x, z));
    settle(walls, &terms[..n], &under, plateau, x, z, t).ground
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
            for sq in 0..part.squares.len() {
                let (i, j) = (sq % part.w, sq / part.w);
                let square = part.square(walls, i, j);
                let have = &square.wins;
                classes[square.class as usize] += 1;
                let (x0, z0) = ((part.i0 + i as i32) * WIN, (part.j0 + j as i32) * WIN);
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
                // One winner at every corner: the class from the corners at
                // the square's own tilts, which
                // `a_squares_class_holds_for_every_column` holds at every
                // column.
                if let [Some(w), ..] = c {
                    if c.iter().all(|v| *v == Some(w)) {
                        let d = [(0, 0), (WIN, 0), (0, WIN), (WIN, WIN)].map(|(dx, dz)| {
                            walls.winner_near(x0 + dx, z0 + dz).expect("a winner").1.d
                        });
                        let want = square_class(walls, w, d, walls.tilts_in(x0, z0, WIN));
                        assert_eq!((square.class, square.low), want, "the class at {x0} {z0}");
                    }
                }
            }
        }
        classes
    }
}
