//! The cracks in the rock and what they have become: galleries, ramps, rooms and
//! shafts (`docs/CAVES.md` §4).
//!
//! A crack is an edge of a jittered grid. It is a line on the map and stands
//! upright through every layer. On storeys some 32 blocks apart it is open or shut,
//! by one draw each: often round the level of the valley beside it, less and less
//! under that. What is open is a [`Piece`], and [`Cracks`] lists the pieces that
//! reach an area.
//!
//! **One network from every question.** A piece follows from the seed, its own
//! place and the valley's level there, so an area looks no farther than the cells
//! round it, and a chunk, a node and a single block find the same pieces. All of it
//! is in integers: places in sixteenths of a block, chances of 256.
//!
//! **A person can walk it.** A passage is nowhere under three rows high and one
//! block wide, its floor never steps by more than one block, and what crosses it
//! leaves a way past.
//!
//! Every number here is PROVISIONAL: chosen for how a cave is to walk in, and the
//! owner's to change (§12). Nothing in the game asks for these caves yet.

use std::ops::Range;

use super::map::hashing::{hash, hash3};
use super::map::maps::VALLEY_SQUARE;
use super::salts::{
    CRACK_BEND, CRACK_FLOOR, CRACK_MEET, CRACK_NODE, CRACK_OPEN, CRACK_ROOM, CRACK_SINK,
};

#[cfg(test)]
mod tests;

/// The step from a cell of the grid to the next one along its first axis, in
/// sixteenths of a block; the second axis stands square to the first. Each cell has
/// one node.
///
/// Some 96 blocks, at 25 degrees to the axes of the map. Passages that all run due
/// east or due south show the grid on every map somebody draws of them, and their
/// walls are as flat as a building's.
pub const CELL: Place = [87 * BLOCK, 41 * BLOCK];
/// Blocks from the floor of one storey to the next, and the floor of storey 0. A
/// floor's row is the lowest row of air: who stands on it has his feet in it.
pub const STOREY: i32 = 32;
pub const STOREY_BASE: i32 = 8;
/// The floor at a node lies up to so many blocks over or under its storey's, by one
/// draw for each node on each storey. Everything that meets there stands on it, and a
/// passage goes from the floor at its one end to that at the other in steps of a
/// block. Floors all at one height are a building's.
pub const SWAY: i32 = 3;

/// Of 256 cracks on a main level, how many are a gallery: about a third. Fewer, and
/// a cave is a passage of a minute or two; a few more, and most of them are one
/// (§5 has what was counted on the game's land).
pub const GALLERY_CHANCE: i32 = 84;
/// The main levels: the storeys whose floors lie from this far under the valley's
/// level to this far over it.
const MAIN_BELOW: i32 = 48;
const MAIN_ABOVE: i32 = 80;
/// Under the main levels the caves thin out, down to none this far under the
/// valley's level.
const DEEP_END: i32 = 336;
/// One ramp is drawn each way for so many galleries. Four in ten of them come to
/// nothing ([`Job::way`]).
const RAMP_SHARE: i32 = 6;

/// How wide and how high a gallery is, and one in [`LARGE`] of them.
const GALLERY: [[i32; 2]; 2] = [[3, 6], [3, 5]];
const LARGE_GALLERY: [[i32; 2]; 2] = [[7, 9], [6, 8]];
const LARGE: i32 = 16;
/// How wide and how high a ramp is.
const RAMP: i32 = 3;
/// No passage is lower, in any rock: who jumps up a step needs three rows.
const LEAST_ROWS: i64 = 3;
/// A passage is level for so many blocks at both its ends.
const LANDING: i32 = 4;
/// So the shortest crack there can be, of half a cell, is long enough for the highest
/// ramp: no step of it is more than a block.
const _: () = {
    let least = (STOREY + 2 * SWAY + 2 * LANDING) as i64 * BLOCK;
    let [a, b] = CELL;
    assert!(a * a + b * b >= 4 * least * least);
};

/// A room's radii along the two axes, and its height: where three or four passages
/// meet, where two do, and at a dead end.
const ROOM: [[i32; 2]; 2] = [[5, 11], [4, 9]];
const SMALL_ROOM: [[i32; 2]; 2] = [[4, 6], [4, 6]];
const CHAMBER: [[i32; 2]; 2] = [[3, 5], [3, 5]];
/// One in so many places where two passages meet has a small room, and one in so
/// many dead ends a chamber.
const SMALL_ROOMS: i32 = 4;
const CHAMBERS: i32 = 2;
/// A great hall stands in place of the room at one in so many of the places where
/// two passages or more meet.
const HALL: [[i32; 2]; 2] = [[20, 44], [14, 24]];
const HALLS: i32 = 48;
/// How much rock stays standing under a passage that climbs through one.
const BANK: i32 = 6;
/// The radius of a shaft, and one in so many of the places that can have one does.
const SHAFT: [i32; 2] = [2, 3];
const SHAFTS: i32 = 4;
/// Round a shaft's mouth lies so much floor, with so much air over it.
const RIM: i32 = 2;
const RIM_HIGH: i32 = 3;

/// No valley is asked for that lies more blocks than this from the area whose pieces
/// are asked: what a job makes ready before it starts. (Two cells along both of the
/// grid's axes are 272.)
pub const READS: i32 = 288;

