//! `--ring-schedule 0:10,1:18,2:32,3:64`: the voxel rings' radii, set at
//! run time (issue #492).
//!
//! The owner, 2026-12-05, flying toward terrain: "de stap van 1x1 naar 2x2
//! is te groot voor hoe dichtbij we zijn". How far out level 0 has to reach
//! before that step stops reading as motion is a question for a
//! measurement (`crate::lod_motion`), and a measurement needs the rings to
//! move without a rebuild. This is a **diagnostic**: without the flag the
//! rings are those of the machine's quality ([`Rings::at`]): level 0 reaches
//! 10 chunks ([`Rings::GAME`], `cubara_world::node::DEFAULT_RING_SCHEDULE`), and 16
//! at High and Medium ([`Rings::WIDE`]) once the game can pay for it
//! ([`Rings::WIDE_IN_THE_GAME`], `docs/PHASE3_ARCHITECTURE.md` §9.33).
//!
//! **State, not a global** (`ARCHITECTURE.md` Rule 2): a [`Rings`] is a
//! small `Copy` value. `main` parses it once and hands it to whatever
//! streams -- the window's `NodeStreaming`, a flight's, a benchmark's
//! `View` -- and each derives what follows from the rings from *its* copy:
//! the selection, the far terrain's hole, the morph's bands
//! (`crate::streaming::morph_params_for`) and the arena
//! (`crate::arena_capacity::capacity_for`).

use std::fmt;

use cubara_world::morph::{morph_bands, MORPH_LEVELS};
use cubara_world::node::{RingSchedule, DEFAULT_RING_SCHEDULE};

use crate::far_streaming::FarQuality;
use crate::streaming::VERTICAL_LOD_SQUASH;

/// How many rings a schedule has: levels 0 to 3, the game's.
pub const RINGS: usize = 4;

// The game's schedule is one of these: four rings.
const _: () = assert!(DEFAULT_RING_SCHEDULE.len() == RINGS);

/// A ring schedule the game can stream with: four `(level, outer radius in
/// chunks)` rings, levels 0 to 3, checked by [`Rings::new`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rings([(u32, i32); RINGS]);

/// Why a schedule was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RingsError {
    /// Not `LEVEL:RADIUS,LEVEL:RADIUS,...` in whole numbers.
    Malformed(String),
    /// Not exactly the levels 0, 1, 2, 3 in that order.
    Levels,
    /// A ring's radius is not past the one before it by the room the next
    /// level's nodes need (or the first is under one chunk).
    Spacing { level: u32, radius: i32, least: i32 },
    /// The last ring does not end at the game's reach.
    Reach { radius: i32, reach: i32 },
    /// A level that morphs in the game has no room for a band.
    NoBand { level: u32 },
}

impl fmt::Display for RingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(part) => write!(
                f,
                "`{part}` is not LEVEL:RADIUS in whole numbers (e.g. 0:10,1:18,2:32,3:64)"
            ),
            Self::Levels => write!(f, "the rings are levels 0, 1, 2 and 3, in that order"),
            Self::Spacing {
                level,
                radius,
                least,
            } => write!(
                f,
                "level {level}'s radius {radius} is too close to the ring inside it: at least {least}"
            ),
            Self::Reach { radius, reach } => write!(
                f,
                "the last ring ends at {radius} chunks; the voxels' reach is {reach} \
                 (the far terrain, the fog and the gate's eyes are measured against it)"
            ),
            Self::NoBand { level } => write!(
                f,
                "level {level}'s ring leaves no room for its distance morph"
            ),
        }
    }
}

impl Default for Rings {
    /// The game's.
    fn default() -> Self {
        Self::GAME
    }
}

impl Rings {
    /// **Level 0 out to 16 chunks**, 256 blocks (issue #492): the step from
    /// blocks of 1 to blocks of 2 stands 1.6 times as far off as in
    /// [`GAME`](Self::GAME), and every step after it further too. The far
    /// edge is the same.
    pub const WIDE: Self = Self([(0, 16), (1, 24), (2, 38), (3, 64)]);

    /// Whether the game streams by [`WIDE`](Self::WIDE) at High and Medium. **Not
    /// yet**: between a canyon's walls at 73 blocks a second they cost a fifth more
    /// CPU a frame than the narrow ones, most of it where a search's answer is
    /// taken in (`docs/PHASE3_ARCHITECTURE.md` §9.33). `--ring-schedule` shows them.
    pub const WIDE_IN_THE_GAME: bool = false;

