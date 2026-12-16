//! The ground and the water of a column where river lines are near it
//! (issue #354, `docs/PHASE3_ARCHITECTURE.md` §12.7).
//!
//! **One rule, in one place.** The single column, the tile of a chunk and the far
//! quads of `q <= 16` all call [`Climb::column`]; nothing else decides how the
//! ground climbs from a river or where its water stands. The rule is the
//! prototype's `column` (`docs/worldgen/worldmap.rs`), its numbers unchanged
//! ([`BANK_LIFT`] and the constants beside it, *chosen, not derived*): for every
//! line segment within reach the ground is offered the height of the cheapest
//! climb from it, not from its nearest point, `line height - slope * distance
//! along + bank rise`; the ground is the lowest of that and the plane the maps
//! give ([`Climb::column`]'s `t`).
//!
//! **Pure.** The answer is a function of the column, the plane's height there, the
//! segments within [`PAD`] blocks of it and the steepness of its 32-block cell. A
//! caller asks the lines of a whole tile once (`Hydro::near_area`) and a column
//! asks them for nothing; which pieces were asked for never matters, because a
//! segment farther than [`PAD`] from the column is left out here, whoever
//! returned it (the cut is by distance, not by piece).
//!
//! **Where no line is within reach nothing changes, to the bit**: [`Raised`]
//! carries the plane's own height back, and the integer ground is that.
//!
//! What this is not: the lakes and basins (a later step of the column function,
//! through the same lines), the prototype's small noise (the engine's ground has
//! none anywhere; adding it only beside rivers would draw a zone), and the
//! volcano cone (the prototype's `ac`).

use super::hydro::{Near, KM2};
use super::map::node::wet_state;
use super::map::rivers::river_width;
use super::map::rock::Stack;

/// How far from a column a line segment can still pull its ground down, blocks.
/// The prototype reaches 3 node cells for a brook and `d > 3` only for wide
/// rivers (up to 7 cells = 224 blocks); one distance for all is the stated form
/// of that. **Chosen, not derived**: `a_line_at_the_reach_pulls_nothing_down`
/// measures how much ground a segment 256 blocks away still takes.
pub const PAD: f64 = 256.0;

/// What a climb costs on the spot: the prototype's `0.3`, which keeps the bank
/// above the line's water. *Chosen, not derived* (all constants of this block).
pub const BANK_LIFT: f64 = 0.3;
/// The prototype's `1.1`: the bank's rise per unit of steepness.
pub const BANK_RISE: f64 = 1.1;
/// How deep under its water a river's bed lies: `0.6 + 0.35 * sqrt(half width)`.
pub const BED_DEPTH: f64 = 0.6;
/// The root part of the bed's depth.
pub const BED_ROOT: f64 = 0.35;
/// Within this many blocks of a wet channel the bank is lifted to
/// `water + BANK_LIFT` at least.
pub const LIFT_REACH: f64 = 10.0;

/// A line segment of a river: from one point of a piece to the next.
#[derive(Clone, Copy, Debug)]
struct Seg {
    x: f64,
    z: f64,
    /// Unit direction, from the point towards the next.
    dx: f64,
    dz: f64,
    len: f64,
    /// The line's height at its start, blocks; `g` the blocks it falls per block.
    h: f64,
    g: f64,
    /// Half the channel's width, blocks.
    hw: f64,
    wet: bool,
    /// A dry bed: a channel that has lost its water.
    bed: bool,
    /// How far from the channel the bank's rise is slow: the prototype's `e0`.
    e0: f64,
    /// Compass direction of the segment, 1 to 8 ([`compass`]).
    dir: u8,
}

/// The segments of the river lines near an area, in the fixed order of the query.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    segs: Vec<Seg>,
}

