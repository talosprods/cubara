//! **Sinkholes**: where the roof of a cave gave way and the land over it sank
//! (`docs/CAVES.md` §4.6).
//!
//! The land itself lies lower there, with its grass on it: a gully along the crack, that
//! a person walks down between walls of rock that grow higher and closer, to one more
//! wall across it with the cave open in its foot. No hole is cut. So whatever reads the
//! ground of a column reads a sinkhole, at every level of detail, and the cave opens in
//! that wall by the rule by which it opens in a canyon's.
//!
//! **Few, and only where the land is fit for one**: dry, the land's own, not too
//! steep, and over a cave that leads somewhere. Elsewhere the land is left whole.
//!
//! All of it is in integers, as the cracks are: places in sixteenths of a block, and
//! shares and directions in parts of [`UNIT`]. Every size here is PROVISIONAL.

use std::cell::OnceCell;
use std::sync::Arc;

use super::cracks::{
    apart2, between, middle, one_of, Cracks, Line, Network, Piece, Place, WayOn, BLOCK,
};
use super::map::hashing::hash3;
use super::*;
use crate::keep::Keep;

#[cfg(test)]
mod tests;

/// One, in shares and in directions.
const UNIT: i64 = 1_024;

/// How many blocks the land over the mouth has sunk: the least and the most.
const DEPTH: [i32; 2] = [11, 18];
/// How high the land may stand over the floor at the end of the slope, and at the
/// wall. On a hillside it may lie lower than the floor there: the gully runs out open.
const SLOPE_END: [i32; 2] = [-8, 17];
const WALL: [i32; 2] = [14, 24];
/// The land on one side of the slope may stand so much higher than on the other, and on
/// either side so much higher than over the cave: on a hillside that falls to one side a
/// sinkhole is a scar and no hollow, and in a saddle the cave lies in its lowest wall.
const TILT: i32 = 4;
/// How high it stands on either side at the least.
const SIDE: i32 = 5;
/// Nowhere in a sinkhole has the land sunk by more than this.
const DEEPEST: i32 = DISTANT_CAVE_DEPTH;

/// From the middle of the floor to its side, sixteenths of a block; so many blocks of it
/// lie level before the wall.
const FLOOR: [i32; 2] = [56, 76];
const LEVEL: i64 = 6 * BLOCK;
/// How far the slope runs for each block that it climbs, in sixteenths, and the
/// shortest and the longest it is. Two to three times as long as wide: a crack in the
/// land, and no pit.
const SLOPE: i64 = 40;
const SLOPE_RUN: [i64; 2] = [20 * BLOCK, 40 * BLOCK];
/// From this share of the slope on it is blended into the land.
const BLENDS: i64 = 6 * UNIT / 10;
/// How far the rim stands back from the foot of a wall, sixteenths: of the one across, of
/// those at the sides beside the mouth, and of the sides at the end of the slope.
const WALL_RUN: [i32; 2] = [20, 40];
const SIDE_RUN: [i32; 2] = [32, 56];
const WIDE_RUN: [i32; 2] = [80, 112];
/// How far the gully's line has bent to one side at the end of its slope, sixteenths, and
/// how much farther on the wall across stands for each block to the side: a crack is
/// never straight, and nothing stands square to it.
const BEND: i64 = 7 * BLOCK;
const SKEW: i64 = 460;
/// By how much the rock stands out or back, and how far apart that is drawn.
const CRAG: i64 = BLOCK;
const CRAGS: i64 = 9 * BLOCK / 2;
/// Rock goes by the middle of a cell of so many blocks each way: neighbours stand as high.
const ROCK: i32 = 3;
/// The walls stand in ledges so high.
const LEDGE: [i32; 2] = [3, 5];
/// The slope is even but for this share of it at either end, where it rounds off into
/// the land and into the floor.
const ROUNDED: i64 = UNIT / 4;
/// Land that climbs so much on a block is too steep for grass, and bare rock.
const STEEP: i64 = 3 * UNIT / 2;
/// The slope lies across from the passage that leads on, so that who comes down looks
/// in, or it is turned from there by 30 degrees where the land lies better so by as many
/// blocks: the cosine and the sine of each.
const TURNS: [([i64; 2], i32); 3] = [([UNIT, 0], 0), ([887, 512], 4), ([887, -512], 4)];