    /// The rings to stream by at `quality`: `asked`'s where
    /// `--ring-schedule` names some, else what the quality can pay for. The
    /// one place it is decided (Rule 5).
    ///
    /// High and Medium share theirs, so a machine that misses frames and
    /// steps down once keeps the ground it has; the step to Low gives up the
    /// near detail, which is most of what a frame then costs less.
    pub fn at(quality: FarQuality, asked: Option<Self>) -> Self {
        asked.unwrap_or(match quality {
            FarQuality::High | FarQuality::Medium if Self::WIDE_IN_THE_GAME => Self::WIDE,
            _ => Self::GAME,
        })
    }

    /// The narrow ones: [`DEFAULT_RING_SCHEDULE`].
    pub const GAME: Self = Self([
        DEFAULT_RING_SCHEDULE[0],
        DEFAULT_RING_SCHEDULE[1],
        DEFAULT_RING_SCHEDULE[2],
        DEFAULT_RING_SCHEDULE[3],
    ]);

    /// `rings`, if the game can stream with them:
    ///
    /// - **levels 0, 1, 2, 3**: the selection's octree starts from level 3
    ///   (`streaming::ROOT_LEVEL`), the far terrain's hole moves a level-3
    ///   node at a time, and the morph has four bands;
    /// - **each radius at least [`least_radius`] past the one inside it**,
    ///   so neighbouring nodes differ by one level at most -- what leaving
    ///   covered border faces out relies on (`cubara_world::node`);
    /// - **the last ring ends at the game's reach**: this flag moves where
    ///   detail changes, not how far the voxels go;
    /// - **every level that morphs keeps a band**
    ///   (`cubara_world::morph::morph_bands`): a ring too thin for one
    ///   would swap with nothing to hide it, and measure something the
    ///   game never draws.
    pub fn new(rings: [(u32, i32); RINGS]) -> Result<Self, RingsError> {
        if rings
            .iter()
            .enumerate()
            .any(|(k, &(level, _))| level != k as u32)
        {
            return Err(RingsError::Levels);
        }
        let mut inner = 0;
        for &(level, radius) in &rings {
            let least = least_radius(level, inner);
            if radius < least {
                return Err(RingsError::Spacing {
                    level,
                    radius,
                    least,
                });
            }
            inner = radius;
        }
        let reach = Self::GAME.reach_chunks();
        if inner != reach {
            return Err(RingsError::Reach {
                radius: inner,
                reach,
            });
        }
        let bands = morph_bands(&rings, VERTICAL_LOD_SQUASH);
        let mut morphing = MORPH_LEVELS;
        if let Some(level) = morphing.find(|&l| bands[l as usize].is_none()) {
            return Err(RingsError::NoBand { level });
        }
        Ok(Self(rings))
    }

    /// `0:10,1:18,2:32,3:64` as a schedule, or why not. Nothing is
    /// defaulted: a typo must not silently measure the game's rings.
    pub fn parse(text: &str) -> Result<Self, RingsError> {
        let mut rings = [(0u32, 0i32); RINGS];
        let mut parts = text.split(',');
        for slot in &mut rings {
            let part = parts.next().ok_or(RingsError::Levels)?;
            let malformed = || RingsError::Malformed(part.to_string());
            let (level, radius) = part.split_once(':').ok_or_else(malformed)?;
            *slot = (
                level.parse().map_err(|_| malformed())?,
                radius.parse().map_err(|_| malformed())?,
            );
        }
        if parts.next().is_some() {
            return Err(RingsError::Levels);
        }
        Self::new(rings)
    }

    /// The schedule `args` ask for: `--ring-schedule S`'s, or none when the
    /// flag is absent ([`at`](Self::at)). An error for a flag with no value
    /// or one [`parse`](Self::parse) refuses.
    pub fn of_args(args: &[String]) -> Result<Option<Self>, String> {
        let Some(i) = args.iter().position(|a| a == "--ring-schedule") else {
            return Ok(None);
        };
        let text = args.get(i + 1).ok_or(
            "--ring-schedule needs LEVEL:RADIUS for levels 0 to 3, e.g. 0:10,1:18,2:32,3:64",
        )?;
        Self::parse(text)
            .map(Some)
            .map_err(|e| format!("--ring-schedule {text}: {e}"))
    }

    /// The rings as the selection takes them.
    pub fn schedule(&self) -> &RingSchedule {
        &self.0
    }

    /// How far the voxels reach, in chunks: the last ring's radius.
    pub fn reach_chunks(&self) -> i32 {
        self.0[RINGS - 1].1
    }
}

impl fmt::Display for Rings {
    /// The flag's own form, so a line that prints a schedule can be pasted
    /// back.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (k, (level, radius)) in self.0.iter().enumerate() {
            let comma = if k == 0 { "" } else { "," };
            write!(f, "{comma}{level}:{radius}")?;
        }
        Ok(())
    }
}