/// Places on the map are in sixteenths of a block, and those in the grid in so many
/// parts of a cell.
pub(super) const BLOCK: i64 = 16;
const PARTS: i64 = 1_024;
/// Nothing is narrower than this to either side of its line. A block whose middle
/// lies so near a line is one the line passes, or next to one; so the blocks along
/// any slant hang together by their sides, and there is no step through a corner.
const LEAST_HALF: i64 = 12;

/// The number of a rock that leaves a cave as wide as it was drawn (§4.5). 0 leaves
/// a slit.
pub const WHOLE: u8 = 4;

/// A place on the map.
pub type Place = [i64; 2];

/// The middle of a column.
pub(super) fn middle(x: i32, z: i32) -> Place {
    [x, z].map(|v| i64::from(v) * BLOCK + BLOCK / 2)
}

/// The square of the land that a place lies in.
fn square_of(at: Place) -> [i32; 2] {
    at.map(|v| v.div_euclid(i64::from(VALLEY_SQUARE) * BLOCK) as i32)
}

/// The lowest and the highest of four corners, along each axis.
fn bounds<T: Ord + Copy>([a, b, c, d]: [[T; 2]; 4]) -> [[T; 2]; 2] {
    [
        [0, 1].map(|v| a[v].min(b[v]).min(c[v]).min(d[v])),
        [0, 1].map(|v| a[v].max(b[v]).max(c[v]).max(d[v])),
    ]
}

/// The square of the distance between two places.
pub(super) fn apart2(a: Place, b: Place) -> i64 {
    let [x, z] = [b[0] - a[0], b[1] - a[1]];
    x * x + z * z
}

/// The floor's row on a storey.
fn floor_of(storey: i32) -> i32 {
    STOREY_BASE + STOREY * storey
}

/// One of `0..of`, each as likely, from a sixteen-bit field of a hash: 0 to 3.
pub(super) fn one_of(h: u64, field: u32, of: i64) -> i64 {
    ((h >> (16 * field) & 0xffff) as i64 * of) >> 16
}

/// Whether a draw of one in `of` hits.
fn hits(h: u64, field: u32, of: i32) -> bool {
    one_of(h, field, of.into()) == 0
}

/// A size between two, both included.
pub(super) fn between(h: u64, field: u32, [least, most]: [i32; 2]) -> i32 {
    least + one_of(h, field, i64::from(most - least + 1)) as i32
}

/// A box of blocks, both ends included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reach {
    pub min: [i32; 3],
    pub max: [i32; 3],
}

impl Reach {
    /// Every block whose middle lies within `by` of the places from `low` to
    /// `high`, in the rows given.
    fn round([low, high]: [Place; 2], by: i64, rows: Range<i32>) -> Self {
        let [x0, z0] = low.map(|v| (v - by).div_euclid(BLOCK) as i32);
        let [x1, z1] = high.map(|v| (v + by).div_euclid(BLOCK) as i32);
        Self {
            min: [x0, rows.start, z0],
            max: [x1, rows.end - 1, z1],
        }
    }

    fn holds(&self, block: [i32; 3]) -> bool {
        (0..3).all(|a| self.min[a] <= block[a] && block[a] <= self.max[a])
    }

    /// How many columns it has, and the number of one of them.
    fn columns(&self) -> usize {
        let [wide, high, deep] = [0, 1, 2].map(|a| self.max[a] - self.min[a] + 1);
        assert!(high <= 64, "a column's rows are bits of a word");
        (wide * deep) as usize
    }

    fn column(&self, x: i32, z: i32) -> usize {
        let wide = self.max[0] - self.min[0] + 1;
        ((z - self.min[2]) * wide + x - self.min[0]) as usize
    }

    fn meets(&self, other: &Reach) -> bool {
        (0..3).all(|a| self.min[a] <= other.max[a] && other.min[a] <= self.max[a])
    }
}

/// A crack on the map: three straight stretches from one node to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub points: [Place; 4],
    /// How far along the line each of them lies.
    along: [i64; 4],
}

impl Line {
    fn new(points: [Place; 4]) -> Self {
        let mut along = [0; 4];
        for k in 0..3 {
            along[k + 1] = along[k] + apart2(points[k], points[k + 1]).isqrt();
        }
        Self { points, along }
    }

    /// How long it is.
    pub fn length(&self) -> i64 {
        self.along[3]
    }

    /// The place so far along it, in sixteenths of a block from its first node.
    pub fn at(&self, along: i64) -> Place {
        let k = (0..2).find(|&k| along <= self.along[k + 1]).unwrap_or(2);
        let (from, to) = (self.points[k], self.points[k + 1]);
        let stretch = self.along[k + 1] - self.along[k];
        let part = (along - self.along[k]).clamp(0, stretch);
        [0, 1].map(|a| from[a] + (to[a] - from[a]) * part / stretch)
    }