/// The mouth of the cave is as wide as the floor and so high. It begins so far before the
/// wall, and from some way in it narrows into the passage that leads on.
const MOUTH_HIGH: [i32; 2] = [6, 8];
const MOUTH: [i64; 3] = [2 * BLOCK, 4 * BLOCK, 16 * BLOCK];
/// So much land lies at the least over the floor of the passage that leads on, all
/// along it: the roof, and three rows to walk through under it.
const OVER_PASSAGE: i32 = 11;
/// At how many places of a passage that is asked, one every ten blocks or so.
const LOOKS: i64 = 12;
/// No passage ends farther from its node than this, blocks: a cell and a half along
/// the grid and half a cell across it are 152. And no node beside another lies farther
/// from it than this: a cell and a half along both.
const PASSAGE: i32 = 160;
const BESIDE: i32 = 205;
/// How far from a job a sinkhole's node can lie that it asks for: a block or a column that
/// it asks alone has those of the whole box or square it lies in worked out.
const ASKS: i32 = REACH + LONE_SQUARE;
const _: () = assert!(LONE_SQUARE >= caves::LONE_BOX[0] && LONE_SQUARE >= caves::LONE_BOX[2]);
/// And how far the land lies that decides those: a node that is fit for one asks those
/// beside it, and the end of a second passage is the farthest a node looks.
const DECIDES: i32 = ASKS + BESIDE + 2 * PASSAGE;

/// How far a sinkhole reaches from its node, blocks.
pub(super) const REACH: i32 = 64;
/// The farthest that its sides lie from its line.
const WIDEST: i64 = (FLOOR[1] + WIDE_RUN[1]) as i64 + CRAG;
const _: () = {
    let long = LEVEL + SLOPE_RUN[1] + CRAG + WIDEST * SKEW / UNIT;
    let (wide, reach) = (WIDEST + BEND, REACH as i64 * BLOCK);
    assert!(long * long + wide * wide < reach * reach);
};

/// The square of the land whose sinkholes are kept for a column asked alone, how many
/// of those squares are kept, and how many nodes' sinkholes. *Chosen*: speeds.
const LONE_SQUARE: i32 = 64;
const LONE_SQUARES: usize = 64;
const NODES: usize = 4_096;

/// One sinkhole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sinkhole {
    /// The foot of the wall, where the cave begins: a node of the cracks.
    pub mouth: Place,
    /// The row of the cave's floor there: the lowest row of air.
    pub floor: i32,
    /// Which way the slope climbs from there, in parts of [`UNIT`], and which way the
    /// passage leads on.
    pub up: [i64; 2],
    into: [i64; 2],
    shape: Shape,
}

/// What a sinkhole is like, whichever way it lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    /// From the middle of the floor to its side.
    floor: i64,
    /// How far the slope runs, from the end of the level floor to its own, and how high
    /// the land stands there over the floor.
    slope: i64,
    end: i64,
    /// How far the rim stands back: across, at the sides by the mouth, and at the sides
    /// by the end of the slope.
    wall: i64,
    sides: i64,
    wide: i64,
    /// How far its line bends, and how slanted the wall across stands.
    bend: i64,
    skew: i64,
    /// What the rock's going in and out is drawn from.
    crags: u64,
    /// How high its ledges are, and the row over the floor of the first of them.
    ledges: [i64; 2],
    /// How high the mouth of the cave is.
    high: i32,
}

