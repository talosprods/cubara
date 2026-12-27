//! **The crowns of a wood's trees** (`docs/BIOMES.md` §7.5): which cells round a
//! trunk's top are leaves.
//!
//! A crown is a few bunches of leaves, each a ball, with an outline that strays a
//! little from cell to cell; then what hangs loose is dropped and every hole of one
//! cell closed, so it stays one crown and costs no more faces than it shows. The
//! structure's file says the bunches ([`CrownDef`]), and [`Crowns`] grows them once,
//! when it is loaded: a table of cells that whoever draws a tree reads, the chunk it
//! stands in and the models it is drawn as further away. Integers only.

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::TreePart;

/// How far a crown may reach from its trunk, in blocks: a row of it is a bit a block in a
/// `u32`.
pub const CROWN_REACH: i32 = 11;
/// The cells across the table of a crown's row.
const ACROSS: usize = 2 * CROWN_REACH as usize + 1;
/// The rows a crown may fill, from the topmost block of the trunk.
const ROWS: std::ops::RangeInclusive<i32> = -36..=14;
/// How many shades of green the leaves of a wood have.
pub const LEAF_SHADES: usize = 4;

/// A bunch of leaves: its middle and its half widths `(x, y, z)`, in half blocks, the
/// middle from that of the trunk's topmost block.
pub type Bunch = ((i32, i32, i32), (i32, i32, i32));

/// A bough: a line of logs from one block to another, both from the trunk's topmost block.
/// It carries a bunch that hangs beside the trunk, so that no leaves float.
pub type Bough = ((i32, i32, i32), (i32, i32, i32));

/// A root: a pillar of logs beside the trunk's foot, `(x, z)` from the trunk, and how
/// many blocks high from the ground the trunk stands on.
pub type Root = (i32, i32, i32);

/// The crowns of one form, as authored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CrownDef {
    /// How many trees in 100 have one of them, in the thick of the wood. The list goes from
    /// small to large: towards the edge of a wood the last ones thin out.
    pub share: u32,
    /// The trunk's height, least and most.
    pub trunk: (i32, i32),
    /// How far the outline strays, in 4,096ths of a ball's half width squared.
    pub ragged: u32,
    /// Which way it strays: each number is another crown of this form, with a block more
    /// or less here and there, so that few trees of a wood are quite alike.
    pub grains: Vec<u32>,
    /// A hole may only be at its edge: what would be a window in a side of it is closed
    /// ([`is_eye`]).
    #[serde(default)]
    pub closed: bool,
    /// It is skirts a block thick over each other: its boxes are sought row by row. A
    /// large crown is otherwise looked through two rows at a time, which does not see a
    /// skirt that lies on one.
    #[serde(default)]
    pub skirts: bool,
    pub bunches: Vec<Bunch>,
    #[serde(default)]
    pub boughs: Vec<Bough>,
    #[serde(default)]
    pub roots: Vec<Root>,
}

/// One kind of tree among those of a wood: how wide its trunk is, and its crowns.
#[derive(Debug, Clone, Copy)]
pub struct Species<'a> {
    /// The trunk's width in blocks, one or two. The trunk fills `0..width` both ways, and a
    /// crown's middle is the trunk's.
    pub width: i32,
    pub crowns: &'a [CrownDef],
}

/// Which of a wood's trees one is: its crown, how it is turned and how green it is.
/// The default is the lone oak, which has one shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TreeLook {
    pub crown: u8,
    /// Quarter turns, 0 to 3.
    pub turn: u8,
    /// Which of the [`LEAF_SHADES`].
    pub shade: u8,
}

/// **How a tree stands among others**, which says how large it may be: the crowns of a kind
/// are listed from small to large.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stature {
    /// In a wood so many in 1,000 thick: every crown in the thick of it, only the small
    /// ones at its edge.
    Wooded(u32),
    /// Alone in open land: broad, and now and then the largest there is. PROVISIONAL.
    Alone,
    /// Where trees hardly live, at the line they end at: the smallest. PROVISIONAL.
    Stunted,
}

impl Stature {
    /// From where to where in the list it draws, in thousandths of the trees.
    fn part(self) -> [u32; 2] {
        match self {
            // Half of it at the very edge, all of it from 600 on.
            Self::Wooded(thick) => [0, 500 + thick.min(600) * 500 / 600],
            Self::Alone => [300, 1000],
            Self::Stunted => [0, 250],
        }
    }
}

/// One crown, grown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crown {
    /// Which of the kinds of tree it is one of, by the order they were given in.
    kind: u8,
    /// Which of the forms it is one of, by the order of the files.
    form: u8,
    /// How wide its trunk is.
    width: i32,
    /// How many trees in 100 have its form, and in 100,000 this crown.
    share: u32,
    own_share: u32,
    trunk: (i32, i32),
    /// The rows with leaves, lowest and highest, from the trunk's topmost block.
    rows: (i32, i32),
    reach: i32,
    /// Per quarter turn, row and `z`: the leaves along `x`, a bit each, from
    /// `-CROWN_REACH` on.
    leaves: [Vec<Row>; 4],
    /// The rows with boughs, lowest and highest, and the boughs as the leaves are kept; none
    /// for most trees.
    bough_rows: (i32, i32),
    boughs: [Vec<Row>; 4],
    /// Per quarter turn the roots.
    roots: [Vec<Root>; 4],
    /// The mean of its columns' highest leaves, from the trunk's topmost block.
    mean_top: i32,
    /// [`CrownDef::skirts`].
    skirts: bool,
}

/// A row of a crown's table: per `z` a bit for each `x`.
type Row = [u32; ACROSS];

/// The crowns of a wood, kind by kind, in the order of their files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crowns(Vec<Crown>);

/// How far the outline of a crown's boxes may be off its own, in hundredths of it: where
/// they take the place of its blocks, and further out ([`Crown::boxes_within`]).
/// PROVISIONAL.
pub const NEAR_BY: u32 = 12;
pub const WIDE_BY: u32 = 25;
/// ...and how many boxes a crown is at most.
const MOST_BOXES: usize = 8;

/// **How much daylight there is under the leaves of a wood**, of 15: under a roof of
/// [`ROOF`] of them. By day half of the light in the open, on the screen. PROVISIONAL.
pub const UNDER_LEAVES: u8 = 12;
/// How many leaves over a block close the roof: under a stray bunch and at the rim of a
/// crown the sun comes through.
pub const ROOF: u32 = 3;
/// How much a leaf has that hangs under such a roof: leaves let light through, so that a
/// crown is dark green from below and not black. PROVISIONAL.
const LEAF_IN_THE_SHADE: u8 = 13;

/// The daylight under such a roof where the solve has `sky`, which knows only what comes
/// in from beside the crown: the leaves let it through, so that it is as light round a
/// large tree's trunk as at the rim of its crown. In a cave's mouth or behind a wall it
/// goes out within a few blocks.
pub fn under_a_roof(sky: u8) -> u8 {
    (2 * sky).min(UNDER_LEAVES)
}

/// The daylight a leaf of a wood is drawn in where there is `sky` before it: all of it,
/// or the one shade leaves have; in a dark place what there is. Two steps and not eleven,
/// since each step cuts a crown in more faces.
pub fn leaf_light(sky: u8) -> u8 {
    match sky {
        0..6 => sky,
        6..=UNDER_LEAVES => LEAF_IN_THE_SHADE,
        _ => crate::MAX_LIGHT,
    }
}

/// The steps to a cell's six neighbours.
const BESIDE: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

/// A number that looks drawn, the same everywhere.
fn scatter(grain: u32, cell: [i32; 3]) -> u32 {
    let mut h = grain.wrapping_mul(0x9E37_79B1);
    for v in cell {
        h = (h ^ v as u32).wrapping_mul(0x85EB_CA6B);
        h ^= h >> 13;
    }
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^ (h >> 16)
}

/// The cells of a bough, face to face: each step along the axis that lags most behind,
/// up before out, so that no light falls between two of its logs.
fn bough_cells((from, to): Bough) -> Vec<[i32; 3]> {
    let (from, to): ([i32; 3], [i32; 3]) = (from.into(), to.into());
    let far: [i32; 3] = std::array::from_fn(|a| (to[a] - from[a]).abs());
    let (mut at, mut gone) = (from, [0; 3]);
    let mut cells = vec![at];
    for _ in 0..far.iter().sum::<i32>() {
        let left = [1, 0, 2].into_iter().filter(|&a| gone[a] < far[a]);
        let lags = |a: usize, b: usize| (2 * gone[a] + 1) * far[b] < (2 * gone[b] + 1) * far[a];
        let Some(axis) = left.reduce(|best, a| if lags(a, best) { a } else { best }) else {
            break;
        };
        at[axis] += (to[axis] - from[axis]).signum();
        gone[axis] += 1;
        cells.push(at);
    }
    cells
}

/// The logs beside the trunk that hold the crown's bunches, from its topmost block.
fn boughs_of(def: &CrownDef, width: i32) -> BTreeSet<[i32; 3]> {
    let cells = def.boughs.iter().flat_map(|&bough| bough_cells(bough));
    cells.filter(|&cell| !is_trunk(cell, width)).collect()
}