impl Reach {
    /// The segments of `near`'s pieces, replacing what was there.
    pub fn fill(&mut self, near: &Near) {
        self.segs.clear();
        for (_, pts) in near.pieces() {
            for w in pts.windows(2) {
                let (p0, p1) = (&w[0], &w[1]);
                let (dx, dz) = (p1.x - p0.x, p1.z - p0.z);
                let len = (dx * dx + dz * dz).sqrt().max(1e-6);
                let wet = p1.state == wet_state::WET;
                let bed = p1.state == wet_state::DRY;
                let area = p1.area as f64 / KM2;
                let (h0, h1) = (f64::from(p0.bed) / 256.0, f64::from(p1.bed) / 256.0);
                self.segs.push(Seg {
                    x: p0.x,
                    z: p0.z,
                    dx: dx / len,
                    dz: dz / len,
                    len,
                    h: h0,
                    g: (h0 - h1) / len,
                    // (A line that is neither wet nor a dry bed is 0.2 across.)
                    hw: if wet || bed { f64::from(p1.half_width) } else { 0.2 },
                    wet,
                    bed,
                    e0: if area > 0.15 {
                        5.0 + 1.5 * river_width(area)
                    } else {
                        11.0
                    },
                    dir: compass(dx, dz),
                });
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.segs.len()
    }

    /// This reach read at a steepness `sv` (blocks climbed per block walked at the
    /// column's 32-block cell, map level 3): the prototype's per segment `r2` and
    /// `ci`, the two numbers the cheapest point of the climb needs.
    pub fn climb(&self, sv: f64) -> Climb<'_> {
        let slope = self
            .segs
            .iter()
            .map(|s| {
                // How steep the line is against its sides.
                let k = (s.g / (BANK_RISE * sv)).clamp(0.0, 0.95);
                let r = s.hw + s.e0 * (1.0 / (1.0 - k).sqrt() - 1.0);
                (r * r, 1.0 / (1.0 - k * k))
            })
            .collect();
        Climb {
            reach: self,
            sv,
            slope,
        }
    }
}

/// A [`Reach`] at the steepness of one 32-block cell.
pub struct Climb<'a> {
    reach: &'a Reach,
    sv: f64,
    slope: Vec<(f64, f64)>,
}

/// What the rule makes of a column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raised {
    /// The ground, blocks above the sea (continuous; the surface block is its
    /// floor, [`blocks`]).
    pub ground: f64,
    /// The height of the river's water in the column, blocks above the sea, if the
    /// column is on a river's water; `dir` its flow direction (1 to 8, 0 if
    /// none).
    pub water: Option<f64>,
    pub dir: u8,
    /// The column lies in a dry bed (a river that lost its water).
    pub dry_bed: bool,
    /// How far the nearest wet channel's edge is, blocks (`f64::MAX` if none is
    /// within [`PAD`]); at most 0 on the water.
    pub near: f64,
    /// The height of that nearest river's water at its nearest point (where
    /// `near` is finite).
    pub nearest_level: f64,
}

impl Climb<'_> {
    /// The column `(x, z)`: the plane `t` (blocks above the sea) taken down to
    /// the climb from the lines in reach; a river's channel at its bed and
    /// its water in it; the bank beside a channel never under the water.
    ///
    /// `rock` is the rock world's stack and the tilt of the column (1/256 block),
    /// where the climb goes through the layers ([`Stack::up`]) as the maps' own
    /// does.
    ///
    /// A plane under the sea (`t < 0`) is the sea floor and no river is cut in it.
    pub fn column(&self, x: f64, z: f64, t: f64, rock: Option<(&Stack, i64)>) -> Raised {
        let none = Raised {
            ground: t,
            water: None,
            dir: 0,
            dry_bed: false,
            near: f64::MAX,
            nearest_level: 0.0,
        };
        if t < 0.0 || self.reach.segs.is_empty() {
            return none;
        }
        let (mut up, mut near, mut rl, mut hw, mut dir, mut dry) =
            (f64::MAX, f64::MAX, 0.0, 0.0, 0u8, false);
        for (s, &(r2, ci)) in self.reach.segs.iter().zip(&self.slope) {
            let (px, pz) = (x - s.x, z - s.z);
            let a = px * s.dx + pz * s.dz;
            let q2 = (px * px + pz * pz - a * a).max(0.0);
            // The nearest point of the segment, and whether it is within reach.
            let an = a.clamp(0.0, s.len);
            let n2 = q2 + (a - an) * (a - an);
            if n2 > PAD * PAD {
                continue;
            }
            // Not the nearest point of the line but the cheapest to climb from:
            // further down, the steeper the line.
            let b = (a + (r2 + q2 * (ci - 1.0)).sqrt()).clamp(0.0, s.len);
            let e = ((q2 + (a - b) * (a - b)).sqrt() - s.hw).max(0.0);
            let cost = BANK_LIFT + BANK_RISE * self.sv * e * e / (e + s.e0);
            let line = s.h - s.g * b;
            let p = match rock {
                None => line + cost,
                Some((stack, tilt)) => {
                    stack.up(tilt, (line * 256.0).floor() as i64, (cost * 256.0).floor() as i64)
                        as f64
                        / 256.0
                }
            };
            if p < up {
                up = p;
            }
            if s.wet || s.bed {
                let q = n2.sqrt() - s.hw;
                if s.wet && q < near {
                    near = q;
                    rl = s.h - s.g * an;
                    hw = s.hw;
                    dir = s.dir;
                }
                dry |= s.bed && q < 0.0;
            }
        }
        let mut ground = t.min(up);
        let mut water = None;
        if near <= 0.0 {
            ground = rl - BED_DEPTH - BED_ROOT * hw.sqrt();
            water = Some(rl);
        } else if near < LIFT_REACH {
            ground = ground.max(rl + BANK_LIFT);
        }
        Raised {
            ground,
            water,
            dir: if water.is_some() { dir } else { 0 },
            dry_bed: dry,
            near,
            nearest_level: rl,
        }
    }
}