impl Shape {
    /// As the numbers of a node have it. How long its slope is, the land says
    /// ([`WorldGen::lies_for`]).
    fn of(net: &Network, node: [i32; 2]) -> Self {
        let [sizes, turns, more, crags] = [1, 2, 3, 4].map(|k| net.sinking(node, k));
        let size = |field, range| i64::from(between(sizes, field, range));
        let either = |field, most: i64| one_of(turns, field, 2 * most + 1) - most;
        let ledge = i64::from(between(more, 0, LEDGE));
        Self {
            floor: size(0, FLOOR),
            slope: 0,
            end: 0,
            wall: size(1, WALL_RUN),
            sides: size(2, SIDE_RUN),
            wide: size(3, WIDE_RUN),
            bend: either(0, BEND),
            skew: either(1, SKEW),
            crags,
            ledges: [ledge, one_of(more, 1, ledge)],
            high: between(more, 2, MOUTH_HIGH),
        }
    }

    /// The share of the slope that lies under a place so far up it.
    fn up(&self, along: i64) -> i64 {
        (along * UNIT / self.slope.max(1)).clamp(0, UNIT)
    }

    /// How far its line has bent to one side there.
    fn bent(&self, along: i64) -> i64 {
        let up = self.up(along);
        self.bend * up / UNIT * up / UNIT
    }

    /// The row over the floor of the ledge that a wall has at a height, both in parts of
    /// [`UNIT`]: the nearest.
    fn ledge(&self, height: i64) -> i64 {
        let [high, first] = self.ledges.map(|rows| rows * UNIT);
        ((height - first + high / 2).div_euclid(high) * high + first).max(0)
    }
}

/// How far the rock stands out at a place, from `-CRAG` to [`CRAG`]: a number for every
/// corner of a square of [`CRAGS`], and an even way from each to the next.
fn crag(number: u64, which: i64, at: Place) -> i64 {
    let corner = at.map(|v| v.div_euclid(CRAGS));
    let [across, down] = at.map(|v| {
        let part = v.rem_euclid(CRAGS) * UNIT / CRAGS;
        part * part / UNIT * (3 * UNIT - 2 * part) / UNIT
    });
    let drawn = |i, j| {
        let h = hash3(number, corner[0] + i, which, corner[1] + j);
        one_of(h, 0, 2 * CRAG + 1) - CRAG
    };
    let row = |j| drawn(0, j) * (UNIT - across) + drawn(1, j) * across;
    (row(0) * (UNIT - down) + row(1) * down) / (UNIT * UNIT)
}

/// The middle of the cell of rock that a column belongs to: cells of [`ROCK`] blocks each
/// way, every row of them moved along by a draw of its own.
fn rock_cell(number: u64, [x, z]: [i32; 2]) -> Place {
    let row = z.div_euclid(ROCK);
    let moved = one_of(hash3(number, row.into(), 3, 0), 0, ROCK.into()) as i32;
    let first = [(x + moved).div_euclid(ROCK) * ROCK - moved, row * ROCK];
    first.map(|v| (i64::from(2 * v + ROCK) * BLOCK) / 2)
}

impl Sinkhole {
    /// The place so far from the mouth up the slope, along its line, and so far to its
    /// side.
    pub fn place(&self, along: i64, aside: i64) -> Place {
        let ([x, z], [a, b]) = (self.mouth, self.up);
        let aside = aside + self.shape.bent(along);
        [
            x + (a * along - b * aside) / UNIT,
            z + (b * along + a * aside) / UNIT,
        ]
    }

    /// Where a place lies in it: how far up its line, and how far to the side.
    fn lies(&self, at: Place) -> [i64; 2] {
        let ([x, z], [a, b]) = (self.mouth, self.up);
        let [x, z] = [at[0] - x, at[1] - z];
        let along = (x * a + z * b) / UNIT;
        [along, (z * a - x * b) / UNIT - self.shape.bent(along)]
    }

    /// How far the end of the slope lies from the mouth, along its line: some blocks
    /// more or less, as the rock goes in and out.
    pub fn slope_ends(&self) -> i64 {
        LEVEL + self.shape.slope
    }

    /// The rim on either side of the floor, some way into the land.
    fn sides(&self) -> [Place; 2] {
        let aside = self.shape.floor + self.shape.sides + 2 * BLOCK;
        [aside, -aside].map(|aside| self.place(LEVEL, aside))
    }