/// Whether a cell is of the trunk, from its topmost block down.
fn is_trunk([x, y, z]: [i32; 3], width: i32) -> bool {
    (0..width).contains(&x) && (0..width).contains(&z) && y <= 0
}

/// A mark for every cell of a crown's table.
struct Marks(Vec<bool>);

impl Marks {
    fn none() -> Self {
        Self(vec![false; ROWS.count() * ACROSS * ACROSS])
    }

    fn place([x, y, z]: [i32; 3]) -> Option<usize> {
        let across = |v: i32| {
            let v = usize::try_from(v + CROWN_REACH).ok()?;
            (v < ACROSS).then_some(v)
        };
        let row = ROWS.contains(&y).then(|| (y - ROWS.start()) as usize)?;
        Some((row * ACROSS + across(z)?) * ACROSS + across(x)?)
    }

    fn has(&self, cell: [i32; 3]) -> bool {
        Self::place(cell).is_some_and(|k| self.0[k])
    }

    fn set(&mut self, cell: [i32; 3], to: bool) {
        if let Some(k) = Self::place(cell) {
            self.0[k] = to;
        }
    }
}

/// Whether an empty cell is a window in a side of a crown: looked at along `x` or along
/// `z`, something stands within two cells of it above, below and on both sides. Two, so
/// that a window two cells wide is one as well. A notch in the outline is none: one of
/// its four sides is open.
fn is_eye(cell: [i32; 3], full: impl Fn([i32; 3]) -> bool) -> bool {
    let ends = |axis: usize, way: i32| {
        (1..=2).any(|d| {
            let mut at = cell;
            at[axis] += way * d;
            full(at)
        })
    };
    let closed = |axis: usize| ends(axis, -1) && ends(axis, 1);
    closed(1) && (closed(0) || closed(2))
}

/// The leaves of a crown, from the trunk's topmost block (of a wide trunk the one with the
/// lowest `x` and `z`); the logs are not among them.
fn grown(def: &CrownDef, grain: u32, width: i32) -> BTreeSet<[i32; 3]> {
    let boughs = boughs_of(def, width);
    let is_log = |cell: [i32; 3]| is_trunk(cell, width) || boughs.contains(&cell);
    let strays = |cell: [i32; 3]| {
        let ragged = def.ragged as i32;
        // By cells of two blocks: tufts, and not crumbs.
        let tuft = cell.map(|v| v >> 1);
        (scatter(grain, tuft) % (2 * def.ragged + 1)) as i32 - ragged
    };
    let middle = width - 1;
    let across = -CROWN_REACH..=CROWN_REACH;
    let mut leaves = Marks::none();
    // The bunches are small in the table: each is looked for where it can be, a block round
    // it for what strays.
    let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
    for &((cx, cy, cz), (rx, ry, rz)) in &def.bunches {
        let (c, r) = ([cx + middle, cy, cz + middle], [rx, ry, rz]);
        let span = |a: usize| {
            let table = if a == 1 { ROWS } else { across.clone() };
            let from = (c[a] - r[a] - 3).div_euclid(2).max(*table.start());
            from..=((c[a] + r[a] + 3).div_euclid(2) + 1).min(*table.end())
        };
        for a in 0..3 {
            lo[a] = lo[a].min(*span(a).start() - 1);
            hi[a] = hi[a].max(*span(a).end() + 1);
        }
        let part = |v: i32, a: usize| (2 * v - c[a]).pow(2) * 4096 / (r[a] * r[a]);
        for (y, z) in span(1).flat_map(|y| span(2).map(move |z| (y, z))) {
            for x in span(0) {
                if part(x, 0) + part(y, 1) + part(z, 2) <= 4096 + strays([x, y, z]) {
                    leaves.set([x, y, z], true);
                }
            }
        }
    }
    let cells = || {
        let rows = (lo[1]..=hi[1]).flat_map(|y| (lo[2]..=hi[2]).map(move |z| (y, z)));
        rows.flat_map(|(y, z)| (lo[0]..=hi[0]).map(move |x| [x, y, z]))
            .filter(|&cell| Marks::place(cell).is_some())
    };
    let beside = |[x, y, z]: [i32; 3]| BESIDE.map(|[a, b, c]| [x + a, y + b, z + c]);
    let full = |leaves: &Marks, cell| {
        let near = beside(cell).into_iter();
        near.filter(|&n| leaves.has(n) || is_log(n)).count()
    };
    for _ in 0..2 {
        let loose = |&cell: &[i32; 3]| leaves.has(cell) && full(&leaves, cell) < 2;
        let loose: Vec<_> = cells().filter(loose).collect();
        loose.into_iter().for_each(|cell| leaves.set(cell, false));
        let hole = |&cell: &[i32; 3]| !leaves.has(cell) && full(&leaves, cell) >= 5;
        let holes: Vec<_> = cells().filter(hole).collect();
        holes.into_iter().for_each(|cell| leaves.set(cell, true));
    }
    if def.closed {
        loop {
            let eye = |&cell: &[i32; 3]| {
                let full = |c| leaves.has(c) || is_log(c);
                !full(cell) && is_eye(cell, full)
            };
            let eyes: Vec<_> = cells().filter(eye).collect();
            if eyes.is_empty() {
                break;
            }
            eyes.into_iter().for_each(|cell| leaves.set(cell, true));
        }
    }
    // What hangs together with the trunk.
    let mut held = BTreeSet::new();
    let trunk = ROWS.flat_map(|y| (0..width).flat_map(move |x| (0..width).map(move |z| [x, y, z])));
    let mut edge: Vec<[i32; 3]> = trunk.filter(|&c| is_log(c)).chain(boughs.clone()).collect();
    while let Some(cell) = edge.pop() {
        for next in beside(cell) {
            if leaves.has(next) && !is_log(next) && held.insert(next) {
                edge.push(next);
            }
        }
    }
    held
}

/// `(x, z)` after `turn` quarter turns about the middle of a trunk so wide: as the renderer
/// turns a model.
pub fn turned([x, z]: [i32; 2], turn: u8, width: i32) -> [i32; 2] {
    (0..turn & 3).fold([x, z], |[x, z], _| [width - 1 - z, x])
}

/// Cells as a table, per quarter turn, and its lowest and highest row.
fn table(cells: &BTreeSet<[i32; 3]>, width: i32) -> ([Vec<Row>; 4], (i32, i32)) {
    let low = cells.iter().map(|c| c[1]).min().unwrap_or(0);
    let high = cells.iter().map(|c| c[1]).max().unwrap_or(-1);
    let tables = std::array::from_fn(|turn| {
        let mut rows = vec![[0u32; ACROSS]; (high - low + 1) as usize];
        for &[x, y, z] in cells {
            let [x, z] = turned([x, z], turn as u8, width);
            rows[(y - low) as usize][(z + CROWN_REACH) as usize] |= 1 << (x + CROWN_REACH);
        }
        rows
    });
    (tables, (low, high))
}

impl Crown {
    /// The crown of the form `def` that strays as its `n`th grain says; `None` for one
    /// without a leaf.
    fn of([kind, form]: [usize; 2], width: i32, def: &CrownDef, n: usize) -> Option<Self> {
        let cells = grown(def, def.grains[n], width);
        cells.first()?;
        let boughs = boughs_of(def, width);
        let foot = def.roots.iter().map(|&(x, z, _)| [x, 0, z]);
        // The furthest of its blocks, whichever way it is turned: a wide trunk's middle is
        // not on a block.
        let all = cells.iter().chain(&boughs).copied().chain(foot);
        let reach = all
            .flat_map(|[x, _, z]| [x, z, width - 1 - x, width - 1 - z])
            .map(i32::abs)
            .max()?;
        let (leaves, rows) = table(&cells, width);
        let (boughs, bough_rows) = table(&boughs, width);
        let mut tops = std::collections::BTreeMap::new();
        for &[x, y, z] in &cells {
            let top = tops.entry([x, z]).or_insert(y);
            *top = y.max(*top);
        }
        let (sum, columns) = (tops.values().sum::<i32>(), tops.len() as i32);
        // The parts of a form's share are all of it.
        let up_to = |n: usize| def.share * 1000 * n as u32 / def.grains.len() as u32;
        let roots = std::array::from_fn(|turn| {
            let roots = def.roots.iter().map(|&(x, z, high)| {
                let [x, z] = turned([x, z], turn as u8, width);
                (x, z, high)
            });
            roots.collect()
        });
        Some(Self {
            kind: kind as u8,
            form: form as u8,
            width,
            share: def.share,
            own_share: up_to(n + 1) - up_to(n),
            trunk: def.trunk,
            rows,
            reach,
            leaves,
            bough_rows,
            boughs,
            roots,
            mean_top: (2 * sum + columns).div_euclid(2 * columns),
            skirts: def.skirts,
        })
    }

    /// Which of the kinds of tree it is one of.
    pub fn kind(&self) -> usize {
        self.kind as usize
    }