    /// The nearest place of the line to another: the square of how far off it lies,
    /// and how far along the line.
    fn nearest(&self, to: Place) -> (i64, i64) {
        let mut best = (i64::MAX, 0);
        for k in 0..3 {
            let (from, till) = (self.points[k], self.points[k + 1]);
            let [rx, rz] = [till[0] - from[0], till[1] - from[1]];
            let [x, z] = [to[0] - from[0], to[1] - from[1]];
            let whole = rx * rx + rz * rz;
            let part = (rx * x + rz * z).clamp(0, whole);
            let off2 = if part == 0 {
                x * x + z * z
            } else if part == whole {
                apart2(till, to)
            } else {
                let across = rx * z - rz * x;
                across * across / whole
            };
            if off2 < best.0 {
                let stretch = self.along[k + 1] - self.along[k];
                best = (off2, self.along[k] + stretch * part / whole);
            }
        }
        best
    }
}

/// One thing that cracks have become.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// A passage along a whole crack, from the floor at its one end to that at the
    /// other: a gallery, which stays on its storey, or a ramp to the storey under it
    /// ([`is_ramp`](Piece::is_ramp)). `shut` says at which end of a gallery nothing
    /// goes on: there it narrows to a slit.
    Passage {
        line: Line,
        floors: [i32; 2],
        wide: i32,
        high: i32,
        shut: [bool; 2],
    },
    /// Half an ellipsoid on the floor round a node.
    Room {
        at: Place,
        floor: i32,
        radii: [i32; 2],
        high: i32,
    },
    /// A well at a node, from the first of these floors to the one under it, and
    /// round its mouth a rim to walk on.
    Shaft {
        at: Place,
        floors: [i32; 2],
        radius: i32,
    },
}

/// How many of a passage's `rows` stand open so far off its line: all of them near
/// it and fewer to the sides, so that the roof is an arch over a level floor.
/// `shape` is the passage's width and height as drawn, and `left` the share of the
/// width there is here.
fn arch(off2: i64, [wide, high]: [i32; 2], rows: i64, left: [i64; 2]) -> i32 {
    let is_open = |row: &i64| {
        let quarters = if 2 * row < i64::from(high) {
            4
        } else if row + 1 < i64::from(high) {
            3
        } else {
            2
        };
        let half = i64::from(wide) * BLOCK / 2 * quarters * left[0] / (4 * left[1]);
        let half = half.max(LEAST_HALF);
        off2 <= half * half
    };
    (0..rows).take_while(is_open).count() as i32
}

impl Piece {
    /// The same passage with these of its ends shut.
    fn shut_ends(&mut self, ends: [bool; 2]) {
        if let Piece::Passage { shut, .. } = self {
            *shut = ends;
        }
    }

    /// Whether it is a passage from one storey to another.
    pub fn is_ramp(&self) -> bool {
        matches!(*self, Piece::Passage { floors: [a, b], .. } if (a - b).abs() > STOREY / 2)
    }

    /// The rows of a column that the piece takes out of rock with this number
    /// ([`WHOLE`] to 0, §4.5). None in a column it does not reach.
    ///
    /// The sizes shrink with the number, but never so far that nobody gets through:
    /// a passage keeps a slit of its least width and three rows, and a shaft all of
    /// it.
    pub fn rows(&self, x: i32, z: i32, number: u8) -> Range<i32> {
        let [rows, _] = self.column(x, z, number);
        rows
    }

    /// Those rows, and the ones under them that stay rock whatever else is hollow
    /// there. A passage that climbs has them up to the landing at its upper end: so it
    /// comes out of a great hall at its lower end on a bank of rock, and can be walked
    /// from end to end.
    fn column(&self, x: i32, z: i32, number: u8) -> [Range<i32>; 2] {
        let (to, number) = (middle(x, z), i64::from(number));
        let whole = i64::from(WHOLE);
        match *self {
            Piece::Passage {
                line,
                floors: [a, b],
                wide,
                high,
                shut,
            } => {
                let (off2, along) = line.nearest(to);
                let [_, first, last, end] = line.along;
                let mut left = [number, whole];
                // The stretch before a dead end narrows evenly to its slit.
                if shut[0] && along < first {
                    left = [left[0] * along, left[1] * first];
                } else if shut[1] && along > last {
                    left = [left[0] * (end - along), left[1] * (end - last)];
                }
                let rows = (i64::from(high) * left[0] / left[1]).max(LEAST_ROWS);
                let open = arch(off2, [wide, high], rows, left);
                let floor = floor_along([a, b], along, end);
                // (A shaft's well can go down through the upper landing.)
                let from_top = if a > b { along } else { end - along };
                let foot = if open > 0 && from_top > i64::from(LANDING) * BLOCK {
                    a.min(b).max(floor - BANK)
                } else {
                    floor
                };
                [floor..floor + open, foot..floor]
            }
            Piece::Room {
                at,
                floor,
                radii,
                high,
            } => {
                let [a, b, h] = [radii[0], radii[1], high]
                    .map(|size| i64::from(size) * BLOCK * number / whole)
                    .map(|size| size * size);
                let [x, z] = [to[0] - at[0], to[1] - at[1]];
                let out = x * x * b + z * z * a;
                if out >= a * b {
                    return [floor..floor, floor..floor];
                }
                // How high the roof is over this column's middle; a row is open when
                // its own middle lies under that.
                let up = (h * (a * b - out) / (a * b)).isqrt();
                let open = ((up + BLOCK / 2) / BLOCK) as i32;
                [floor..floor + open, floor..floor]
            }
            // As wide in every rock. The rock at its rim need not be the rock of its
            // well, and the way round has to be whole beside the widest.
            Piece::Shaft {
                at,
                floors: [top, foot],
                radius,
            } => {
                let [well, rim] = [radius, radius + RIM].map(|r| i64::from(r) * BLOCK);
                let rows = match apart2(at, to) {
                    off2 if off2 <= well * well => foot..top + RIM_HIGH,
                    off2 if off2 <= rim * rim => top..top + RIM_HIGH,
                    _ => top..top,
                };
                [rows, foot..foot]
            }
        }
    }