    /// Whether `ground`, the land of the columns round the mouth before any of it
    /// sank, is dry and the land's own where the sinkhole takes it: no water in what
    /// sinks or round it, none of it a bank that holds a lake's water back, and none of
    /// it in a canyon, whose floors wear the land's own ground too.
    fn lies_dry(
        &self,
        ground: impl Fn(i32, i32) -> Ground,
        is_in_a_canyon: impl Fn(i32, i32) -> bool,
    ) -> bool {
        let at = column_of(self.mouth);
        let (min, max) = (at.map(|v| v - REACH), at.map(|v| v + REACH));
        let columns = || (min[1]..=max[1]).flat_map(|z| (min[0]..=max[0]).map(move |x| [x, z]));
        let sunk: Vec<bool> = columns()
            .map(|[x, z]| self.left(middle(x, z)) < UNIT)
            .collect();
        let has_sunk = |x: i32, z: i32| {
            let [i, j] = [x - min[0], z - min[1]];
            sunk[(j * (max[0] - min[0] + 1) + i) as usize]
        };
        let low = self.floor - 1;
        columns().zip(&sunk).all(|([x, z], &is_sunk)| {
            // Whether what sinks ends between this column and one beside it. (It does not
            // reach the edge of these.)
            let is_edge = || {
                GROUND_DIRECTIONS.iter().any(|[dx, dz]| {
                    let [x, z] = [
                        (x + dx).clamp(min[0], max[0]),
                        (z + dz).clamp(min[1], max[1]),
                    ];
                    has_sunk(x, z) != is_sunk
                })
            };
            // Round it no water either: right beside it nowhere, and farther off a look
            // here and there. A canyon is looked for in the same places, for it comes in
            // over the edge.
            let is_looked_at = (x % 4 == 0 && z % 4 == 0) || is_edge();
            if !is_sunk && !is_looked_at {
                return true;
            }
            let own = ground(x, z);
            let is_dry = own.water.is_none() && !own.in_a_river() && own.bank.is_none();
            let is_fit = own.cover == Cover::Land && own.surface <= low + DEEPEST;
            let is_cut = || is_looked_at && is_in_a_canyon(x, z);
            is_dry && (!is_sunk || is_fit && !is_cut())
        })
    }

    /// The mouth of the cave, from before the wall to where nothing but the passage is
    /// left of it.
    fn opening(&self) -> Piece {
        let [before, neck, end] = MOUTH;
        let within = |far: i64| [0, 1].map(|a| self.mouth[a] + self.into[a] * far / UNIT);
        Piece::Passage {
            line: Line::new([self.place(before, 0), self.mouth, within(neck), within(end)]),
            floors: [self.floor; 2],
            wide: (2 * self.shape.floor / BLOCK) as i32,
            high: self.shape.high,
            shut: [false, true],
        }
    }

    /// How far a place has gone from the floor into the land, across or to a side: not at
    /// all on the floor, and all the way ([`UNIT`]) outside.
    fn left(&self, at: Place) -> i64 {
        self.lie(at)[0]
    }

    /// That, how far the place lies before the wall across, and how much of the climb of
    /// the slope lies under it.
    ///
    /// What lies along the line goes from the floor into the land, and so does what lies
    /// to its side. The one takes its share of what the other leaves. So the rows of the
    /// slope run up into the walls as those of a valley do, and no two of them are rings
    /// round one middle.
    fn lie(&self, at: Place) -> [i64; 3] {
        let shape = &self.shape;
        let [along, aside] = self.lies(at);
        if aside.abs() >= WIDEST {
            return [UNIT, along, 0];
        }
        let part = |way: i64, run: i64| (way * UNIT / run).clamp(0, UNIT);
        let run = shape.sides + (shape.wide - shape.sides) * shape.up(along) / UNIT;
        let out = aside.abs() + crag(shape.crags, 0, at);
        let side = eased(part(out - shape.floor, run));
        let before = along + aside * shape.skew / UNIT + crag(shape.crags, 1, at);
        let up = part(before - LEVEL, shape.slope);
        let ahead = if before < 0 {
            eased(part(-before, shape.wall))
        } else {
            eased(part(up - BLENDS, UNIT - BLENDS))
        };
        let left = UNIT - (UNIT - ahead) * (UNIT - side) / UNIT;
        [left, before, eased(up)]
    }