    /// How wide its trunk is, in blocks: it fills `0..width` both ways from where the tree
    /// stands.
    pub fn width(&self) -> i32 {
        self.width
    }

    /// The rows with boughs, lowest and highest, from the trunk's topmost block: an empty
    /// range where it has none.
    pub fn bough_rows(&self) -> (i32, i32) {
        self.bough_rows
    }

    /// The boughs of a row, as [`leaves`](Self::leaves) gives the leaves.
    pub fn boughs(&self, turn: u8, dy: i32, dz: i32) -> u32 {
        Self::bits(
            &self.boughs[(turn & 3) as usize],
            dy - self.bough_rows.0,
            dz,
        )
    }

    /// The roots at its trunk's foot.
    pub fn roots(&self, turn: u8) -> &[Root] {
        &self.roots[(turn & 3) as usize]
    }

    /// The highest of its blocks, from the trunk's topmost.
    pub fn highest(&self) -> i32 {
        self.rows.1.max(self.bough_rows.1)
    }

    /// **Every block of a tree** with this crown, turned so, on a trunk `height` high: from
    /// the lowest block of its trunk, logs before leaves.
    pub fn parts(&self, turn: u8, height: i32) -> Vec<([i32; 3], TreePart)> {
        let wide = 0..self.width;
        let trunk = wide
            .clone()
            .flat_map(|x| wide.clone().map(move |z| (x, z, height, TreePart::Trunk)));
        let roots = self.roots(turn).iter();
        let pillars = trunk.chain(roots.map(|&(x, z, high)| (x, z, high, TreePart::Bough)));
        let logs = pillars.flat_map(|(x, z, high, part)| (0..high).map(move |y| ([x, y, z], part)));
        let hung = |rows: (i32, i32), row: &dyn Fn(i32, i32) -> u32, part| {
            let mut out = Vec::new();
            for (dy, dz) in
                (rows.0..=rows.1).flat_map(|y| (-CROWN_REACH..=CROWN_REACH).map(move |z| (y, z)))
            {
                let mut left = row(dy, dz);
                while left != 0 {
                    let x = left.trailing_zeros() as i32 - CROWN_REACH;
                    left &= left - 1;
                    out.push(([x, height - 1 + dy, dz], part));
                }
            }
            out
        };
        let boughs = hung(
            self.bough_rows,
            &|dy, dz| self.boughs(turn, dy, dz),
            TreePart::Bough,
        );
        let leaves = hung(
            self.rows,
            &|dy, dz| self.leaves(turn, dy, dz),
            TreePart::Canopy,
        );
        logs.chain(boughs).chain(leaves).collect()
    }

    fn bits(rows: &[Row], row: i32, dz: i32) -> u32 {
        let row = usize::try_from(row).ok().and_then(|row| rows.get(row));
        let z = usize::try_from(dz + CROWN_REACH).unwrap_or(ACROSS);
        row.and_then(|row| row.get(z)).copied().unwrap_or(0)
    }

    /// How many trees in 100 have its form ([`CrownDef::share`]).
    pub fn share(&self) -> u32 {
        self.share
    }

    /// The trunk's height, least and most.
    pub fn trunk(&self) -> (i32, i32) {
        self.trunk
    }

    /// The rows with leaves, lowest and highest, from the trunk's topmost block.
    pub fn rows(&self) -> (i32, i32) {
        self.rows
    }

    /// How far it reaches from its trunk to the sides, in blocks.
    pub fn reach(&self) -> i32 {
        self.reach
    }

    /// How high the crown stands in the mean of its columns, from the trunk's topmost
    /// block: what a wide cell shows of it.
    pub fn mean_top(&self) -> i32 {
        self.mean_top
    }

    /// The leaves of the row `dy` from the trunk's topmost block and `dz` from the
    /// trunk, along `x`: a bit each, the lowest [`CROWN_REACH`] blocks before the trunk.
    pub fn leaves(&self, turn: u8, dy: i32, dz: i32) -> u32 {
        Self::bits(&self.leaves[(turn & 3) as usize], dy - self.rows.0, dz)
    }

    /// Whether a cell is under a roof of its leaves ([`ROOF`]), from the trunk's topmost
    /// block.
    pub fn is_roofed(&self, [dx, dy, dz]: [i32; 3]) -> bool {
        let over = (dy + 1..=self.rows.1).filter(|&y| self.is_leaf(0, [dx, y, dz]));
        over.count() >= ROOF as usize
    }

    /// The highest leaf over the column, from the trunk's topmost block.
    pub fn top_at(&self, turn: u8, [dx, dz]: [i32; 2]) -> Option<i32> {
        let (low, high) = self.rows;
        (low..=high)
            .rev()
            .find(|&dy| self.is_leaf(turn, [dx, dy, dz]))
    }

    /// Whether the cell `[dx, dy, dz]` from the trunk's topmost block is a leaf.
    pub fn is_leaf(&self, turn: u8, [dx, dy, dz]: [i32; 3]) -> bool {
        (-CROWN_REACH..=CROWN_REACH).contains(&dx)
            && self.leaves(turn, dy, dz) >> (dx + CROWN_REACH) & 1 == 1
    }
}

/// A box of a crown's leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrownBox {
    /// Its lowest block, and the one past its highest, from the trunk's topmost.
    pub lo: [i32; 3],
    pub hi: [i32; 3],
    /// Which of its sides are not wholly against the other boxes: +x, -x, +y, -y, +z, -z.
    pub seen: [bool; 6],
}

impl CrownBox {
    pub fn holds(&self, cell: [i32; 3]) -> bool {
        (0..3).all(|a| (self.lo[a]..self.hi[a]).contains(&cell[a]))
    }

    /// The cells before the side `d`.
    fn before(&self, d: usize) -> impl Iterator<Item = [i32; 3]> {
        let (axis, u, v) = (d / 2, (d / 2 + 1) % 3, (d / 2 + 2) % 3);
        let (lo, hi) = (self.lo, self.hi);
        let past = if d.is_multiple_of(2) {
            hi[axis]
        } else {
            lo[axis] - 1
        };
        (lo[u]..hi[u]).flat_map(move |a| {
            (lo[v]..hi[v]).map(move |b| {
                let mut cell = [0; 3];
                (cell[axis], cell[u], cell[v]) = (past, a, b);
                cell
            })
        })
    }
}

impl Crown {
    /// **The crown as `n` boxes one over another**, from the trunk's topmost block: what it
    /// is drawn as far away, where only its outline tells what kind it is. So they are
    /// sought by that and not by what they hold, as `fitted` does it: by what
    /// each of the two views from the side shows ([`SIDES`]), the view from above a
    /// little. Each box stands over the trunk, and the last reaches the crown's top row:
    /// a tree keeps its point. Always `n` of them for a crown of `n` rows or more: every
    /// far tree draws the same faces.
    pub fn boxes(&self, n: usize) -> Vec<CrownBox> {
        let mut boxes = self.sought_from_the_sides(n);
        self.nudge(&mut boxes);
        seen_sides(&mut boxes);
        boxes
    }

    /// The `x` and the `z` a row of leaves is seen at from either side, as bits: what
    /// [`boxes`](Self::boxes) measures against. A crown of skirts has the notches between
    /// them filled, each row as wide as the widest of it and the rows less than a skirt
    /// ([`SKIRT`]) below: boxes can not show them, and sought among them they are a block on
    /// a thin neck where a cone is a spire.
    fn shadows(&self, row: i32) -> [u32; 2] {
        let below = if self.skirts { SKIRT - 1 } else { 0 };
        self.shadow((row - below).max(self.rows.0), row)
    }

    /// The same of the rows from `first` to `last` themselves.
    fn shadow(&self, first: i32, last: i32) -> [u32; 2] {
        let mut shadows = [0; 2];
        for y in first..=last {
            let rows = &self.leaves[0][(y - self.rows.0) as usize];
            shadows[0] |= rows.iter().fold(0, |all, &bits| all | bits);
            let along = (0..ACROSS).filter(|&z| rows[z] != 0);
            shadows[1] |= along.fold(0, |all, z| all | 1 << z);
        }
        shadows
    }