/// The least radius, in chunks, of the level-`level` ring outside a ring
/// of radius `inner` (0 for level 0: at least one chunk).
///
/// **Derived**: a level-`level` node is split when its nearest chunk is
/// within the finer ring, so the finer level reaches up to one such node
/// -- `2^level` chunks, its diagonal `sqrt 2` times that -- past `inner`.
/// A level-`level + 1` node stays whole only while its nearest chunk is
/// beyond this ring; two node widths of room keeps it clear of that reach,
/// so no node meets one two levels finer.
pub fn least_radius(level: u32, inner: i32) -> i32 {
    match level {
        0 => 1,
        _ => inner + (2 << level),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_voxel::ChunkCoord;
    use cubara_world::node::{desired_nodes_3d, NodeKey};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// Without the flag, the rings of the quality: level 0 far out where the
    /// machine has the frames, as near as ever at Low. With it, the flag's at
    /// every quality.
    #[test]
    fn the_rings_follow_the_quality_unless_the_flag_names_them() {
        let none = Rings::of_args(&args(&["cubara", "--no-morph"])).unwrap();
        assert_eq!(none, None);
        let named = Rings::parse("0:12,1:20,2:34,3:64").unwrap();
        for quality in FarQuality::BEST_FIRST {
            let wide =
                Rings::WIDE_IN_THE_GAME && matches!(quality, FarQuality::High | FarQuality::Medium);
            let expected = if wide { Rings::WIDE } else { Rings::GAME };
            assert_eq!(Rings::at(quality, none), expected, "{quality:?}");
            assert_eq!(Rings::at(quality, Some(named)), named, "{quality:?}");
        }
        assert_eq!(Rings::GAME.schedule(), DEFAULT_RING_SCHEDULE);
        for rings in [Rings::GAME, Rings::WIDE] {
            assert_eq!(Rings::new(rings.0), Ok(rings));
        }
    }

    /// The flag's value is read level by level, and a schedule prints as
    /// the text that parses back to it.
    #[test]
    fn a_schedule_parses_and_prints_as_the_flags_text() {
        let text = "0:16,1:24,2:38,3:64";
        let rings = Rings::of_args(&args(&["cubara", "--ring-schedule", text]))
            .unwrap()
            .expect("the flag names some");
        assert_eq!(rings.schedule(), &[(0, 16), (1, 24), (2, 38), (3, 64)]);
        assert_eq!(rings.to_string(), text);
        assert_eq!(rings.reach_chunks(), 64);
        assert_eq!(Rings::GAME.to_string(), "0:10,1:18,2:32,3:64");
    }

    /// Malformed text is refused, each for its own reason -- never read as
    /// the game's schedule.
    #[test]
    fn malformed_schedules_are_refused() {
        let malformed = |part: &str| Err(RingsError::Malformed(part.to_string()));
        assert_eq!(Rings::parse(""), malformed(""));
        assert_eq!(Rings::parse("10,18,32,64"), malformed("10"));
        assert_eq!(Rings::parse("0:10,1:x,2:32,3:64"), malformed("1:x"));
        assert_eq!(Rings::parse("0:10,1:18.5,2:32,3:64"), malformed("1:18.5"));
        assert_eq!(Rings::parse("0:10,-1:18,2:32,3:64"), malformed("-1:18"));
        // Too few, too many, out of order, a level skipped.
        assert_eq!(Rings::parse("0:10,1:18,2:32"), Err(RingsError::Levels));
        assert_eq!(
            Rings::parse("0:10,1:18,2:32,3:64,4:128"),
            Err(RingsError::Levels)
        );
        assert_eq!(Rings::parse("1:18,0:10,2:32,3:64"), Err(RingsError::Levels));
        assert_eq!(Rings::parse("0:10,1:18,2:32,4:64"), Err(RingsError::Levels));
        // The flag with nothing after it.
        assert!(Rings::of_args(&args(&["cubara", "--ring-schedule"])).is_err());
        let refused = Rings::of_args(&args(&["cubara", "--ring-schedule", "0:10"])).unwrap_err();
        assert!(refused.contains("--ring-schedule 0:10"), "{refused}");
    }

    /// Rings too close together, a reach that is not the game's and a ring
    /// with no room for its morph are refused.
    #[test]
    fn schedules_the_game_cannot_stream_are_refused() {
        assert_eq!(
            Rings::parse("0:0,1:18,2:32,3:64"),
            Err(RingsError::Spacing {
                level: 0,
                radius: 0,
                least: 1
            })
        );
        // Level 1 needs 4 chunks past level 0; 13 is 3.
        assert_eq!(
            Rings::parse("0:10,1:13,2:32,3:64"),
            Err(RingsError::Spacing {
                level: 1,
                radius: 13,
                least: 14
            })
        );
        // Radii that do not grow at all.
        assert!(matches!(
            Rings::parse("0:20,1:18,2:32,3:64"),
            Err(RingsError::Spacing { level: 1, .. })
        ));
        assert_eq!(
            Rings::parse("0:10,1:18,2:32,3:48"),
            Err(RingsError::Reach {
                radius: 48,
                reach: 64
            })
        );
        assert_eq!(
            Rings::parse("0:10,1:18,2:32,3:80"),
            Err(RingsError::Reach {
                radius: 80,
                reach: 64
            })
        );
        // Spaced for the nodes, but level 1's band would start (160 + 64 =
        // 224 blocks) where it must end (16 * 14 - 32 = 192).
        assert_eq!(
            Rings::parse("0:10,1:14,2:32,3:64"),
            Err(RingsError::NoBand { level: 1 })
        );
    }

    /// The least radius is one chunk for level 0 and two of the level's
    /// node widths past the ring inside it after that.
    #[test]
    fn the_least_radius_is_two_node_widths_past_the_ring_inside() {
        assert_eq!(least_radius(0, 0), 1);
        assert_eq!(least_radius(1, 10), 14);
        assert_eq!(least_radius(2, 18), 26);
        assert_eq!(least_radius(3, 32), 48);
    }

    /// The level of the node holding each chunk of `nodes` that lies in
    /// the layer of chunks `keep` says -- one slab of the selection, since
    /// all of it is two million chunks.
    fn levels_by_chunk(
        nodes: &[NodeKey],
        keep: impl Fn([i32; 3]) -> bool,
    ) -> std::collections::HashMap<[i32; 3], u32> {
        let mut map = std::collections::HashMap::new();
        for n in nodes {
            let o = n.chunk_origin();
            let e = n.extent_chunks();
            for x in 0..e {
                for y in 0..e {
                    for z in 0..e {
                        let chunk = [o.x + x, o.y + y, o.z + z];
                        if keep(chunk) {
                            let prev = map.insert(chunk, n.level);
                            assert_eq!(prev, None, "a chunk is in one node");
                        }
                    }
                }
            }
        }
        map
    }

    /// **What [`Rings::new`]'s spacing rule is for**: in a schedule it
    /// accepts, no chunk's node is more than one level from a neighbouring
    /// chunk's -- across the eye's layer and up a wall through it, with
    /// the game's squash. The tightest schedule the rules allow, and the
    /// ones measured for #492.
    #[test]
    fn accepted_schedules_keep_neighbours_within_one_level() {
        // Level 1 at 10 + 4 leaves no band; 17 does. Level 2 likewise.
        let tight = Rings::parse("0:10,1:17,2:28,3:64").unwrap();
        let measured = MEASURED.map(|(_, text)| Rings::parse(text).unwrap());
        for rings in [tight].into_iter().chain(measured) {
            for eye in [ChunkCoord::new(0, 6, 0), ChunkCoord::new(-13, 9, 21)] {
                let nodes = desired_nodes_3d(eye, VERTICAL_LOD_SQUASH, rings.schedule());
                let layer = |c: [i32; 3]| (c[1] - eye.y).abs() <= 2;
                let wall = |c: [i32; 3]| (c[2] - eye.z).abs() <= 2;
                for levels in [
                    levels_by_chunk(&nodes, layer),
                    levels_by_chunk(&nodes, wall),
                ] {
                    assert!(levels.len() > 10_000);
                    for (&[x, y, z], &level) in &levels {
                        for d in [[1, 0, 0], [0, 1, 0], [0, 0, 1]] {
                            if let Some(&beside) = levels.get(&[x + d[0], y + d[1], z + d[2]]) {
                                assert!(
                                    level.abs_diff(beside) <= 1,
                                    "{rings} around {eye:?}: level {level} at ({x}, {y}, {z}) \
                                     beside level {beside}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// The schedules #492's table was measured with: level 0 to 10 (the
    /// game's), 12, 16 and 20 chunks, levels 1 and 2 moved out with it by
    /// the widths the game's rings have (8 and 14 chunks), the reach kept.
    const MEASURED: [(i32, &str); 4] = [
        (10, "0:10,1:18,2:32,3:64"),
        (12, "0:12,1:20,2:34,3:64"),
        (16, "0:16,1:24,2:38,3:64"),
        (20, "0:20,1:28,2:42,3:64"),
    ];

    /// The measured schedules are ones the flag accepts, each with level
    /// 0 where its name says and the game's ring widths outside it.
    #[test]
    fn the_measured_schedules_are_accepted() {
        for (level_0, text) in MEASURED {
            let rings = Rings::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"));
            let s = rings.schedule();
            assert_eq!(s[0].1, level_0);
            assert_eq!(s[1].1 - s[0].1, 8, "{text}");
            assert_eq!(s[2].1 - s[1].1, 14, "{text}");
        }
        assert_eq!(Rings::parse(MEASURED[0].1), Ok(Rings::GAME));
    }
}