    /// The blocks the piece can reach.
    pub fn reach(&self) -> Reach {
        match *self {
            Piece::Passage {
                line,
                floors: [a, b],
                wide,
                high,
                ..
            } => {
                let rows = a.min(b)..a.max(b) + high;
                Reach::round(bounds(line.points), half_of(wide), rows)
            }
            Piece::Room {
                at,
                floor,
                radii: [a, b],
                high,
            } => {
                let by = [a, b].map(|r| i64::from(r) * BLOCK);
                let ends = [
                    [at[0] - by[0], at[1] - by[1]],
                    [at[0] + by[0], at[1] + by[1]],
                ];
                Reach::round(ends, 0, floor..floor + high)
            }
            Piece::Shaft {
                at,
                floors: [top, foot],
                radius,
            } => {
                let by = i64::from(radius + RIM) * BLOCK;
                Reach::round([at, at], by, foot..top + RIM_HIGH)
            }
        }
    }
}

/// How far a passage's side lies from its line.
fn half_of(wide: i32) -> i64 {
    i64::from(wide) * BLOCK / 2
}

/// The floor of a passage so far along its line: that of its two ends on the
/// landings, and an even slope between them.
fn floor_along(floors: [i32; 2], along: i64, length: i64) -> i32 {
    let landing = i64::from(LANDING) * BLOCK;
    let slope = length - 2 * landing;
    let part = (along - landing).clamp(0, slope);
    let climb = i64::from(floors[1] - floors[0]);
    // To the nearest row.
    floors[0] + (2 * climb * part + slope).div_euclid(2 * slope) as i32
}

/// What an area reads of the cracks: the pieces that reach it, by cell, storey and
/// kind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cracks(Vec<(Reach, Piece)>);

impl Cracks {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// These and one more, where it reaches an area.
    pub(super) fn add(&mut self, piece: Piece, min: [i32; 3], max: [i32; 3]) {
        let reach = piece.reach();
        if reach.meets(&Reach { min, max }) {
            self.0.push((reach, piece));
        }
    }

    /// The pieces and what each can reach.
    pub fn pieces(&self) -> impl Iterator<Item = &(Reach, Piece)> {
        self.0.iter()
    }

    /// Whether the block lies in a cave **by the cracks' shape alone**: nothing here
    /// asks how much rock lies over it. `number` is that of the block's own rock,
    /// asked only of a block that a piece takes where the rock leaves it whole.
    pub fn shape(&self, x: i32, y: i32, z: i32, number: &dyn Fn() -> u8) -> bool {
        let mut hollow = false;
        for (reach, piece) in &self.0 {
            if !reach.holds([x, y, z]) {
                continue;
            }
            let [rows, held] = piece.column(x, z, WHOLE);
            if held.contains(&y) {
                return false;
            }
            // What a lower number leaves is part of what the highest does.
            hollow = hollow
                || rows.contains(&y) && {
                    let number = number();
                    number == WHOLE || piece.rows(x, z, number).contains(&y)
                };
        }
        hollow
    }

    /// **The hollow blocks of a box, all at once.** They are those of
    /// [`shape`](Self::shape), which asks its pieces for a column anew for every
    /// block of it; here a column asks each piece once.
    pub fn carve(&self, area: Reach, number: &dyn Fn([i32; 3]) -> u8) -> Carved {
        // What is hollow, and what is held as rock through it.
        let mut columns: Vec<[u64; 2]> = Vec::new();
        if !self.is_empty() {
            columns.resize(area.columns(), [0; 2]);
        }
        for (reach, piece) in &self.0 {
            let [x0, y0, z0] = [0, 1, 2].map(|a| reach.min[a].max(area.min[a]));
            let [x1, y1, z1] = [0, 1, 2].map(|a| reach.max[a].min(area.max[a]));
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let within = |rows: Range<i32>| rows.start.max(y0)..rows.end.min(y1 + 1);
                    let [rows, stays] = piece.column(x, z, WHOLE).map(within);
                    let [hollow, held] = &mut columns[area.column(x, z)];
                    for y in stays {
                        *held |= 1 << (y - area.min[1]);
                    }
                    for y in rows {
                        let number = number([x, y, z]);
                        if number == WHOLE || piece.rows(x, z, number).contains(&y) {
                            *hollow |= 1 << (y - area.min[1]);
                        }
                    }
                }
            }
        }
        let rows = columns.iter().map(|[hollow, held]| hollow & !held);
        Carved {
            area,
            rows: rows.collect(),
        }
    }
}

/// Which blocks of a box are hollow ([`Cracks::carve`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carved {
    area: Reach,
    /// The rows of each column as bits, the lowest row the first; nothing where no
    /// piece reaches the box.
    rows: Vec<u64>,
}