    /// The `n` boxes, the lowest first, that are least off the crown as seen from the two
    /// sides: what a row costs is its own, so the best boxes under a row are those the best
    /// boxes further up stand on.
    fn sought_from_the_sides(&self, n: usize) -> Vec<CrownBox> {
        let (low, high) = self.rows;
        let shadows: Vec<[u32; 2]> = (low..=high).map(|y| self.shadows(y)).collect();
        let tall = shadows.len();
        // Every side a box may have, over the trunk.
        let spans: Vec<(i32, i32)> = (-self.reach..=0)
            .flat_map(|lo| (self.width..=self.reach + 1).map(move |hi| (lo, hi)))
            .collect();
        let off = |shadow: u32, span: (i32, i32)| outline_cost(shadow, bits_of(span));
        // `under[s][a][y]`: what the rows below `y` cost with the side `spans[s]`.
        let under: Vec<[Vec<u32>; 2]> = spans
            .iter()
            .map(|&span| {
                std::array::from_fn(|a| {
                    let mut sum = 0;
                    let rows = shadows.iter().map(|row| {
                        sum += off(row[a], span);
                        sum
                    });
                    std::iter::once(0).chain(rows).collect()
                })
            })
            .collect();
        // What the rows from `a` to `b` cost as one box, and its sides: the narrowest of the best.
        let one = |a: usize, b: usize| {
            let best = |axis: usize| {
                let costs = |s: usize| {
                    let (lo, hi) = spans[s];
                    (under[s][axis][b] - under[s][axis][a], hi - lo, s)
                };
                let (cost, _, s) = (0..spans.len()).map(costs).min().expect("a side");
                (cost, spans[s])
            };
            let ((cost_x, x), (cost_z, z)) = (best(0), best(1));
            (cost_x + cost_z, (a, b, x, z))
        };
        let seg: Vec<Vec<_>> = (0..tall)
            .map(|a| (a + 1..=tall).map(|b| one(a, b)).collect())
            .collect();
        let left_out = |row: &[u32; 2]| off(row[0], (0, 0)) + off(row[1], (0, 0));
        // `best[b]`: the rows below `b` with so many boxes among them, what they cost and
        // which they are; `None` where so many do not fit.
        type Below = Option<(u32, Vec<Slab>)>;
        let n = n.clamp(1, tall);
        let mut sum = 0;
        let mut best: Vec<Below> = std::iter::once(0)
            .chain(shadows.iter().map(|row| {
                sum += left_out(row);
                sum
            }))
            .map(|cost| Some((cost, Vec::new())))
            .collect();
        // One box more on top of the best below row `a`, up to row `b`.
        let on = |best: &[Below], a: usize, b: usize| {
            let (cost, boxes) = best[a].as_ref()?;
            let (more, the_box) = seg[a][b - a - 1];
            let mut boxes = boxes.clone();
            boxes.push(the_box);
            Some((cost + more, boxes))
        };
        let least =
            |of: &mut dyn Iterator<Item = (u32, Vec<Slab>)>| of.min_by_key(|(cost, _)| *cost);
        for _ in 1..n {
            let mut next: Vec<Below> = vec![None];
            for b in 1..=tall {
                // Either a box that ends here, or a row of air on top.
                let air = next[b - 1]
                    .as_ref()
                    .map(|(cost, boxes)| (cost + left_out(&shadows[b - 1]), boxes.clone()));
                let ends = (0..b).filter_map(|a| on(&best, a, b));
                next.push(least(&mut ends.chain(air)));
            }
            best = next;
        }
        // The last is a box up to the top row.
        let (_, boxes) = least(&mut (0..tall).filter_map(|a| on(&best, a, tall))).expect("a box");
        boxes
            .into_iter()
            .map(|(a, b, x, z)| CrownBox {
                lo: [x.0, low + a as i32, z.0],
                hi: [x.1, low + b as i32, z.1],
                seen: [true; 6],
            })
            .collect()
    }

    /// What [`boxes`](Self::boxes) seeks to make small: the two views from the side, and
    /// the view from above at a quarter of one.
    fn outline_cost_of(&self, boxes: &[CrownBox]) -> u32 {
        let (low, high) = self.rows;
        let mut cost = 0;
        let mut above = [0u32; ACROSS];
        for y in low..=high {
            let mut boxed = [0; 2];
            for b in boxes.iter().filter(|b| (b.lo[1]..b.hi[1]).contains(&y)) {
                boxed[0] |= bits_of((b.lo[0], b.hi[0]));
                boxed[1] |= bits_of((b.lo[2], b.hi[2]));
            }
            let shadow = self.shadows(y);
            cost += SIDES * (outline_cost(shadow[0], boxed[0]) + outline_cost(shadow[1], boxed[1]));
            let rows = &self.leaves[0][(y - low) as usize];
            above
                .iter_mut()
                .zip(rows)
                .for_each(|(all, row)| *all |= row);
        }
        for (z, &leaves) in (-CROWN_REACH..).zip(&above) {
            let over = boxes.iter().filter(|b| (b.lo[2]..b.hi[2]).contains(&z));
            let boxed = over.fold(0, |all, b| all | bits_of((b.lo[0], b.hi[0])));
            cost += outline_cost(leaves, boxed);
        }
        cost
    }

    /// Each side of each box a block out or in for as long as that brings the outline
    /// nearer, the view from above with it.
    fn nudge(&self, boxes: &mut [CrownBox]) {
        let mut least = self.outline_cost_of(boxes);
        let sides = [(0, false), (0, true), (2, false), (2, true)];
        let mut moved = true;
        while moved {
            moved = false;
            let moves = (0..boxes.len())
                .flat_map(|i| sides.map(|side| (i, side)))
                .flat_map(|(i, side)| [-1, 1].map(|by| (i, side, by)));
            for (i, (axis, far), by) in moves {
                let was = boxes[i];
                let end = if far {
                    &mut boxes[i].hi[axis]
                } else {
                    &mut boxes[i].lo[axis]
                };
                *end += by;
                let over_the_trunk = boxes[i].lo[axis] <= 0 && boxes[i].hi[axis] >= self.width;
                let within =
                    boxes[i].lo[axis] >= -self.reach && boxes[i].hi[axis] <= self.reach + 1;
                let cost = (over_the_trunk && within).then(|| self.outline_cost_of(boxes));
                match cost.filter(|&cost| cost < least) {
                    Some(cost) => (least, moved) = (cost, true),
                    None => boxes[i] = was,
                }
            }
        }
    }

    /// A crown of skirts as a fir, the lowest box first: its rows in `n` bands as high as
    /// each other, each a skirt as wide as the widest of them and over it a notch as wide as
    /// the narrowest. Skirts and notches narrow from band to band above the widest, and the
    /// highest notch is as narrow as the trunk, which is the tip.
    fn fir(&self, n: usize) -> Vec<CrownBox> {
        let (low, high) = self.rows;
        let tall = (high - low + 1) as usize;
        let n = n.min(tall / 2);
        let end = |k: usize| low + (k * tall / n) as i32;
        let trunk = [(0, self.width); 2];
        let of = |k: usize, widest: bool| -> Span {
            let rows = (end(k)..end(k + 1)).map(|y| self.shadow(y, y));
            let spans = rows.filter(|s| s[0] != 0).map(|s| s.map(span));
            let spans = spans.map(|s| [0, 1].map(|a| (s[a].0.min(0), s[a].1.max(self.width))));
            let wide = |s: &Span| wide_of(s);
            let found = if widest {
                spans.max_by_key(wide)
            } else {
                spans.min_by_key(wide)
            };
            found.unwrap_or(trunk)
        };
        let mut skirts: Vec<Span> = (0..n).map(|k| of(k, true)).collect();
        let mut notches: Vec<Span> = (0..n).map(|k| of(k, false)).collect();
        notches[n - 1] = trunk;
        let widest = (0..n).max_by_key(|&k| wide_of(&skirts[k])).expect("a band");
        narrow_above(&mut skirts, widest);
        narrow_above(&mut notches, widest);
        let boxes = (0..n).flat_map(|k| {
            let skirt = end(k) + if end(k + 1) - end(k) >= 4 { 2 } else { 1 };
            [
                slab(skirts[k], end(k), skirt),
                slab(notches[k], skirt, end(k + 1)),
            ]
        });
        let mut boxes: Vec<CrownBox> = boxes.collect();
        seen_sides(&mut boxes);
        boxes
    }

    /// A crown of skirts as `n` steps of a cone, the lowest first: the rows in `n` bands as
    /// high as each other, each as wide as its rows are in the mean of the outline with the
    /// notches filled, never wider than the one under it above the widest, and the highest
    /// as narrow as the trunk, which is the tip.
    fn cone(&self, n: usize) -> Vec<CrownBox> {
        let (low, high) = self.rows;
        let tall = (high - low + 1) as usize;
        let n = n.min(tall);
        let end = |k: usize| low + (k * tall / n) as i32;
        let mean = |k: usize, a: usize| {
            let rows = (end(k)..end(k + 1)).map(|y| self.shadows(y)[a]);
            let spans = rows.filter(|&bits| bits != 0).map(span);
            let (lo, hi, m) = spans.fold((0, 0, 0), |s, (lo, hi)| (s.0 + lo, s.1 + hi, s.2 + 1));
            let round = |v: i32| (2 * v + m).div_euclid(2 * m.max(1));
            (round(lo).min(0), round(hi).max(self.width))
        };
        let mut steps: Vec<Span> = (0..n).map(|k| [mean(k, 0), mean(k, 1)]).collect();
        steps[n - 1] = [(0, self.width); 2];
        let widest = (0..n).max_by_key(|&k| wide_of(&steps[k])).expect("a step");
        narrow_above(&mut steps, widest);
        let mut boxes: Vec<CrownBox> = (0..n).map(|k| slab(steps[k], end(k), end(k + 1))).collect();
        seen_sides(&mut boxes);
        boxes
    }