/// The compass direction of `(dx, dz)`, 1 to 8 counter-clockwise from east (the
/// maps' own order, [`DX`](super::map::node::DX) and `DZ` plus one), 0 for no
/// direction. By comparison alone: no trigonometry, so every platform agrees.
pub fn compass(dx: f64, dz: f64) -> u8 {
    if dx == 0.0 && dz == 0.0 {
        return 0;
    }
    // tan 22.5 degrees.
    const T: f64 = 0.414_213_562_373_095;
    let (ax, az) = (dx.abs(), dz.abs());
    let d = if az <= ax * T {
        if dx > 0.0 {
            0
        } else {
            4
        }
    } else if ax <= az * T {
        if dz > 0.0 {
            2
        } else {
            6
        }
    } else {
        match (dx > 0.0, dz > 0.0) {
            (true, true) => 1,
            (false, true) => 3,
            (false, false) => 5,
            (true, false) => 7,
        }
    };
    d + 1
}

/// A column in blocks, relative to the sea: what the voxels store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocks {
    /// The surface block's height above the sea (its floor).
    pub surface: i32,
    /// The highest block of the river's water above the sea, and how much of it
    /// is full in sixteenths (1 to 16); `None` for a column no river stands in.
    pub water: Option<(i32, u8)>,
    pub dir: u8,
}