impl Carved {
    /// Whether a block is hollow, or `None` for one outside the box.
    pub fn holds(&self, block @ [x, y, z]: [i32; 3]) -> Option<bool> {
        self.area.holds(block).then(|| {
            let rows = self.rows.get(self.area.column(x, z));
            rows.is_some_and(|rows| rows >> (y - self.area.min[1]) & 1 == 1)
        })
    }
}

/// A crack, by the cell of the node it leaves and the axis of the grid along which it
/// runs from there, to the node of the next cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Crack {
    axis: usize,
    near: [i32; 2],
}

impl Crack {
    fn far(self) -> [i32; 2] {
        let mut cell = self.near;
        cell[self.axis] += 1;
        cell
    }

    /// The four cracks of a node, and which end of each it is: 0 the near one.
    fn of(node: [i32; 2]) -> [(Crack, usize); 4] {
        let crack = |axis, near| Crack { axis, near };
        [
            (crack(0, node), 0),
            (crack(1, node), 0),
            (crack(0, [node[0] - 1, node[1]]), 1),
            (crack(1, [node[0], node[1] - 1]), 1),
        ]
    }
}

/// What has become of a crack on one storey.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Shut,
    Gallery,
    /// Down to the storey below, which it reaches at this end of the crack.
    Ramp(usize),
}

/// The cracks of one world, and what is drawn on them: a function of the seed and
/// the place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Network {
    seed: u64,
    plan: Plan,
}

/// What the pictures of `docs/CAVES.md` §11 compare. A world has the
/// [`CHOSEN`](Plan::CHOSEN) one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// [`CELL`].
    pub cell: Place,
    /// [`GALLERY_CHANCE`].
    pub galleries: i32,
    /// [`SWAY`].
    pub sway: i32,
}

impl Plan {
    pub const CHOSEN: Self = Self {
        cell: CELL,
        galleries: GALLERY_CHANCE,
        sway: SWAY,
    };
}

impl Network {
    /// The network of a world. `seed` is that of its maps
    /// ([`maps_seed`](super::maps_seed)): the salts of these draws stand in one list
    /// with those of the maps, so that no two streams are the same.
    pub fn new(seed: u64) -> Self {
        Self::with(seed, Plan::CHOSEN)
    }

    pub fn with(seed: u64, plan: Plan) -> Self {
        Self { seed, plan }
    }

    /// **The pieces that reach the blocks from `min` to `max`** (both included).
    /// `valley` gives the valley's level of a square, by the square's number
    /// ([`Maps::valley_level`](super::map::maps::Maps::valley_level)).
    ///
    /// A crack keeps to the cells of its two nodes, a room to its node's own cell
    /// and a great hall to that and the eight round it
    /// (`no_piece_leaves_the_cells_round_its_nodes`). So these are the nodes of the
    /// cells the area touches and of the cells beside those. (A piece whose box meets
    /// the area while no block of it does may be left out.) Deep down and high up
    /// only the valley's level is read.
    pub fn over(&self, valley: &dyn Fn([i32; 2]) -> i32, min: [i32; 3], max: [i32; 3]) -> Cracks {
        let area = Reach { min, max };
        // The cells that hold the middle of one of the area's columns.
        let corners = [
            [min[0], min[2]],
            [min[0], max[2]],
            [max[0], min[2]],
            [max[0], max[2]],
        ];
        let [low, high] = bounds(corners.map(|[x, z]| self.cell_of(middle(x, z))));
        let job = Job::new(self, valley, low, high);
        let storeys = job.storeys([min[1], max[1]]);
        let mut found = Vec::new();
        if storeys.is_empty() {
            return Cracks(found);
        }
        let touches = |cell: [i32; 2]| (0..2).all(|a| low[a] <= cell[a] && cell[a] <= high[a]);
        for j in low[1] - 1..=high[1] + 1 {
            for i in low[0] - 1..=high[0] + 1 {
                let node = [i, j];
                let at = self.node(node);
                let rows = min[1]..max[1] + 1;
                let [has_room, has_hall] = [ROOM, HALL].map(|[radii, _]| {
                    let by = i64::from(radii[1]) * BLOCK;
                    Reach::round([at, at], by, rows.clone()).meets(&area)
                });
                let lines = [0, 1].map(|axis| {
                    let crack = Crack { axis, near: node };
                    let points =
                        (touches(node) || touches(crack.far())).then(|| self.points(crack))?;
                    let widest = half_of(LARGE_GALLERY[0][1]);
                    let reach = Reach::round(bounds(points), widest, rows.clone());
                    reach.meets(&area).then(|| (crack, Line::new(points)))
                });
                for storey in storeys.clone() {
                    for (crack, line) in lines.into_iter().flatten() {
                        let Some(mut piece) = job.passage(crack, line, storey) else {
                            continue;
                        };
                        let reach = piece.reach();
                        if !reach.meets(&area) {
                            continue;
                        }
                        if !piece.is_ramp() {
                            let ends = [node, crack.far()];
                            piece.shut_ends(ends.map(|end| job.is_shut(end, storey)));
                        }
                        found.push((reach, piece));
                    }
                    if has_room || has_hall && self.may_be_hall(node, storey) {
                        for piece in job.meeting(node, storey).into_iter().flatten() {
                            let reach = piece.reach();
                            if reach.meets(&area) {
                                found.push((reach, piece));
                            }
                        }
                    }
                }
            }
        }
        Cracks(found)
    }