    /// How high a place stands over the floor, in parts of [`UNIT`], where the land stood
    /// so many blocks over it. The floor climbs evenly from the mouth to the land at the
    /// end of the slope, whatever the land does over it, and never over the land: on a
    /// hillside it runs out open.
    fn height(&self, at: Place, over: i64) -> i64 {
        let [left, _, climb] = self.lie(at);
        let floor = (self.shape.end * climb).min(over * UNIT);
        floor + (over * UNIT - floor) * left / UNIT
    }

    /// The land of a column whose surface block would lie at `land`: where it lies
    /// now, and what it wears. `None` for a column outside, and where the land lies no
    /// higher than the floor.
    pub(super) fn sunk(&self, x: i32, z: i32, land: i32) -> Option<(i32, Cover)> {
        let at = middle(x, z);
        let low = self.floor - 1;
        let over = i64::from(land - low);
        let [left, before, _] = self.lie(at);
        if left >= UNIT || over <= 0 {
            return None;
        }
        let is_steep = |[x, z]: Place| {
            let height = |dx: i64, dz: i64| self.height([x + dx, z + dz], over);
            // (Over two blocks.)
            let climb = [
                height(BLOCK, 0) - height(-BLOCK, 0),
                height(0, BLOCK) - height(0, -BLOCK),
            ];
            climb[0] * climb[0] + climb[1] * climb[1] >= 4 * STEEP * STEEP
        };
        // Rock stands in blocks some columns wide, and in ledges, all round at the same
        // rows: with each column at its own height a wall looks like organ pipes.
        let cell = rock_cell(self.shape.crags, [x, z]);
        let is_rock = is_steep(at) || is_steep(cell);
        let stands = if is_rock {
            self.shape.ledge(self.height(cell, over))
        } else {
            self.height(at, over)
        };
        let surface = low + ((stands + UNIT / 2) / UNIT).min(over) as i32;
        // And before the mouth the floor is the cave's, up to a ragged edge.
        let is_before = || {
            let edge = 5 * BLOCK / 2 + crag(self.shape.crags, 2, at);
            left < UNIT / 8 && before < edge
        };
        let cover = if surface < land && (is_rock || is_before()) {
            Cover::Bare
        } else {
            Cover::Land
        };
        Some((surface, cover))
    }

    /// Whether it can reach a column from `min` to `max`.
    fn reaches(&self, min: [i32; 2], max: [i32; 2]) -> bool {
        let at = column_of(self.mouth);
        (0..2).all(|a| (min[a] - REACH..=max[a] + REACH).contains(&at[a]))
    }
}

/// The sinkhole at a node, by which the land is fit for at each: `None` where `fit` does
/// not know that yet of a node that decides it.
fn sinkhole_by(
    net: &Network,
    node @ [i, j]: [i32; 2],
    fit: impl Fn([i32; 2]) -> Option<Option<Sinkhole>>,
) -> Option<Option<Sinkhole>> {
    let Some(hole) = fit(node)? else {
        return Some(None);
    };
    let number = |node| net.sinking(node, 0);
    for beside in (0..9).map(|k| [i + k % 3 - 1, j + k / 3 - 1]) {
        if number(beside) < number(node) && fit(beside)?.is_some() {
            return Some(None);
        }
    }
    Some(Some(hole))
}

/// The rows that a sinkhole's floor may have under land so high: as deep as one is, and
/// dry land, over the sea's level.
fn floors_under(land: i32) -> std::ops::Range<i32> {
    (land + 1 - DEPTH[1]).max(SEA_LEVEL + 1)..land + 2 - DEPTH[0]
}

