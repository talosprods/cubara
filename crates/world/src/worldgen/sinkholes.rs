//! **Sinkholes**: where the roof of a cave gave way and the land over it sank
//! (`docs/CAVES.md` §4.6).
//!
//! The land itself lies lower there, with its grass on it: on one side a slope that a
//! person walks down, and across from it a wall of bare rock with the cave open in its
//! foot. No hole is cut. So whatever reads the ground of a column reads a sinkhole,
//! at every level of detail, and the cave opens in that wall by the rule by which it
//! opens in a canyon's.
//!
//! **Few, and only where the land is fit for one**: dry, the land's own, not too
//! steep, and over a cave that leads somewhere. Elsewhere the land is left whole.
//!
//! All of it is in integers, as the cracks are: places in sixteenths of a block, and
//! shares and directions in parts of [`UNIT`]. Every size here is PROVISIONAL.

use std::sync::Arc;

use super::cracks::{apart2, between, middle, one_of, Cracks, Network, Piece, Place, WayOn, BLOCK};
use super::*;
use crate::keep::Keep;

#[cfg(test)]
mod tests;

/// One, in shares and in directions.
const UNIT: i64 = 1_024;

/// How many blocks the land over the mouth has sunk: the least and the most.
const DEPTH: [i32; 2] = [11, 18];
/// How high the land may stand over the floor at the end of the slope, and at the
/// wall. A slope that climbs less is no way down, and a longer one is a valley.
const SLOPE_END: [i32; 2] = [5, 17];
const WALL: [i32; 2] = [10, 22];
/// The land on one side of the slope may stand so much higher than on the other, and on
/// either side so much higher than over the cave: on a hillside that falls to one side a
/// sinkhole is a scar and no hollow, and in a saddle the cave lies in its lowest wall.
const TILT: i32 = 5;
/// Nowhere in a sinkhole has the land sunk by more than this.
const DEEPEST: i32 = DISTANT_CAVE_DEPTH;

/// From the middle of the floor to its edge, blocks.
const FLOOR: [i32; 2] = [4, 6];
/// How far the slope runs for each block that it climbs, in sixteenths, and the
/// shortest and the longest it is.
const SLOPE: i64 = 35;
const SLOPE_RUN: [i64; 2] = [16 * BLOCK, 36 * BLOCK];
/// How far the rim of the wall stands back from its foot, blocks.
const WALL_RUN: [i32; 2] = [2, 4];
/// The slope is even but for this share of it at either end, where it rounds off into
/// the land and into the floor.
const ROUNDED: i64 = UNIT / 4;
/// Land that climbs so much on a block is too steep for grass, and bare rock.
const STEEP: i64 = 3 * UNIT / 2;
/// By how much the outline goes in and out: twice round, three times, and along the
/// wall alone five times.
const WAVES: [i64; 3] = [UNIT / 9, UNIT / 9, UNIT / 7];
/// The slope lies across from the passage that leads on, so that who comes down looks
/// in, or it is turned from there by 30 or 60 degrees where the land lies better so by
/// as many blocks: the cosine and the sine of each.
const TURNS: [([i64; 2], i32); 5] = [
    ([UNIT, 0], 0),
    ([887, 512], 4),
    ([887, -512], 4),
    ([512, 887], 8),
    ([512, -887], 8),
];

/// The room under the wall: its radius and its height.
const PORCH: [[i32; 2]; 2] = [[6, 8], [5, 7]];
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

/// How far a sinkhole reaches from its node, blocks: the floor lies to one side of
/// that, and the slope beyond it, as far as the waves take it.
pub(super) const REACH: i32 = 64;
/// The farthest that the rim lies from the middle of the floor, as a share of where it
/// would lie without the waves. (Two waves of one length, a quarter turn apart, are at
/// most 1.42 of one.)
const WIDEST: i64 = UNIT + (WAVES[0] + WAVES[1]) * 142 / 100;
const _: () = {
    let floor = FLOOR[1] as i64 * BLOCK;
    assert!((floor + SLOPE_RUN[1]) * WIDEST / UNIT + floor < REACH as i64 * BLOCK);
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
    /// Which way the slope climbs from there, in parts of [`UNIT`].
    pub up: [i64; 2],
    shape: Shape,
}

/// What a sinkhole is like, whichever way it lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    /// From the middle of the floor to its edge, and from there to the rim: up the
    /// slope and up the wall.
    floor: i64,
    slope: i64,
    wall: i64,
    /// How the outline waves ([`WAVES`]).
    waves: [i64; 6],
    /// The room under the wall.
    porch: Piece,
}