    /// Of 256 cracks on a storey whose floor lies `over` blocks over the valley's
    /// level, how many have a gallery (§4.3).
    fn chance(&self, over: i32) -> i32 {
        if over > MAIN_ABOVE || over <= -DEEP_END {
            return 0;
        }
        self.plan.galleries * (DEEP_END + over.min(-MAIN_BELOW)) / (DEEP_END - MAIN_BELOW)
    }

    /// The place so many cells along the grid's two axes, in [`PARTS`] of a cell.
    fn place(&self, [i, j]: [i64; 2]) -> Place {
        let [a, b] = self.plan.cell;
        [i * a - j * b, i * b + j * a].map(|v| v.div_euclid(PARTS))
    }

    /// The cell a place lies in.
    fn cell_of(&self, [x, z]: Place) -> [i32; 2] {
        let [a, b] = self.plan.cell;
        [x * a + z * b, z * a - x * b].map(|v| v.div_euclid(a * a + b * b) as i32)
    }

    /// The node of a cell: the cell's middle, moved by up to a quarter of a cell
    /// along each axis.
    pub(super) fn node(&self, [i, j]: [i32; 2]) -> Place {
        let h = hash(self.seed.wrapping_add(CRACK_NODE), i.into(), j.into());
        let at = |v: i32, field| i64::from(v) * PARTS + PARTS / 4 + one_of(h, field, PARTS / 2 + 1);
        self.place([at(i, 0), at(j, 1)])
    }

    /// The points of a crack's line: its two nodes, and the places a third and two
    /// thirds of the way, each moved across by up to an eighth of a cell.
    fn points(&self, crack: Crack) -> [Place; 4] {
        let [i, j] = crack.near.map(i64::from);
        let h = hash(self.seed.wrapping_add(CRACK_BEND[crack.axis]), i, j);
        let (from, to) = (self.node(crack.near), self.node(crack.far()));
        let third = |k: i64| {
            let mut across = [0; 2];
            across[1 - crack.axis] = one_of(h, k as u32, PARTS / 4 + 1) - PARTS / 8;
            let moved = self.place(across);
            [0, 1].map(|a| (from[a] * (3 - k) + to[a] * k).div_euclid(3) + moved[a])
        };
        [from, third(1), third(2), to]
    }

    /// The hash that says what a crack is on a storey, and how large.
    fn open(&self, crack: Crack, storey: i32) -> u64 {
        let [i, j] = crack.near.map(i64::from);
        let salt = self.seed.wrapping_add(CRACK_OPEN[crack.axis]);
        hash3(salt, i, storey.into(), j)
    }

    /// The hash that says what stands at a node on a storey.
    fn meet(&self, [i, j]: [i32; 2], storey: i32) -> u64 {
        let salt = self.seed.wrapping_add(CRACK_MEET);
        hash3(salt, i.into(), storey.into(), j.into())
    }

    /// The floor's row at a node on a storey ([`SWAY`]).
    fn floor(&self, [i, j]: [i32; 2], storey: i32) -> i32 {
        let salt = self.seed.wrapping_add(CRACK_FLOOR);
        let h = hash3(salt, i.into(), storey.into(), j.into());
        let sway = self.plan.sway;
        floor_of(storey) + between(h, 0, [-sway, sway])
    }

    /// Whether the node has a great hall on the storey if enough passages meet there.
    fn may_be_hall(&self, node: [i32; 2], storey: i32) -> bool {
        hits(self.meet(node, storey), 0, HALLS)
    }

    /// The nodes within `by` blocks of an area of the land, and where they lie.
    pub(super) fn nodes_near(
        &self,
        min: [i32; 2],
        max: [i32; 2],
        by: i32,
    ) -> Vec<([i32; 2], Place)> {
        let ([x0, z0], [x1, z1]) = (min.map(|v| v - by), max.map(|v| v + by));
        let corners = [[x0, z0], [x0, z1], [x1, z0], [x1, z1]];
        let [low, high] = bounds(corners.map(|[x, z]| self.cell_of(middle(x, z))));
        let area = Reach {
            min: [x0, 0, z0],
            max: [x1, 0, z1],
        };
        let cells = (low[1]..=high[1]).flat_map(|j| (low[0]..=high[0]).map(move |i| [i, j]));
        let nodes = cells.map(|cell| (cell, self.node(cell)));
        let is_near = |(_, at): &([i32; 2], Place)| {
            let [x, z] = at.map(|v| v.div_euclid(BLOCK) as i32);
            area.holds([x, 0, z])
        };
        nodes.filter(is_near).collect()
    }

    /// The numbers of a node for what the land over it does: one for each `k`.
    pub(super) fn sinking(&self, [i, j]: [i32; 2], k: i64) -> u64 {
        let salt = self.seed.wrapping_add(CRACK_SINK);
        hash3(salt, i.into(), k, j.into())
    }