/// A direction turned on by another.
fn times([a, b]: [i64; 2], [c, d]: [i64; 2]) -> [i64; 2] {
    [(a * c - b * d) / UNIT, (a * d + b * c) / UNIT]
}

/// An even climb from 0 to [`UNIT`], rounded off at both ends ([`ROUNDED`]).
fn eased(part: i64) -> i64 {
    let bend = |part: i64| part * part / (2 * ROUNDED);
    let even = match part {
        p if p < ROUNDED => bend(p),
        p if p > UNIT - ROUNDED => UNIT - ROUNDED - bend(UNIT - p),
        p => p - ROUNDED / 2,
    };
    even * UNIT / (UNIT - ROUNDED)
}

/// The column a place lies in.
fn column_of(at: Place) -> [i32; 2] {
    at.map(|v| v.div_euclid(BLOCK) as i32)
}

/// What the questions about the sinkholes of a world keep.
#[derive(Clone)]
pub(super) struct Sunk {
    /// The sinkhole that the land over a node is fit for, if it is for one.
    nodes: Arc<Keep<[i32; 2], Option<Sinkhole>>>,
    /// Those that reach the squares in which columns were asked alone last.
    lone: Arc<Keep<[i32; 2], Vec<Sinkhole>>>,
    /// Set on the generator of a job: its area, and those that reach it.
    job: Option<Arc<Area>>,
}

struct Area {
    min: [i32; 2],
    max: [i32; 2],
    holes: Vec<Sinkhole>,
}

impl Sunk {
    pub(super) fn new() -> Self {
        Self {
            nodes: Arc::new(Keep::new(NODES)),
            lone: Arc::new(Keep::new(LONE_SQUARES)),
            job: None,
        }
    }
}

impl WorldGen {
    /// The sinkholes that can reach the columns from `min` to `max`; none in a world
    /// without the caves along the cracks.
    pub fn sinkholes(&self, min: [i32; 2], max: [i32; 2]) -> Vec<Sinkhole> {
        let Some(cracks) = &self.cracks else {
            return Vec::new();
        };
        let nodes = cracks.net.nodes_near(min, max, REACH).into_iter();
        let holes = nodes.filter_map(|(node, _)| self.sinkhole(cracks, node));
        holes.filter(|hole| hole.reaches(min, max)).collect()
    }

    /// Whether the land of a column has sunk into a cave.
    pub fn has_sunk(&self, x: i32, z: i32) -> bool {
        self.ground_at(x, z).sunk
    }

    /// The caves of this world for a job over the columns from `min` to `max`, with
    /// the sinkholes that reach them.
    pub(super) fn cracks_with_sinkholes(&self, min: [i32; 2], max: [i32; 2]) -> Option<CrackCaves> {
        let mut cracks = self.cracks.clone()?;
        let holes = self.sinkholes(min, max);
        cracks.sunk.job = Some(Arc::new(Area { min, max, holes }));
        Some(cracks)
    }

    /// The ground of a column where the land may have sunk, `land` without that.
    pub(super) fn sunk(&self, cracks: &CrackCaves, land: Ground, at @ [x, z]: [i32; 2]) -> Ground {
        let over = |holes: &[Sinkhole]| {
            let sunk = holes.iter().find_map(|hole| hole.sunk(x, z, land.surface));
            sunk.map_or(land, |(surface, cover)| Ground {
                surface,
                cover,
                sunk: true,
                ..land
            })
        };
        let holds = |job: &&Arc<Area>| (0..2).all(|a| (job.min[a]..=job.max[a]).contains(&at[a]));
        if let Some(job) = cracks.sunk.job.as_ref().filter(holds) {
            return over(&job.holes);
        }
        let key = at.map(|v| v.div_euclid(LONE_SQUARE));
        let (holes, _) = cracks.sunk.lone.get(key, || {
            let min = key.map(|v| v * LONE_SQUARE);
            self.sinkholes(min, min.map(|v| v + LONE_SQUARE - 1))
        });
        over(&holes)
    }