    /// The fewest boxes as tall as the crown to a block, whose outline is off by no more
    /// than so many hundredths of its own ([`outline_off`](Self::outline_off)).
    ///
    /// **A crown of skirts is drawn as a fir**: sought box by box its skirts are plates a
    /// block thick round a post, the plates are lost to sight and a spruce stands as a square
    /// tower. Where its boxes take the place of its blocks it is skirts and notches that
    /// narrow to a tip, further out a cone of steps.
    pub fn boxes_within(&self, hundredths: u32) -> Vec<CrownBox> {
        if self.skirts {
            return match hundredths >= WIDE_BY {
                true => self.cone(FAR_STEPS),
                false => self.fir(BANDS),
            };
        }
        self.fitted(|boxes| {
            let (off, all) = self.outline_off(boxes);
            let as_tall = boxes.iter().any(|b| b.hi[1] >= self.rows.1);
            as_tall && off * 100 <= hundredths * all
        })
    }

    /// Its boughs as boxes one log wide, from the trunk's topmost block: each row of logs
    /// that lie end to end is one.
    pub fn bough_boxes(&self) -> Vec<CrownBox> {
        let (low, high) = self.bough_rows;
        let r = CROWN_REACH;
        let cells = (low..=high).flat_map(|y| (-r..=r).map(move |z| (y, z)));
        let is_log = |[x, y, z]: [i32; 3]| self.boughs(0, y, z) >> (x + r) & 1 == 1;
        let logs = cells.flat_map(|(y, z)| (-r..=r).map(move |x| [x, y, z]));
        let mut left: BTreeSet<[i32; 3]> = logs.filter(|&cell| is_log(cell)).collect();
        let mut boxes = Vec::new();
        while let Some(&lo) = left.first() {
            let run = |axis: usize| {
                let cell = |n: i32| std::array::from_fn(|a| lo[a] + if a == axis { n } else { 0 });
                (0..)
                    .map(cell)
                    .take_while(|c| left.contains(c))
                    .collect::<Vec<[i32; 3]>>()
            };
            let logs = [run(0), run(2)].into_iter().max_by_key(Vec::len);
            let logs = logs.expect("two runs");
            let hi = logs[logs.len() - 1].map(|v| v + 1);
            logs.iter().for_each(|cell| {
                left.remove(cell);
            });
            boxes.push(CrownBox {
                lo,
                hi,
                seen: [true; 6],
            });
        }
        boxes
    }

    /// How far the outline of the boxes is off the crown's, looked at along each axis: the
    /// squares of a block only one of the two fills, and how many the crown fills.
    pub fn outline_off(&self, boxes: &[CrownBox]) -> (u32, u32) {
        let ((low, high), r) = (self.rows, self.reach);
        let range = |a: usize| if a == 1 { low..=high } else { -r..=r };
        let (mut off, mut all) = (0, 0);
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for (a, b) in range(u).flat_map(|a| range(v).map(move |b| (a, b))) {
                let cell = |c: i32| {
                    let mut p = [0; 3];
                    (p[axis], p[u], p[v]) = (c, a, b);
                    p
                };
                let leaf = range(axis).any(|c| self.is_leaf(0, cell(c)));
                let boxed = range(axis).any(|c| boxes.iter().any(|b| b.holds(cell(c))));
                all += u32::from(leaf);
                off += u32::from(leaf != boxed);
            }
        }
        (off, all)
    }

    /// Box by box until there are `enough`: each new one takes in the most leaves not
    /// taken in yet, less the air it takes with them, and then each of the others is
    /// sought once more against the rest.
    fn fitted(&self, enough: impl Fn(&[CrownBox]) -> bool) -> Vec<CrownBox> {
        let mut boxes: Vec<CrownBox> = Vec::new();
        while boxes.len() < MOST_BOXES && !enough(&boxes) {
            boxes.push(self.best_box(&boxes));
            for _ in 1..boxes.len() {
                boxes.remove(0);
                boxes.push(self.best_box(&boxes));
            }
        }
        boxes.retain(|b| b.lo < b.hi);
        seen_sides(&mut boxes);
        boxes
    }

    fn best_box(&self, taken: &[CrownBox]) -> CrownBox {
        let (low, high) = self.rows;
        let corner = [-self.reach, low, -self.reach];
        let across = 2 * self.reach as usize + 1;
        let [nx, ny, nz] = [across, (high - low + 1) as usize, across];
        let worth = |cell: [i32; 3]| match is_trunk(cell, self.width)
            || taken.iter().any(|b| b.holds(cell))
        {
            true => 0,
            false if self.is_leaf(0, cell) => 1,
            false => -1,
        };
        // What the box from the corner up to each cell is worth.
        let at = |x: usize, y: usize, z: usize| (x * (ny + 1) + y) * (nz + 1) + z;
        let mut sums = vec![0i32; (nx + 1) * (ny + 1) * (nz + 1)];
        for (x, y) in (0..nx).flat_map(|x| (0..ny).map(move |y| (x, y))) {
            let mut along = 0;
            for z in 0..nz {
                along += worth([x, y, z].map(|v| v as i32).add(corner));
                sums[at(x + 1, y + 1, z + 1)] =
                    along + sums[at(x, y + 1, z + 1)] + sums[at(x + 1, y, z + 1)]
                        - sums[at(x, y, z + 1)];
            }
        }
        let mut best = (0, [[0; 3]; 2]);
        // A large crown is looked through two blocks at a time: each side twice as many
        // cells is four times as many boxes, and it is drawn from as far.
        let step = if nx * ny > 250 { 2 } else { 1 };
        let ends = move |n: usize| (0..n).step_by(step).chain([n]);
        let spans = |n: usize| {
            ends(n).flat_map(move |a| ends(n).filter(move |&b| b > a).map(move |b| (a, b)))
        };
        let single = |n: usize| (0..n).flat_map(move |a| (a + 1..=n).map(move |b| (a, b)));
        let rows: Vec<_> = match self.skirts {
            true => single(ny).collect(),
            false => spans(ny).collect(),
        };
        let rows = &rows;
        for ((x0, x1), (y0, y1)) in spans(nx).flat_map(|x| rows.iter().map(move |&y| (x, y))) {
            let up_to = |z: usize| {
                sums[at(x1, y1, z)] - sums[at(x0, y1, z)] - sums[at(x1, y0, z)]
                    + sums[at(x0, y0, z)]
            };
            let mut least = (0, 0);
            for z in 1..=nz {
                let sum = up_to(z);
                if sum - least.0 > best.0 {
                    let ends = [[x0, y0, least.1], [x1, y1, z]];
                    best = (sum - least.0, ends.map(|e| e.map(|v| v as i32).add(corner)));
                }
                least = least.min((sum, z));
            }
        }
        let [lo, hi] = best.1;
        let seen = [true; 6];
        CrownBox { lo, hi, seen }
    }
}

/// How many bands of a skirt and a notch a crown of skirts has where its boxes take the
/// place of its blocks, and how many steps its cone has further out
/// ([`Crown::boxes_within`]). PROVISIONAL.
const BANDS: usize = 4;
const FAR_STEPS: usize = 5;

/// The first block and the one past the last, along `x` and along `z`.
type Span = [(i32, i32); 2];

/// Those of the bits of a row's shadow, along one of the two.
fn span(bits: u32) -> (i32, i32) {
    let first = bits.trailing_zeros() as i32 - CROWN_REACH;
    let past = 32 - bits.leading_zeros() as i32 - CROWN_REACH;
    (first, past)
}

fn wide_of([x, z]: &Span) -> i32 {
    x.1 - x.0 + z.1 - z.0
}

/// Each above the `widest` kept within the one under it.
fn narrow_above(spans: &mut [Span], widest: usize) {
    for k in widest + 1..spans.len() {
        let under = spans[k - 1];
        for (side, (lo, hi)) in spans[k].iter_mut().zip(under) {
            *side = (side.0.max(lo), side.1.min(hi));
        }
    }
}

/// A box of `span` from the row `from` to before `to`.
fn slab([x, z]: Span, from: i32, to: i32) -> CrownBox {
    CrownBox {
        lo: [x.0, from, z.0],
        hi: [x.1, to, z.1],
        seen: [true; 6],
    }
}

/// The rows of a box, from the first to before the last, and its `x` and `z`.
type Slab = (usize, usize, (i32, i32), (i32, i32));

/// The rows from one skirt of a crown of skirts to the next, in the far outline. Chosen from
/// the spruce's, not derived.
const SKIRT: i32 = 3;

/// What a block of leaves left outside the far boxes counts for, and a block of air taken
/// along, in their outline: so that a ragged spire is as large from afar as it is. Chosen,
/// not derived.
const LEFT_OUT: u32 = 3;
const TAKEN_ALONG: u32 = 2;
/// How much a view from the side counts for the view from above.
const SIDES: u32 = 4;

/// What one line of the outline costs: the leaves' bits against the boxes'.
fn outline_cost(leaves: u32, boxed: u32) -> u32 {
    LEFT_OUT * (leaves & !boxed).count_ones() + TAKEN_ALONG * (boxed & !leaves).count_ones()
}

/// The blocks from `lo` to before `hi` across a crown, as the bits of its rows.
fn bits_of((lo, hi): (i32, i32)) -> u32 {
    let below = |end: i32| (1u32 << (end + CROWN_REACH).clamp(0, 31)) - 1;
    below(hi) & !below(lo)
}