impl Shape {
    /// As the numbers of a node have it. How long its slope is, the land says
    /// ([`WorldGen::lies_for`]).
    fn of(net: &Network, node: [i32; 2], floor: i32) -> Self {
        let [sizes, waves, more] = [1, 2, 3].map(|k| net.sinking(node, k));
        let blocks = |field, range| i64::from(between(sizes, field, range)) * BLOCK;
        let wave = |h, field, most: i64| one_of(h, field, 2 * most + 1) - most;
        let [twice, thrice, crags] = WAVES;
        Self {
            floor: blocks(0, FLOOR),
            slope: 0,
            wall: blocks(1, WALL_RUN),
            waves: [
                wave(waves, 0, twice),
                wave(waves, 1, twice),
                wave(waves, 2, thrice),
                wave(waves, 3, thrice),
                wave(more, 0, crags),
                wave(more, 1, crags),
            ],
            porch: Piece::Room {
                at: net.node(node),
                floor,
                radii: [between(sizes, 2, PORCH[0]); 2],
                high: between(sizes, 3, PORCH[1]),
            },
        }
    }
}

impl Sinkhole {
    /// The place so far from the mouth up the slope, and so far to its side.
    pub fn place(&self, along: i64, aside: i64) -> Place {
        let ([x, z], [a, b]) = (self.mouth, self.up);
        [
            x + (a * along - b * aside) / UNIT,
            z + (b * along + a * aside) / UNIT,
        ]
    }

    /// How far the end of the slope lies from the mouth, along its middle: some blocks
    /// more or less, as its outline waves.
    pub fn slope_ends(&self) -> i64 {
        2 * self.shape.floor + self.shape.slope
    }

    /// From the middle of the floor to the farthest that its outline can lie.
    fn widest(&self) -> i64 {
        (self.shape.floor + self.shape.slope) * WIDEST / UNIT
    }

    /// The rim on either side of the floor.
    fn sides(&self) -> [Place; 2] {
        let Shape {
            floor, slope, wall, ..
        } = self.shape;
        let aside = floor + wall + (slope - wall) / 4;
        [aside, -aside].map(|aside| self.place(floor, aside))
    }

    /// How much of the land's height over the floor is left at a place: none on the
    /// floor, and all of it ([`UNIT`]) from the rim on.
    fn left(&self, at: Place) -> i64 {
        let shape = &self.shape;
        let middle = self.place(shape.floor, 0);
        let [x, z] = [at[0] - middle[0], at[1] - middle[1]];
        let far2 = apart2(middle, at);
        let widest = self.widest();
        if far2 >= widest * widest {
            return UNIT;
        }
        let far = far2.isqrt();
        if far == 0 {
            return 0;
        }
        // The direction of the place against the slope's.
        let turn = [
            (x * self.up[0] + z * self.up[1]) / far,
            (z * self.up[0] - x * self.up[1]) / far,
        ];
        let twice = times(turn, turn);
        let thrice = times(twice, turn);
        let five = times(twice, thrice);
        // Long on the slope's side, short on the wall's.
        let half = (UNIT + turn[0]) / 2;
        let slope = half * half / UNIT;
        let w = &shape.waves;
        let round = w[0] * twice[0] + w[1] * twice[1] + w[2] * thrice[0] + w[3] * thrice[1];
        let crags = (w[4] * five[0] + w[5] * five[1]) / UNIT * (UNIT - slope);
        let wave = UNIT + (round + crags) / UNIT;
        let run = shape.wall + (shape.slope - shape.wall) * slope / UNIT;
        let past = far * UNIT / wave - shape.floor;
        eased((past * UNIT / run).clamp(0, UNIT))
    }