    /// The sinkhole at a node: where the land is fit for one, and is not at a node
    /// beside it that has the lower number. So no two of them meet.
    fn sinkhole(&self, cracks: &CrackCaves, node: [i32; 2]) -> Option<Sinkhole> {
        let fit = |node| {
            let (fit, _) = cracks
                .sunk
                .nodes
                .get(node, || self.fits_sinkhole(cracks, node));
            Some(*fit)
        };
        sinkhole_by(&cracks.net, node, fit).flatten()
    }

    /// The land before any of it sank, asked of the maps alone: what every question
    /// about a sinkhole goes by, whichever job asks it.
    fn unsunk(&self) -> WorldGen {
        WorldGen {
            lod: None,
            tile: None,
            rivers: None,
            canyon: None,
            columns: None,
            cracks: None,
            grown: Default::default(),
            ..self.clone()
        }
    }

    /// The sinkhole that the land over a node and the cave under it are fit for.
    fn fits_sinkhole(&self, cracks: &CrackCaves, node: [i32; 2]) -> Option<Sinkhole> {
        let net = &cracks.net;
        let mouth = net.node(node);
        let land = self.unsunk();
        let own = land.top_at(mouth);
        let rows = floors_under(own);
        if rows.is_empty() {
            return None;
        }
        let valley = |square| self.valley_level(square);
        let (floor, ways) = net.ways_in(&valley, node, rows)?;
        // A passage leads on where the land lies over all of it, and over one more at its
        // end.
        let is_under = |way: &WayOn| {
            let ([from, to], long) = (way.floors.map(i64::from), way.line.length());
            (1..=LOOKS).all(|k| {
                let floor = from + (to - from) * k / LOOKS;
                land.top_at(way.line.at(long * k / LOOKS)) >= floor as i32 + OVER_PASSAGE
            })
        };
        let leads_on =
            |way: &&WayOn| is_under(way) && net.ways_on(&valley, way).iter().any(is_under);
        // Its slope climbs away from there, or is turned.
        let slopes = |way: &WayOn| {
            let [from, to, ..] = way.line.points;
            let far = apart2(from, to).isqrt();
            let into = [0, 1].map(|a| (to[a] - from[a]) * UNIT / far);
            TURNS.map(|(turn, turned)| (into, times(into.map(|v| -v), turn), turned))
        };
        let shape = Shape::of(net, node);
        let lies = |(into, up, turned)| {
            let (order, hole) = land.lies_for(Sinkhole {
                mouth,
                floor,
                up,
                into,
                shape,
            })?;
            Some((order + turned, hole))
        };
        let ways = ways.iter().filter(leads_on).flat_map(slopes);
        let mut holes: Vec<_> = ways.filter_map(lies).collect();
        holes.sort_by_key(|&(order, _)| order);
        let mut holes = holes.into_iter().map(|(_, hole)| hole);
        // (They all lie round this one mouth: what the land is there, its rivers' lines
        // among it, is asked for the first of them that can be walked, and for no other.)
        let round = OnceCell::new();
        holes.find(|hole| land.sinks_well(hole, &round))
    }

    /// The surface of the land at a place, without its rivers: a river's land is not fit
    /// for a sinkhole in any case, and every node asks this.
    fn top_at(&self, at: Place) -> i32 {
        let [x, z] = column_of(at);
        self.height_without_rivers(x, z)
    }