/// Which sides of each box are not wholly against the others.
fn seen_sides(boxes: &mut [CrownBox]) {
    let all = boxes.to_vec();
    let free = |cell| !all.iter().any(|b| b.holds(cell));
    for b in boxes {
        b.seen = std::array::from_fn(|d| b.before(d).any(free));
    }
}

/// A sum of two corners.
trait Add {
    fn add(self, other: Self) -> Self;
}

impl Add for [i32; 3] {
    fn add(self, other: Self) -> Self {
        std::array::from_fn(|a| self[a] + other[a])
    }
}

impl Crowns {
    /// The crowns of these kinds of tree, a number each in this order; `None` where there
    /// are none, or one that grows nothing.
    pub fn of(species: &[Species]) -> Option<Self> {
        let each = species.iter().enumerate().flat_map(|(kind, of)| {
            let defs = of.crowns.iter();
            defs.map(move |def| (kind, of.width, def))
        });
        let each = each.enumerate().flat_map(|(form, (kind, width, def))| {
            let grains = 0..def.grains.len();
            grains.map(move |n| Crown::of([kind, form], width, def, n))
        });
        let crowns: Option<Vec<Crown>> = each.collect();
        crowns.filter(|crowns| !crowns.is_empty()).map(Self)
    }

    pub fn all(&self) -> &[Crown] {
        &self.0
    }

    /// The first crown of every form: what the models are made of, whose few boxes do not
    /// show a block more or less.
    pub fn forms(&self) -> impl Iterator<Item = &Crown> {
        self.0
            .chunk_by(|a, b| a.form == b.form)
            .map(|form| &form[0])
    }

    /// Which of the [`forms`](Self::forms) a tree of that look has.
    pub fn form_of(&self, look: TreeLook) -> usize {
        self.get(look).form as usize
    }

    /// The crown of `look`.
    pub fn get(&self, look: TreeLook) -> &Crown {
        &self.0[(look.crown as usize).min(self.0.len() - 1)]
    }

    /// The crowns of one kind of tree, each with its place in the list.
    fn of_kind(&self, kind: usize) -> impl Iterator<Item = (usize, &Crown)> {
        let all = self.0.iter().enumerate();
        all.filter(move |(_, crown)| crown.kind() == kind)
    }

    /// Which crown a draw from 0 to 999 gives a tree of the kind that stands so.
    pub fn drawn(&self, kind: usize, draw: u32, stature: Stature) -> u8 {
        let all: u32 = self.of_kind(kind).map(|(_, c)| c.own_share).sum();
        let [first, end] = stature.part().map(|part| all / 1000 * part);
        let mut left = first + draw * (end - first) / 1000;
        let mut last = 0;
        for (k, crown) in self.of_kind(kind) {
            if left < crown.own_share {
                return k as u8;
            }
            left -= crown.own_share;
            last = k;
        }
        last as u8
    }

    /// **How high a wood `thick` in 1,000 stands in the mean**, and where its leaves
    /// begin, in blocks from the ground's top block, its kinds of tree by their weights:
    /// as [`drawn`](Self::drawn) draws its trees, each with the middle of its trunk's
    /// heights.
    pub fn mean_stand(&self, mix: &[(u8, u32)], thick: u32) -> (i32, i32) {
        let (mut all, mut top, mut from) = (0i64, 0i64, 0i64);
        for &(kind, weight) in mix {
            let shares: u32 = self.of_kind(kind.into()).map(|(_, c)| c.own_share).sum();
            let mut left = shares / 1000 * Stature::Wooded(thick).part()[1];
            for (_, crown) in self.of_kind(kind.into()) {
                let n = left.min(crown.own_share);
                left -= n;
                let n = i64::from(n * weight);
                // Twice the trunk's topmost block over the ground's.
                let topmost = i64::from(crown.trunk.0 + crown.trunk.1);
                top += n * (topmost + 2 * i64::from(crown.mean_top));
                from += n * (topmost + 2 * i64::from(crown.rows.0));
                all += n;
            }
        }
        let all = all.max(1);
        let mean = |sum: i64| (sum + all).div_euclid(2 * all) as i32;
        (mean(top), mean(from))
    }

    /// The least and the greatest height of the kind's trunks, how far its widest crown
    /// reaches from them, and how far its highest stands over them.
    pub fn bounds_of(&self, kind: usize) -> ((i32, i32), i32, i32) {
        let trunks = self.of_kind(kind).map(|(_, c)| c.trunk);
        let ends = trunks.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        let most = |of: fn(&Crown) -> i32| self.of_kind(kind).map(|(_, c)| of(c)).max();
        (
            ends.unwrap_or((0, 0)),
            most(Crown::reach).unwrap_or(0),
            most(Crown::highest).unwrap_or(0),
        )
    }

    /// How far the widest reaches from its trunk, in blocks.
    pub fn reach(&self) -> i32 {
        self.0.iter().map(|c| c.reach).max().unwrap_or(0)
    }

    /// The least and the greatest height of a trunk.
    pub fn trunks(&self) -> (i32, i32) {
        let least = self.0.iter().map(|c| c.trunk.0).min().unwrap_or(0);
        (least, self.0.iter().map(|c| c.trunk.1).max().unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StructureRegistry;

    fn shipped() -> Vec<CrownDef> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/structures");
        let structures = StructureRegistry::load(&dir).expect("assets/structures");
        let oak = structures.get(crate::structure::FOREST_OAK);
        oak.expect("the oak of a wood").canopy.crowns.clone()
    }

    fn oaks(defs: &[CrownDef]) -> Option<Crowns> {
        Crowns::of(&[Species {
            width: 1,
            crowns: defs,
        }])
    }

    /// Every crown of the file, and the leaves it is grown of.
    fn shipped_crowns() -> Vec<(Crown, BTreeSet<[i32; 3]>)> {
        let crowns = oaks(&shipped()).expect("crowns");
        let grains = shipped().into_iter().flat_map(|def| {
            let grains = def.grains.clone();
            grains.into_iter().map(move |grain| grown(&def, grain, 1))
        });
        crowns.0.into_iter().zip(grains).collect()
    }

    /// **The shipped crowns are trees**: no row the outline of the one under it, a top
    /// that closes, no flat lid wider than three blocks, half of the trunk bare and
    /// room for a player under the lowest leaf.
    #[test]
    fn the_shipped_crowns_are_untidy_and_close() {
        let (defs, crowns) = (shipped(), shipped_crowns());
        assert!(crowns.len() >= 16, "{} crowns", crowns.len());
        for (k, (crown, _)) in crowns.iter().enumerate() {
            let def = &defs[crown.form as usize];
            let (low, high) = crown.rows();
            let row = |dy: i32| -> Vec<u32> {
                let z = -CROWN_REACH..=CROWN_REACH;
                z.map(|dz| crown.leaves(0, dy, dz)).collect()
            };
            let count = |row: &[u32]| row.iter().map(|z| z.count_ones()).sum::<u32>();
            for dy in low..high {
                assert_ne!(row(dy), row(dy + 1), "crown {k}: rows {dy} and the next");
            }
            assert!(count(&row(high)) <= 17, "crown {k} ends in a table");
            for dy in low..=high {
                let open: Vec<u32> = row(dy)
                    .iter()
                    .zip(row(dy + 1))
                    .map(|(leaf, over)| leaf & !over)
                    .collect();
                let lid = |z: &[u32]| {
                    let all = z.iter().fold(u32::MAX, |all, z| all & z);
                    all & all >> 1 & all >> 2 & all >> 3 != 0
                };
                assert!(
                    !open.windows(4).any(lid),
                    "crown {k}: a lid four wide at row {dy}"
                );
            }
            // From the trunk's foot: its topmost block is `trunk - 1` over it.
            let lowest = def.trunk.0 - 1 + low;
            assert!(lowest >= 2, "crown {k}: leaves {lowest} over the ground");
            assert!(
                lowest * 100 >= 45 * def.trunk.0,
                "crown {k} hides its trunk"
            );
            assert!(crown.reach() <= 6, "crown {k} reaches {}", crown.reach());
        }
        let shares: u32 = defs.iter().map(|def| def.share).sum();
        assert_eq!(shares, 100);
    }

    /// **A birch looks at nobody**: no crown of its forms has a window in a side of it,
    /// which is seen as a dark square, two of them as eyes. The same crowns left open
    /// have them.
    #[test]
    fn a_closed_crown_has_no_window_in_its_sides() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/structures");
        let structures = StructureRegistry::load(&dir).expect("assets/structures");
        let birch = structures.get("cubara:birch").expect("a birch");
        let windows = |def: &CrownDef| {
            let across = -CROWN_REACH..=CROWN_REACH;
            let mut found = 0;
            for &grain in &def.grains {
                let leaves = grown(def, grain, 1);
                let full = |c: [i32; 3]| leaves.contains(&c) || is_trunk(c, 1);
                let rows = ROWS.flat_map(|y| across.clone().map(move |z| (y, z)));
                let cells = rows.flat_map(|(y, z)| across.clone().map(move |x| [x, y, z]));
                found += cells.filter(|&c| !full(c) && is_eye(c, full)).count();
            }
            found
        };
        let mut open = 0;
        for def in &birch.canopy.crowns {
            assert!(def.closed);
            assert_eq!(windows(def), 0, "a window in a birch of {:?}", def.trunk);
            open += windows(&CrownDef {
                closed: false,
                ..def.clone()
            });
        }
        assert!(open > 0, "no window to close: this test sees nothing");
    }