    /// The land of a column whose surface block would lie at `land`: where it lies
    /// now, and what it wears. `None` for a column outside.
    pub(super) fn sunk(&self, x: i32, z: i32, land: i32) -> Option<(i32, Cover)> {
        let at = middle(x, z);
        let low = self.floor - 1;
        let left = self.left(at);
        if left >= UNIT {
            return None;
        }
        let over = i64::from(land - low);
        let surface = low + ((over * left + UNIT / 2) / UNIT) as i32;
        if surface == land {
            return Some((land, Cover::Land));
        }
        let height = |dx: i64, dz: i64| over * self.left([at[0] + dx, at[1] + dz]);
        // (Over two blocks.)
        let climb = [
            height(BLOCK, 0) - height(-BLOCK, 0),
            height(0, BLOCK) - height(0, -BLOCK),
        ];
        let is_steep = climb[0] * climb[0] + climb[1] * climb[1] >= 4 * STEEP * STEEP;
        let cover = if is_steep { Cover::Bare } else { Cover::Land };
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
            let [to, from, ..] = way.line.points;
            let far = apart2(from, to).isqrt();
            let across = [0, 1].map(|a| (to[a] - from[a]) * UNIT / far);
            TURNS.map(|(turn, turned)| (times(across, turn), turned))
        };
        let shape = Shape::of(net, node, floor);
        let lies = |(up, turned)| {
            let (order, hole) = land.lies_for(Sinkhole {
                mouth,
                floor,
                up,
                shape,
            })?;
            Some((order + turned, hole))
        };
        let ways = ways.iter().filter(leads_on).flat_map(slopes);
        let mut holes: Vec<_> = ways.filter_map(lies).collect();
        holes.sort_by_key(|&(order, _)| order);
        let mut holes = holes.into_iter().map(|(_, hole)| hole);
        holes.find(|hole| land.sinks_well(hole))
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
        let hole = climbing(end);
        let sides = hole.sides().map(over);
        let tilt = (sides[0] - sides[1]).abs();
        let fits = |v: i32, [least, most]: [i32; 2]| (least..=most).contains(&v);
        let is_fit = fits(end, SLOPE_END)
            && fits(wall, WALL)
            && tilt <= TILT
            && sides
                .iter()
                .all(|&side| fits(side, [SLOPE_END[0], wall + TILT]));
        is_fit.then_some((end + 2 * tilt - wall, hole))
    }

    /// Whether the land, `self` before it sank, can lie as a sinkhole has it: the slope
    /// can be walked, none of the land holds water, it is the land's own, and it does
    /// not stand much higher in one place than in another.
    fn sinks_well(&self, hole: &Sinkhole) -> bool {
        // Down the middle of the slope, from beyond its end, half a block at a time: no
        // step of two.
        let steps = (hole.shape.floor + hole.widest()) / (BLOCK / 2) + 2;
        let walk = (1..=steps).map(|k| {
            let at = hole.place(k * BLOCK / 2, 0);
            let ([x, z], own) = (column_of(at), self.top_at(at));
            hole.sunk(x, z, own).map_or(own, |(surface, _)| surface)
        });
        let walk: Vec<i32> = walk.collect();
        if walk.windows(2).any(|w| (w[0] - w[1]).abs() > 1) {
            return false;
        }
        let at = column_of(hole.mouth);
        let (min, max) = (at.map(|v| v - REACH), at.map(|v| v + REACH));
        let columns = || (min[1]..=max[1]).flat_map(|z| (min[0]..=max[0]).map(move |x| [x, z]));
        let sunk: Vec<bool> = columns()
            .map(|[x, z]| hole.left(middle(x, z)) < UNIT)
            .collect();
        let has_sunk = |x: i32, z: i32| {
            let [i, j] = [x - min[0], z - min[1]];
            sunk[(j * (max[0] - min[0] + 1) + i) as usize]
        };
        let land = self.tiled(min, max);
        let low = hole.floor - 1;
        columns().zip(&sunk).all(|([x, z], &is_sunk)| {
            // Round it no water either: right beside it nowhere, and farther off a look
            // here and there. (It does not reach the edge of these.)
            let is_beside = || {
                GROUND_DIRECTIONS.iter().any(|[dx, dz]| {
                    let [x, z] = [
                        (x + dx).clamp(min[0], max[0]),
                        (z + dz).clamp(min[1], max[1]),
                    ];
                    has_sunk(x, z)
                })
            };
            if !is_sunk && (x % 4 != 0 || z % 4 != 0) && !is_beside() {
                return true;
            }
            let own = land.ground_at(x, z);
            let is_dry = own.water.is_none() && !own.in_a_river();
            let is_fit =
                own.cover == Cover::Land && (low + 3..=low + DEEPEST).contains(&own.surface);
            is_dry && (is_fit || !is_sunk)
        })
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
    /// These, with the rooms under the walls of the sinkholes.
    pub(super) fn with_sinkholes(
        mut self,
        holes: &[Sinkhole],
        min: [i32; 3],
        max: [i32; 3],
    ) -> Self {
        for hole in holes {
            self.add(hole.shape.porch, min, max);
        }
        self
    }
}