/// [`Raised`] in blocks. The water's top block is the floor of its level and its
/// top face stands `fill / 16` up it, so the surface rises by a sixteenth where
/// the level does and never above the block's top (the bank's plane, which the
/// ground's own floor keeps at or over it); the bed is at least one block under
/// that top, so a river's channel always holds water.
pub fn blocks(r: &Raised) -> Blocks {
    let floor = r.ground.floor() as i32;
    match r.water {
        None => Blocks {
            surface: floor,
            water: None,
            dir: 0,
        },
        Some(h) => {
            let top = h.floor() as i32;
            let fill = ((h - f64::from(top)) * 16.0).floor() as u8 + 1;
            Blocks {
                surface: floor.min(top - 1),
                water: Some((top, fill.min(16))),
                dir: r.dir,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A straight line of `n` segments of 32 blocks from the origin along +x,
    /// falling `g` per block from `h`, wet and `hw` across.
    fn river(h: f64, g: f64, hw: f64, n: usize, dz: f64) -> Reach {
        let segs = (0..n)
            .map(|i| Seg {
                x: i as f64 * 32.0,
                z: dz,
                dx: 1.0,
                dz: 0.0,
                len: 32.0,
                h: h - g * 32.0 * i as f64,
                g,
                hw,
                wet: true,
                bed: false,
                e0: 8.0,
                dir: 1,
            })
            .collect();
        Reach { segs }
    }

    #[test]
    fn a_reach_without_lines_gives_the_plane_back_to_the_bit() {
        let reach = Reach::default();
        let climb = reach.climb(0.3);
        for t in [-3.5, 0.0, 0.3, 17.123_456, 400.0] {
            let r = climb.column(5.0, 9.0, t, None);
            assert_eq!(r.ground.to_bits(), t.to_bits());
            assert_eq!(r.water, None);
        }
    }

    #[test]
    fn a_column_on_the_channel_is_water_over_a_bed() {
        let reach = river(30.0, 0.002, 4.0, 10, 0.0);
        let climb = reach.climb(0.3);
        let r = climb.column(100.0, 1.0, 60.0, None);
        let level = 30.0 - 0.002 * 100.0;
        assert_eq!(r.water, Some(level));
        assert!((r.ground - (level - 0.6 - 0.35 * 2.0)).abs() < 1e-9);
        let b = blocks(&r);
        let (top, fill) = b.water.unwrap();
        assert!(b.surface < top, "the bed is under the water's top block");
        assert!((1..=16).contains(&fill));
        assert_eq!(b.dir, 1);
    }

    #[test]
    fn the_bed_is_a_block_under_the_water_even_where_the_level_ends_high_in_its_block() {
        // A level of 9.95: the continuous bed (9.95 - 0.95 = 9.0) floors to the
        // water's own block; the rule takes it one down.
        let r = Raised {
            ground: 9.99,
            water: Some(9.95),
            dir: 3,
            dry_bed: false,
            near: -1.0,
            nearest_level: 9.95,
        };
        let b = blocks(&r);
        assert_eq!(b.water, Some((9, 15 + 1)));
        assert_eq!(b.surface, 8);
    }

    #[test]
    fn the_water_rises_by_sixteenths_and_never_falls_downstream() {
        let mut last = (i32::MAX, 16u8);
        for i in 0..2000 {
            let h = 20.0 - i as f64 * 0.003;
            let b = blocks(&Raised {
                ground: 0.0,
                water: Some(h),
                dir: 1,
                dry_bed: false,
                near: 0.0,
                nearest_level: h,
            });
            let now = b.water.unwrap();
            assert!(
                (now.0, now.1) <= (last.0, last.1),
                "level {h}: {now:?} after {last:?}"
            );
            last = now;
        }
    }

    #[test]
    fn the_compass_has_eight_directions_by_comparison() {
        let d = [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0), (1.0, -1.0)];
        for (i, (x, z)) in d.iter().enumerate() {
            assert_eq!(compass(*x, *z), i as u8 + 1);
        }
        assert_eq!(compass(0.0, 0.0), 0);
        assert_eq!(compass(1.0, 0.41), 1);
        assert_eq!(compass(1.0, 0.42), 2);
    }

    /// The bank test on a straight river: every column beside the channel, as far
    /// out as the lift and the climb reach, stands in a block at least as high as
    /// the water's block at the nearest point. (The real-lines test is the one
    /// that matters, `bank_test_on_the_real_lines` in the world's tests; this is
    /// the rule alone.)
    #[test]
    fn a_straight_river_has_banks_above_its_water() {
        for (g, sv, hw) in [(0.0005, 0.05, 1.0), (0.01, 0.3, 4.0), (0.05, 0.3, 6.0), (0.2, 1.0, 2.0)] {
            let reach = river(40.0, g, hw, 20, 0.0);
            let climb = reach.climb(sv);
            for xi in 0..600 {
                for zi in -30..=30 {
                    let (x, z) = (50.0 + xi as f64 * 0.7, zi as f64);
                    let r = climb.column(x, z, 80.0, None);
                    if r.water.is_some() || r.near >= 28.0 {
                        continue;
                    }
                    let b = blocks(&r);
                    let at = 40.0 - g * x.clamp(0.0, 640.0);
                    assert!(
                        b.surface >= at.floor() as i32,
                        "g {g} sv {sv} hw {hw} at ({x}, {z}): surface {} under the water's block {}",
                        b.surface,
                        at.floor()
                    );
                }
            }
        }
    }
}