    /// **No two crowns of a form are alike, and all of them are that form**: a leaf more or
    /// less here and there, one block out or in at most, and no hole to look through.
    #[test]
    fn a_crown_strays_a_block_from_its_form() {
        let beside = |[x, y, z]: [i32; 3]| {
            let next = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
            let next = next.into_iter().flat_map(|d| [d, d.map(|v: i32| -v)]);
            next.map(move |[dx, dy, dz]| [x + dx, y + dy, z + dz])
        };
        for (k, def) in shipped().iter().enumerate() {
            let round = CrownDef {
                ragged: 0,
                ..def.clone()
            };
            let round = grown(&round, 0, 1);
            let inside = |c: [i32; 3]| round.contains(&c) || (c[0], c[2]) == (0, 0) && c[1] <= 0;
            let mut seen = BTreeSet::new();
            for &grain in &def.grains {
                let own = grown(def, grain, 1);
                for &leaf in own.difference(&round) {
                    let near = beside(leaf).any(inside);
                    assert!(near, "form {k}, grain {grain}: a leaf far out at {leaf:?}");
                }
                for &gap in round.difference(&own) {
                    let near = beside(gap).any(|c| !inside(c));
                    assert!(near, "form {k}, grain {grain}: a gap deep in at {gap:?}");
                }
                // From each side: no empty square with leaves on all four sides of it.
                for axis in 0..3 {
                    let flat = |[x, y, z]: [i32; 3]| [[y, z], [x, z], [x, y]][axis];
                    let outline: BTreeSet<[i32; 2]> = own.iter().copied().map(flat).collect();
                    let any = |at: &dyn Fn([i32; 2]) -> bool| outline.iter().any(|&c| at(c));
                    let across = -2 * CROWN_REACH..2 * CROWN_REACH;
                    let squares = across
                        .clone()
                        .flat_map(|a| across.clone().map(move |b| (a, b)));
                    for (a, b) in squares.filter(|&(a, b)| !outline.contains(&[a, b])) {
                        let hole = any(&|c| c[1] == b && c[0] < a)
                            && any(&|c| c[1] == b && c[0] > a)
                            && any(&|c| c[0] == a && c[1] < b)
                            && any(&|c| c[0] == a && c[1] > b);
                        assert!(
                            !hole,
                            "form {k}, grain {grain}, axis {axis}: open at {a} {b}"
                        );
                    }
                }
                assert!(seen.insert(own), "form {k}: grain {grain} is another's");
            }
        }
    }

    /// A quarter turn moves every leaf and loses none; four of them are none.
    #[test]
    fn a_turned_crown_is_the_same_crown() {
        for (crown, cells) in shipped_crowns() {
            for turn in 0..4 {
                let (low, high) = crown.rows();
                let bits = |dy: i32| -> u32 {
                    let z = -CROWN_REACH..=CROWN_REACH;
                    z.map(|dz| crown.leaves(turn, dy, dz).count_ones()).sum()
                };
                let all: u32 = (low..=high).map(bits).sum();
                assert_eq!(all as usize, cells.len());
                for &[x, y, z] in &cells {
                    let [tx, tz] = turned([x, z], turn, 1);
                    assert!(
                        crown.is_leaf(turn, [tx, y, tz]),
                        "{x} {y} {z} turned {turn}"
                    );
                }
            }
        }
        assert_eq!(turned([2, 1], 1, 1), [-1, 2]);
        assert_eq!(turned([2, 1], 4, 1), [2, 1]);
    }

    /// Under a roof of leaves it is as light everywhere, but in a cave's mouth; leaves have
    /// two lights by day, the brighter one in the open; and neither makes the dark bright,
    /// nor a leaf darker than what is under it.
    #[test]
    fn a_roof_has_one_shade_and_its_leaves_a_lighter_one() {
        let all = 0..=crate::MAX_LIGHT;
        let under: Vec<u8> = all.clone().map(under_a_roof).collect();
        assert_eq!(
            under[..6],
            [0, 2, 4, 6, 8, 10],
            "it goes out in a few blocks"
        );
        assert!(under[6..].iter().all(|&light| light == UNDER_LEAVES));

        let leaves: Vec<u8> = all.map(leaf_light).collect();
        assert_eq!(leaves[..6], [0, 1, 2, 3, 4, 5], "in the dark");
        let (shade, open) = leaves[6..].split_at(UNDER_LEAVES as usize - 5);
        assert!(shade.iter().all(|&light| light == LEAF_IN_THE_SHADE));
        assert!(open.iter().all(|&light| light == crate::MAX_LIGHT));
        assert!((0..).zip(&leaves).all(|(sky, &light)| sky <= light));
    }

    /// **A few boxes are the crown from afar**: as many as its outline asks, and few.
    #[test]
    fn a_few_boxes_have_the_outline_of_the_crown() {
        let crowns = oaks(&shipped()).expect("crowns");
        let (mut faces, mut trees) = ([0; 2], 0);
        for (k, crown) in crowns.forms().enumerate() {
            for (i, off_by) in [NEAR_BY, WIDE_BY].into_iter().enumerate() {
                let boxes = crown.boxes_within(off_by);
                let (off, all) = crown.outline_off(&boxes);
                let seen = boxes.iter().flat_map(|b| b.seen).filter(|&s| s).count();
                // The other crowns of the form are as near to them, but for those few blocks.
                let others = crowns.all().iter().filter(|other| other.form == crown.form);
                let others = others.map(|other| {
                    let (off, all) = other.outline_off(&boxes);
                    100 * off / all
                });
                let furthest = others.max().expect("a crown");
                println!(
                    "form {k}: {} boxes, {seen} faces, {off} of {all} off, {furthest}% at most",
                    boxes.len()
                );
                assert!(off * 100 <= off_by * all, "form {k}: {off} of {all}");
                let top = boxes.iter().map(|b| b.hi[1] - 1).max().expect("boxes");
                let highest = crown.rows().1;
                assert!(
                    top == highest || top + 1 == highest,
                    "form {k}: as tall as {top}, the crown {highest}"
                );
                assert!(furthest <= off_by + 10, "form {k}: {furthest}%");
                faces[i] += (seen as u32 + 4) * crown.share;
            }
            trees += crown.share;
        }
        let mean = faces.map(|n| f64::from(n) / f64::from(trees));
        println!("faces a tree in the mean, trunk and all: {mean:?}");
        assert!(
            mean[0] <= 34.0 && mean[1] <= 20.0,
            "too many faces: {mean:?}"
        );
    }