    /// **The passages that lead away from a node** for who comes in there from above:
    /// the row of its floor, if one of its storeys has it in `rows`, and those of that
    /// storey. None at a node with a great hall, or with a shaft down or up: a way in is
    /// no place for a well.
    pub(super) fn ways_in(
        &self,
        valley: &dyn Fn([i32; 2]) -> i32,
        node: [i32; 2],
        rows: Range<i32>,
    ) -> Option<(i32, Vec<WayOn>)> {
        let from = (rows.start - SWAY - STOREY_BASE).div_euclid(STOREY);
        let to = (rows.end + SWAY - STOREY_BASE).div_euclid(STOREY);
        let is_there = |&storey: &i32| rows.contains(&self.floor(node, storey));
        let storey = (from..=to).find(is_there)?;
        let job = Job::new(self, valley, node, node);
        let is_well = |storey| job.meeting(node, storey)[1].is_some();
        if is_well(storey) || is_well(storey + 1) || self.may_be_hall(node, storey) {
            return None;
        }
        let ways = job.ways(node, storey);
        (!ways.is_empty()).then(|| (self.floor(node, storey), ways))
    }

    /// The passages that lead on from the end of one, but for itself.
    pub(super) fn ways_on(&self, valley: &dyn Fn([i32; 2]) -> i32, way: &WayOn) -> Vec<WayOn> {
        let (node, storey) = way.end;
        let mut ways = Job::new(self, valley, node, node).ways(node, storey);
        ways.retain(|on| on.crack != way.crack);
        ways
    }
}

/// A passage as it leads away from one of its nodes ([`Network::ways_in`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WayOn {
    crack: Crack,
    /// Its line from the node on.
    pub(super) line: Line,
    /// Its floor there and at the other end.
    pub(super) floors: [i32; 2],
    /// The node where it ends, and the storey.
    end: ([i32; 2], i32),
}

/// One question to the network, with the valleys' levels it reads.
struct Job<'a> {
    net: &'a Network,
    /// The first and the last square whose level is here, and the levels, row by
    /// row.
    first: [i32; 2],
    last: [i32; 2],
    levels: Vec<i32>,
}

impl<'a> Job<'a> {
    /// What the cells from `low` to `high` and those beside them ask.
    fn new(
        net: &'a Network,
        valley: &dyn Fn([i32; 2]) -> i32,
        low: [i32; 2],
        high: [i32; 2],
    ) -> Self {
        // From the crack that comes to a node beside them from outside, up to the
        // one that leaves on the other side.
        let [i0, j0] = low.map(|cell| i64::from(cell - 1) * PARTS);
        let [i1, j1] = high.map(|cell| i64::from(cell + 2) * PARTS);
        let corners = [[i0, j0], [i0, j1], [i1, j0], [i1, j1]];
        let [first, last] = bounds(corners.map(|at| square_of(net.place(at))));
        let mut levels = Vec::new();
        for z in first[1]..=last[1] {
            levels.extend((first[0]..=last[0]).map(|x| valley([x, z])));
        }
        Self {
            net,
            first,
            last,
            levels,
        }
    }

    /// The valley's level at a place, by its square.
    fn level(&self, at: Place) -> i32 {
        let square = square_of(at);
        let [x, z] = [0, 1].map(|a| square[a] - self.first[a]);
        self.levels[(z * (self.last[0] - self.first[0] + 1) + x) as usize]
    }

    /// The storeys that can have a piece in these rows.
    fn storeys(&self, [low, high]: [i32; 2]) -> Range<i32> {
        // The first storey whose floor lies at a height or over it, and the last one
        // whose floor lies there or under it.
        let from = |y: i32| (y - STOREY_BASE + STOREY - 1).div_euclid(STOREY);
        let to = |y: i32| (y - STOREY_BASE).div_euclid(STOREY);
        let least = self.levels.iter().fold(i32::MAX, |a, &b| a.min(b));
        let most = self.levels.iter().fold(i32::MIN, |a, &b| a.max(b));
        // A piece reaches from the lowest floor on the storey under its own up to the
        // roof of a hall on the highest.
        let sway = self.net.plan.sway;
        let first = from(low - (HALL[1][1] - 1) - sway).max(from(least - DEEP_END + 1));
        let last = to(high + STOREY + sway).min(to(most + MAIN_ABOVE));
        first..last + 1
    }

    /// Of 256 cracks like this one on a storey, how many have a gallery: by the
    /// valley's level between the middles of the crack's two cells.
    fn chance(&self, crack: Crack, storey: i32) -> i32 {
        let far = crack.far();
        let between = [0, 1].map(|a| i64::from(crack.near[a] + far[a] + 1) * PARTS / 2);
        let level = self.level(self.net.place(between));
        self.net.chance(floor_of(storey) - level)
    }

    /// What the draw of a crack says on a storey.
    fn drawn(&self, crack: Crack, storey: i32) -> Way {
        let chance = self.chance(crack, storey);
        let ramps = chance / RAMP_SHARE;
        let draw = one_of(self.net.open(crack, storey), 0, 256) as i32;
        match draw - chance {
            ..0 => Way::Gallery,
            v if v < ramps => Way::Ramp(1),
            v if v < 2 * ramps => Way::Ramp(0),
            _ => Way::Shut,
        }
    }

    /// **What a crack is on a storey.** A ramp that is drawn is only there where the
    /// storey under it has caves and this crack is shut on it: a gallery along the
    /// same line would take the ramp's floor away.
    fn way(&self, crack: Crack, storey: i32) -> Way {
        let way = self.drawn(crack, storey);
        if !matches!(way, Way::Ramp(_)) {
            return way;
        }
        let is_free =
            self.chance(crack, storey - 1) > 0 && self.drawn(crack, storey - 1) == Way::Shut;
        if is_free {
            way
        } else {
            Way::Shut
        }
    }