    /// A sinkhole with its slope as long as the land, `self` before it sank, wants it, and
    /// how well the land lies for it: the lower the better, with a high wall, a short way
    /// down, and as much land on its one side as on the other. `None` where it does not.
    fn lies_for(&self, hole: Sinkhole) -> Option<(i32, Sinkhole)> {
        let over = |at: Place| self.top_at(at) + 1 - hole.floor;
        let climbing = |blocks: i32| {
            let slope = (i64::from(blocks) * SLOPE).clamp(SLOPE_RUN[0], SLOPE_RUN[1]);
            let shape = Shape {
                slope,
                ..hole.shape
            };
            Sinkhole { shape, ..hole }
        };
        let first = climbing(over(hole.mouth));
        let end = over(first.place(first.slope_ends(), 0));
        let wall = over(first.place(-hole.shape.wall - 3 * BLOCK, 0));
        let mut hole = climbing(end);
        let end = over(hole.place(hole.slope_ends(), 0));
        hole.shape.end = end.max(0).into();
        let sides = hole.sides().map(over);
        let tilt = (sides[0] - sides[1]).abs();
        let fits = |v: i32, [least, most]: [i32; 2]| (least..=most).contains(&v);
        let is_fit = fits(end, SLOPE_END)
            && fits(wall, WALL)
            && tilt <= TILT
            && sides.iter().all(|&side| fits(side, [SIDE, wall + TILT]));
        is_fit.then_some((end + 2 * tilt - wall, hole))
    }

    /// Whether the land, `self` before it sank, can lie as a sinkhole has it: the slope
    /// can be walked, none of the land holds water, it is the land's own, and it does
    /// not stand much higher in one place than in another. `round` keeps that land for the
    /// next that is asked at the same mouth.
    fn sinks_well(&self, hole: &Sinkhole, round: &OnceCell<WorldGen>) -> bool {
        // Down the middle of the slope, from beyond its end, half a block at a time: no
        // step of two, and grass all the way to the level floor. (On a steep hillside the
        // slope's own climb and the land's add up to rock.)
        let ends = hole.slope_ends();
        let walk = (1..=(ends + 3 * BLOCK) / (BLOCK / 2)).map(|k| {
            let at = hole.place(k * BLOCK / 2, 0);
            let ([x, z], own) = (column_of(at), self.top_at(at));
            let (surface, cover) = hole.sunk(x, z, own).unwrap_or((own, Cover::Land));
            let is_slope = (LEVEL + BLOCK..=ends).contains(&(k * BLOCK / 2));
            (surface, !is_slope || cover == Cover::Land)
        });
        let walk: Vec<(i32, bool)> = walk.collect();
        let is_a_step = |w: &[(i32, bool)]| (w[0].0 - w[1].0).abs() > 1;
        if walk.windows(2).any(is_a_step) || !walk.iter().all(|w| w.1) {
            return false;
        }
        let at = column_of(hole.mouth);
        let (min, max) = (at.map(|v| v - REACH), at.map(|v| v + REACH));
        let land = round.get_or_init(|| self.tiled(min, max));
        hole.lies_dry(
            |x, z| land.ground_at(x, z),
            |x, z| self.maps.is_in_a_canyon(land.carved_at(x, z).0, x, z),
        )
    }

    /// Make what the sinkholes near a job read, and decide them, before it starts.
    pub(super) fn prepare_sinkholes(&self, min: [i32; 2], max: [i32; 2]) {
        let Some(cracks) = &self.cracks else {
            return;
        };
        let nodes = cracks.net.nodes_near(min, max, ASKS);
        // (Decided, and not only looked at for a node beside it: that leaves those beside
        // it to be looked at.)
        let known = |node| cracks.sunk.nodes.peek(node).map(|fit| *fit);
        let is_decided =
            |&(node, _): &([i32; 2], Place)| sinkhole_by(&cracks.net, node, known).is_some();
        if nodes.iter().all(is_decided) {
            return;
        }
        let (min, max) = (min.map(|v| v - DECIDES), max.map(|v| v + DECIDES));
        self.maps.prepare(min, max, 2);
        let [first, last] = caves::valleys_round(min, max);
        self.maps.prepare_valleys(first, last);
        for (node, _) in nodes {
            self.sinkhole(cracks, node);
        }
    }
}

impl Cracks {
    /// These, with the mouths in the walls of the sinkholes.
    pub(super) fn with_sinkholes(
        mut self,
        holes: &[Sinkhole],
        min: [i32; 3],
        max: [i32; 3],
    ) -> Self {
        for hole in holes {
            self.add(hole.opening(), min, max);
        }
        self
    }
}