    /// **Far away a tree has the shape of its kind**: its two boxes are near its outline
    /// as seen from the side, stand over the trunk, and reach its top row, so that a
    /// spruce keeps its point. Held, for each kind, to what was measured (the boxes
    /// sought by what they hold were off by up to 55 in a hundred).
    #[test]
    fn a_far_tree_has_the_shape_of_its_kind() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/structures");
        let structures = StructureRegistry::load(&dir).expect("assets/structures");
        let structures = structures.in_a_wood();
        let names: Vec<_> = structures.kinds().map(|k| k.name.clone()).collect();
        let crowns = structures.woods().expect("a wood");
        let mut most = std::collections::BTreeMap::new();
        for (k, crown) in crowns.forms().enumerate() {
            let boxes = crown.boxes(2);
            assert_eq!(boxes.len(), 2, "form {k}");
            for b in &boxes {
                for a in [0, 2] {
                    assert!(
                        b.lo[a] <= 0 && b.hi[a] >= crown.width,
                        "form {k}: {b:?} is beside the trunk"
                    );
                }
            }
            assert!(boxes[0].hi[1] <= boxes[1].lo[1], "form {k}: {boxes:?}");
            assert_eq!(boxes[1].hi[1] - 1, crown.rows.1, "form {k}: its top");
            // The two views from the side, in hundredths of the crown's own.
            let (mut off, mut all) = (0, 0);
            for y in crown.rows.0..=crown.rows.1 {
                let shadow = crown.shadows(y);
                for (a, axis) in [0, 2].into_iter().enumerate() {
                    let over = boxes.iter().filter(|b| (b.lo[1]..b.hi[1]).contains(&y));
                    let boxed = over.fold(0, |sum, b| sum | bits_of((b.lo[axis], b.hi[axis])));
                    off += (shadow[a] ^ boxed).count_ones();
                    all += shadow[a].count_ones();
                }
            }
            let name = names[crown.kind()].as_str();
            let worst = most.entry(name).or_insert(0);
            *worst = (100 * off / all).max(*worst);
        }
        println!("off from the sides, in hundredths: {most:?}");
        let held = [
            ("cubara:acacia", 23),
            ("cubara:birch", 21),
            ("cubara:giant", 31),
            ("cubara:jungle", 42),
            ("cubara:oak", 18),
            ("cubara:spruce", 25),
        ];
        for (name, held) in held {
            assert!(most[name] <= held, "{name}: {} hundredths off", most[name]);
        }
    }

    /// **The crown of every kind has its outline from afar**, not the oak's alone. The
    /// wide boxes of every form are within [`WIDE_BY`]. The near ones are within
    /// [`NEAR_BY`] for oak, acacia and birch; the three large kinds need more than
    /// [`MOST_BOXES`] for that, which is faces for every tree of a far wood, so they are
    /// held to what was measured.
    #[test]
    fn every_kind_of_tree_has_its_outline_from_afar() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/structures");
        let structures = StructureRegistry::load(&dir).expect("assets/structures");
        let structures = structures.in_a_wood();
        assert_eq!(structures.kinds().count(), 6, "the kinds of a wood");
        let mut far_off = Vec::new();
        for kind in structures.kinds() {
            let crowns = Crowns::of(&[kind.species()]).expect("its crowns");
            for (k, crown) in crowns.forms().enumerate() {
                let near = match kind.name.as_str() {
                    "cubara:jungle" => 23,
                    "cubara:giant" => 17,
                    // Four skirts are not all of a spruce's notches.
                    "cubara:spruce" => 40,
                    _ => NEAR_BY,
                };
                let far = if kind.name == "cubara:spruce" {
                    40
                } else {
                    WIDE_BY
                };
                for (off_by, ring) in [(near, NEAR_BY), (far, WIDE_BY)] {
                    // The boxes are those of the ring, whatever this kind is held to.
                    let boxes = crown.boxes_within(ring);
                    let (off, all) = crown.outline_off(&boxes);
                    let n = boxes.len();
                    let faces = boxes.iter().flat_map(|b| b.seen).filter(|&s| s).count();
                    println!("FACES {} {k} {off_by}: {faces}", kind.name);
                    println!(
                        "{} {k} {off_by}: {n} boxes, {}% off",
                        kind.name,
                        100 * off / all
                    );
                    if off * 100 > off_by * all {
                        far_off.push((kind.name.clone(), k, off_by, 100 * off / all));
                    }
                }
            }
        }
        assert!(far_off.is_empty(), "off its outline: {far_off:?}");
    }

    /// **A spruce is pointed at every ring**: its boxes are stacked without a step out above
    /// the widest of them, the highest is at most half as wide as that one, and they reach
    /// the crown's top row. Sought box by box they were a post with plates round it.
    #[test]
    fn a_spruce_narrows_to_its_tip_at_every_ring() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/structures");
        let structures = StructureRegistry::load(&dir).expect("assets/structures");
        let structures = structures.in_a_wood();
        let mut skirted = 0;
        for kind in structures.kinds() {
            let crowns = Crowns::of(&[kind.species()]).expect("its crowns");
            for (k, crown) in crowns.forms().enumerate().filter(|(_, c)| c.skirts) {
                skirted += 1;
                for ring in [NEAR_BY, WIDE_BY] {
                    let mut boxes = crown.boxes_within(ring);
                    boxes.sort_by_key(|b| b.lo[1]);
                    let at = format!("{} {k} at {ring}", kind.name);
                    let wide = |b: &CrownBox| (b.hi[0] - b.lo[0]).max(b.hi[2] - b.lo[2]);
                    let widest = boxes.iter().map(wide).max().expect("boxes");
                    for pair in boxes.windows(2) {
                        assert!(pair[0].hi[1] <= pair[1].lo[1], "{at}: a plate round a post");
                    }
                    // Near by a skirt and its notch a band, further out the steps alone.
                    let band = if ring == NEAR_BY { 2 } else { 1 };
                    for part in 0..band {
                        let each: Vec<i32> =
                            boxes.iter().skip(part).step_by(band).map(wide).collect();
                        let from = each.iter().position(|w| Some(w) == each.iter().max());
                        let above = &each[from.expect("a widest")..];
                        assert!(above.windows(2).all(|w| w[1] <= w[0]), "{at}: {each:?}");
                    }
                    for pair in boxes.chunks(band).filter(|_| band == 2) {
                        assert!(wide(&pair[1]) <= wide(&pair[0]), "{at}: no skirt");
                    }
                    let skirted = boxes
                        .chunks(band)
                        .filter(|c| band == 2 && wide(&c[1]) < wide(&c[0]));
                    assert!(band == 1 || skirted.count() >= 3, "{at}: a cone");
                    let faces = boxes.iter().flat_map(|b| b.seen).filter(|&s| s).count();
                    println!("FACES {at}: {faces}");
                    // A tenth over the 48 of the plates round a post.
                    assert!(faces <= 52, "{at}: {faces} faces");
                    let top = boxes.last().expect("boxes");
                    assert!(2 * wide(top) <= widest, "{at}: {} of {widest}", wide(top));
                    assert_eq!(wide(top), kind.species().width, "{at}: a blunt tip");
                    assert!(top.hi[1] > crown.rows().1, "{at}: no tip");
                }
            }
        }
        assert!(skirted >= 3, "{skirted} crowns of skirts");
    }

    /// Every crown is drawn about as often as its file says where the wood is thick,
    /// and at its edge the large ones are not.
    #[test]
    fn the_large_ones_stand_in_the_heart_of_a_wood() {
        let (defs, crowns) = (shipped(), oaks(&shipped()).expect("crowns"));
        let count = |thick: u32| {
            let mut n = vec![0u32; defs.len()];
            for crown in (0..1000).map(|draw| crowns.drawn(0, draw, Stature::Wooded(thick))) {
                let look = TreeLook {
                    crown,
                    ..TreeLook::default()
                };
                n[crowns.form_of(look)] += 1;
            }
            n
        };
        for (n, def) in count(650).iter().zip(&defs) {
            assert!(n.abs_diff(def.share * 10) <= 1, "{n} for {}", def.share);
        }
        let edge = count(200);
        assert_eq!(edge.last(), Some(&0), "a giant at the edge");
        assert!(edge[0] > defs[0].share * 10, "{edge:?}");
    }

    /// **Every kind of tree that is shipped stands**, whichever way it is turned: its logs are
    /// one piece, face to face; each leaf hangs on them within the reach its file gives;
    /// a player walks under the lowest leaf; and a wide trunk turns about its own middle.
    #[test]
    fn every_shipped_tree_stands() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/structures");
        let structures = StructureRegistry::load(&dir).expect("assets/structures");
        let beside = |[x, y, z]: [i32; 3]| BESIDE.map(|[a, b, c]| [x + a, y + b, z + c]);
        for kind in ["forest_oak", "birch", "spruce", "acacia", "jungle", "giant"] {
            let def = structures.get(&format!("cubara:{kind}")).expect("a tree");
            let crowns = Crowns::of(&[def.species()]).expect("its crowns");
            for (k, crown) in crowns.all().iter().enumerate() {
                let (least, most) = crown.trunk();
                let (lowest, highest) = def.trunk.height;
                assert!(lowest <= least && most <= highest, "{kind} {k}: its trunk");
                assert!(crown.reach() <= CROWN_REACH, "{kind} {k} is too wide");
                for turn in 0..4 {
                    let parts = crown.parts(turn, least);
                    let of = |part| {
                        let own = parts.iter().filter(move |p| p.1 == part);
                        own.map(|p| p.0).collect::<BTreeSet<_>>()
                    };
                    let (trunk, boughs) = (of(TreePart::Trunk), of(TreePart::Bough));
                    let leaves = of(TreePart::Canopy);
                    let about = |&[x, y, z]: &[i32; 3]| {
                        let [x, z] = turned([x, z], turn, crown.width());
                        [x, y, z]
                    };
                    assert_eq!(trunk, trunk.iter().map(about).collect(), "{kind} {k}");
                    // Log by log from the trunk, and then leaf by leaf from the logs.
                    let grow = |met: &mut BTreeSet<[i32; 3]>, among: &BTreeSet<[i32; 3]>| {
                        let near = met.iter().flat_map(|&c| beside(c));
                        let next: Vec<_> = near.filter(|c| among.contains(c)).collect();
                        let before = met.len();
                        met.extend(next);
                        met.len() > before
                    };
                    let mut met = trunk;
                    while grow(&mut met, &boughs) {}
                    assert!(
                        boughs.is_subset(&met),
                        "{kind} {k}, turn {turn}: a loose bough"
                    );
                    let mut steps = 0;
                    while grow(&mut met, &leaves) {
                        steps += 1;
                    }
                    assert!(
                        leaves.is_subset(&met),
                        "{kind} {k}, turn {turn}: a loose leaf"
                    );
                    assert!(
                        steps <= def.leaf_reach,
                        "{kind} {k}: {steps} leaves from a log"
                    );
                    let low = leaves.iter().map(|c| c[1]).min().expect("a leaf");
                    assert!(low >= 2, "{kind} {k}: leaves {low} over the ground");
                }
            }
        }
    }
}