    /// The piece a crack is on a storey. Whether a gallery's ends are shut is not in
    /// it yet.
    fn passage(&self, crack: Crack, line: Line, storey: i32) -> Option<Piece> {
        let mut storeys = [storey; 2];
        let [wide, high] = match self.way(crack, storey) {
            Way::Shut => return None,
            Way::Ramp(foot) => {
                storeys[foot] -= 1;
                [RAMP; 2]
            }
            Way::Gallery => {
                let h = self.net.open(crack, storey);
                let [wide, high] = if hits(h, 1, LARGE) {
                    LARGE_GALLERY
                } else {
                    GALLERY
                };
                [between(h, 2, wide), between(h, 3, high)]
            }
        };
        let ends = [crack.near, crack.far()];
        Some(Piece::Passage {
            line,
            floors: [0, 1].map(|end| self.net.floor(ends[end], storeys[end])),
            wide,
            high,
            shut: [false; 2],
        })
    }

    /// How many passages end at a node on a storey: its galleries, the ramps that go
    /// down from it, and those that come down to it.
    fn ends(&self, node: [i32; 2], storey: i32) -> usize {
        let is_end = |(crack, end): (Crack, usize)| {
            match self.way(crack, storey) {
                Way::Gallery => return true,
                Way::Ramp(foot) if foot != end => return true,
                _ => {}
            }
            self.way(crack, storey + 1) == Way::Ramp(end)
        };
        Crack::of(node).into_iter().filter(|&c| is_end(c)).count()
    }

    /// Those passages ([`ends`](Self::ends)), as they lead away from the node.
    fn ways(&self, node: [i32; 2], storey: i32) -> Vec<WayOn> {
        let way_on = |(crack, end): (Crack, usize)| {
            let to = match self.way(crack, storey) {
                Way::Gallery => storey,
                Way::Ramp(foot) if foot != end => storey - 1,
                _ if self.way(crack, storey + 1) == Way::Ramp(end) => storey + 1,
                _ => return None,
            };
            let far = [crack.far(), crack.near][end];
            let mut points = self.net.points(crack);
            if end == 1 {
                points.reverse();
            }
            Some(WayOn {
                crack,
                line: Line::new(points),
                floors: [self.net.floor(node, storey), self.net.floor(far, to)],
                end: (far, to),
            })
        };
        Crack::of(node).into_iter().filter_map(way_on).collect()
    }

    /// What stands where passages end at a node: a room, and a shaft to the storey
    /// below.
    fn meeting(&self, node: [i32; 2], storey: i32) -> [Option<Piece>; 2] {
        let ends = self.ends(node, storey);
        if ends == 0 {
            return [None; 2];
        }
        let h = self.net.meet(node, storey);
        let size = match ends {
            1 => hits(h, 1, CHAMBERS).then_some(CHAMBER),
            _ if hits(h, 0, HALLS) => Some(HALL),
            2 => hits(h, 1, SMALL_ROOMS).then_some(SMALL_ROOM),
            _ => Some(ROOM),
        };
        let (at, floor) = (self.net.node(node), self.net.floor(node, storey));
        let room = size.map(|[radii, high]| {
            let [i, j] = node.map(i64::from);
            let h = hash3(self.net.seed.wrapping_add(CRACK_ROOM), i, storey.into(), j);
            Piece::Room {
                at,
                floor,
                radii: [between(h, 0, radii), between(h, 1, radii)],
                high: between(h, 2, high),
            }
        });
        let has_shaft = hits(h, 2, SHAFTS) && self.ends(node, storey - 1) > 0;
        let shaft = has_shaft.then(|| Piece::Shaft {
            at,
            floors: [floor, self.net.floor(node, storey - 1)],
            radius: between(h, 3, SHAFT),
        });
        [room, shaft]
    }

    /// The passages that lead away from a node on a storey ([`Network::ways_on`]).
    fn ways_on(&self, node: [i32; 2], storey: i32) -> Vec<WayOn> {
        let is_well = |storey| self.meeting(node, storey)[1].is_some();
        if is_well(storey) || is_well(storey + 1) || self.net.may_be_hall(node, storey) {
            return Vec::new();
        }
        let way_on = |(crack, end): (Crack, usize)| {
            let foot = match self.way(crack, storey) {
                Way::Gallery => storey,
                Way::Ramp(foot) if foot != end => storey - 1,
                _ => return None,
            };
            let far = [crack.far(), crack.near][end];
            let mut points = self.net.points(crack);
            if end == 1 {
                points.reverse();
            }
            Some(WayOn {
                points,
                floors: [self.net.floor(node, storey), self.net.floor(far, foot)],
                goes_on: self.ends(far, foot) > 1,
            })
        };
        Crack::of(node).into_iter().filter_map(way_on).collect()
    }

    /// Whether a passage comes to nothing at a node: no other ends there, and there
    /// is neither a room nor a shaft.
    fn is_shut(&self, node: [i32; 2], storey: i32) -> bool {
        self.ends(node, storey) == 1 && self.meeting(node, storey) == [None; 2]
    }
}
