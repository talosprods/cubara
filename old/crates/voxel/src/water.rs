//! Water that moves: which way a face of it runs, how fast and how white, as
//! a water vertex carries it ([`Vertex::with_flow`]), and the numbers of its
//! look that are chosen by eye ([`WaterLook`]). `docs/WATER_FLOW.md`
//! section 7.
//!
//! [`Vertex::with_flow`]: crate::Vertex::with_flow

/// The way of water that stands. The game's still water, a sea or a lake, is
/// drawn as it was before water could run, to the bit.
pub const STILL: u32 = 0;
/// The way of water that falls.
pub const FALLING: u32 = 9;
/// The first of the four ways of water that spreads from the foot of a fall
/// ([`Vertex::with_from_foot`]): of a fall that looks toward +x, +z, -x and
/// -z.
///
/// [`Vertex::with_from_foot`]: crate::Vertex::with_from_foot
pub const SPREADING: u32 = 10;
/// The fastest of the four speeds a face can have ([`WaterLook::speeds`]).
pub const MAX_SPEED: u32 = 3;
/// The most foam a corner of a face can have; 0 is none. It runs evenly over
/// the face from corner to corner, and as a share of this it is the share of
/// the water it covers there.
pub const MAX_FOAM: u32 = 15;
/// The most a corner of a river's top runs ([`Vertex::with_run`]): as water
/// that falls. 0 is as still as a lake.
///
/// [`Vertex::with_run`]: crate::Vertex::with_run
pub const MAX_RUN: u32 = 15;
/// The thinnest water can be at a corner ([`Vertex::with_thin`]); 0 is as
/// thick as a lake at its shore.
///
/// [`Vertex::with_thin`]: crate::Vertex::with_thin
pub const MAX_THIN: u32 = 15;
/// How many lanes there are for a fall's columns ([`Vertex::with_lane`]).
///
/// [`Vertex::with_lane`]: crate::Vertex::with_lane
pub const LANES: u32 = 16;

/// Which way each `flow_dir` runs over the ground, as `[x, z]`: 1 is +x, and
/// they count on toward +z in steps of 45 degrees, the order the river's
/// record counts in (`river_ground::compass`). [`STILL`] and [`FALLING`] run
/// no way over it, and of water that spreads ([`SPREADING`]) it is the way
/// its fall looks. `water.wgsl` holds the same table
/// (`the_shader_runs_the_ways_the_mesher_names`).
///
/// A diagonal is 181/256 along each axis and not the root of a half: short by
/// one part in nine thousand, which nobody can see, and 4,096 blocks of it --
/// the steps the render anchor moves in -- are then a whole number of tiles.
/// With the root, a diagonal river's streaks would jump by a part of a tile
/// each time the anchor moved.
pub const FLOW: [[f32; 2]; 14] = {
    const D: f32 = 181.0 / 256.0;
    [
        [0.0, 0.0],
        [1.0, 0.0],
        [D, D],
        [0.0, 1.0],
        [-D, D],
        [-1.0, 0.0],
        [-D, -D],
        [0.0, -1.0],
        [D, -D],
        [0.0, 0.0],
        [1.0, 0.0],
        [0.0, 1.0],
        [-1.0, 0.0],
        [0.0, -1.0],
    ]
};

/// How long the clock of the running water counts before it starts again, in
/// seconds: at every speed of [`WaterLook::speeds`], a whole number of blocks
/// a second, the water has run a whole number of tiles by then, so the start
/// again is not seen.
pub const CLOCK_SECONDS: f64 = 256.0;

/// What a face of water that runs is a sheet of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sheet {
    /// Water of a river or a brook, its foam on it.
    #[default]
    Water,
    /// The body of a fall: dark, with strands in it.
    Fall,
    /// The strands of a fall that stand a little before its body, and nothing
    /// between them.
    Strands,
    /// The mist at a fall's foot.
    Mist,
}

impl Sheet {
    /// In the order of the numbers a vertex carries for them.
    pub const ALL: [Self; 4] = [Self::Water, Self::Fall, Self::Strands, Self::Mist];
}

/// How moving water looks: the numbers that are chosen from pictures and not
/// derived (`docs/WATER_FLOW.md` section 12.1). The default is the game's;
/// `--water-look` sets a field for one run, to see another beside it.
///
/// State, not a global (`ARCHITECTURE.md` Rule 2): whoever draws water is
/// handed one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterLook {
    /// How many blocks a second each of the four speeds runs. Whole, for
    /// [`CLOCK_SECONDS`].
    pub speeds: [u8; 4],
    /// How far foam is from the water's colour to its own.
    pub foam: f32,
    /// How opaque foam is. It lifts the water's own opacity and never lowers
    /// it.
    pub foam_alpha: f32,
    /// How much foam there must be past the first of it before it is white:
    /// at 1 it never is.
    pub white: f32,
    /// How much foam lies against a bank, and how many texels wide.
    pub edge: f32,
    pub edge_wide: f32,
    /// How much the streaks of a river's water differ from each other.
    pub streaks: f32,
    /// How dark water that falls is between its strands, as a share of a
    /// lake's colour, and how opaque. A river is the nearer to both the more
    /// it runs ([`Vertex::with_run`](crate::Vertex::with_run)).
    pub fall: f32,
    pub fall_alpha: f32,
    /// How opaque water that runs is, whatever lies behind it: dense enough
    /// that a step under the sheet is not read.
    pub run_alpha: f32,
    /// How opaque the strands before it are, and the mist at its foot.
    pub strands: f32,
    pub mist: f32,
    /// How many drops each place throws where water falls or goes over an edge
    /// ([`Splash`](crate::stream::Splash)), up to [`MAX_DROPS`], and how high
    /// the highest goes at the foot of a high fall, in blocks.
    pub drops: u8,
    pub drops_high: f32,
}

/// The most of [`WaterLook::drops`], and of [`WaterLook::drops_high`]: past it
/// a drop would be thrown again before it is down (`drops.wgsl`).
pub const MAX_DROPS: u8 = 16;
pub const MAX_DROPS_HIGH: f32 = 1.5;

impl WaterLook {
    /// The game's.
    pub const GAME: Self = Self {
        speeds: [1, 2, 3, 4],
        foam: 0.75,
        foam_alpha: 0.85,
        white: 0.5,
        edge: 0.6,
        edge_wide: 5.0,
        streaks: 0.24,
        fall: 0.5,
        fall_alpha: 1.0,
        run_alpha: 0.88,
        strands: 0.85,
        mist: 0.5,
        drops: 12,
        drops_high: 0.8,
    };

    /// `--water-look`'s `FIELD=VALUE[,FIELD=VALUE...]`: the game's look with
    /// those fields set.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut look = Self::GAME;
        for part in text.split(',') {
            let (field, value) = part
                .split_once('=')
                .ok_or_else(|| format!("`{part}` is not FIELD=VALUE"))?;
            if field == "speeds" {
                let speeds: Vec<u8> = value.split('/').flat_map(str::parse).collect();
                look.speeds = <[u8; 4]>::try_from(speeds)
                    .ok()
                    .filter(|s| s.iter().all(|v| *v < 16) && value.split('/').count() == 4)
                    .ok_or_else(|| {
                        format!("speeds are four whole numbers under 16, as 1/2/3/4, not `{value}`")
                    })?;
                continue;
            }
            if field == "drops" {
                look.drops = value
                    .parse()
                    .ok()
                    .filter(|n| *n <= MAX_DROPS)
                    .ok_or_else(|| format!("`{part}`: a whole number up to {MAX_DROPS}"))?;
                continue;
            }
            // Texels, up to the block's; blocks; the others are shares.
            let most = match field {
                "edge_wide" => 16.0,
                "drops_high" => MAX_DROPS_HIGH,
                _ => 1.0,
            };
            let field = match field {
                "foam" => &mut look.foam,
                "foam_alpha" => &mut look.foam_alpha,
                "white" => &mut look.white,
                "edge" => &mut look.edge,
                "edge_wide" => &mut look.edge_wide,
                "streaks" => &mut look.streaks,
                "fall" => &mut look.fall,
                "fall_alpha" => &mut look.fall_alpha,
                "run_alpha" => &mut look.run_alpha,
                "strands" => &mut look.strands,
                "mist" => &mut look.mist,
                "drops_high" => &mut look.drops_high,
                _ => {
                    return Err(format!(
                        "no field `{field}`: speeds, foam, foam_alpha, white, edge, edge_wide, \
                         streaks, fall, fall_alpha, run_alpha, strands, mist, drops, drops_high"
                    ))
                }
            };
            *field = match value.parse::<f32>() {
                Ok(v) if (0.0..=most).contains(&v) => v,
                _ => return Err(format!("`{part}`: a number from 0 to {most}")),
            };
        }
        Ok(look)
    }
}

impl Default for WaterLook {
    fn default() -> Self {
        Self::GAME
    }
}

/// The generator's own water in a cell (`docs/WATER_FLOW.md` §7.1): one answer for
/// whoever asks, the rule that moves water as well as what draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GenWater {
    /// The `y` of the highest block of this water over the cell.
    pub top: i32,
    /// How full that block is, in sixteenths: 1 to 16.
    pub fill16: u8,
    /// The way it runs, 1 to 8 as [`FLOW`] counts them; 0 where it stands.
    pub flow: u8,
    /// Whether it is a pool of a river that stands, as on a giant canyon's floor: drawn as
    /// a lake is, but its pools lie in steps, so that it makes no new water.
    pub pool: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight ways a compass has, each as long as the others to what an eye
    /// can tell, 45 degrees on from the last and opposite the fourth from it.
    #[test]
    fn the_eight_ways_go_round_the_compass() {
        assert_eq!((FLOW[1], FLOW[3]), ([1.0, 0.0], [0.0, 1.0]));
        for d in 1..=8 {
            let [x, z] = FLOW[d];
            assert!(((x * x + z * z).sqrt() - 1.0).abs() < 2.0e-4, "{d}");
            let on = FLOW[d % 8 + 1];
            let turned = [x * on[0] + z * on[1], x * on[1] - z * on[0]];
            let half = std::f32::consts::FRAC_1_SQRT_2;
            assert!(turned.iter().all(|c| (c - half).abs() < 1.0e-3), "{d}");
            let across = FLOW[(d + 3) % 8 + 1];
            assert_eq!([across[0] + x, across[1] + z], [0.0, 0.0], "{d}");
        }
        for d in [STILL, FALLING] {
            assert_eq!(FLOW[d as usize], [0.0; 2]);
        }
        // A fall looks along the grid.
        assert_eq!(FLOW[SPREADING as usize..], [1, 3, 5, 7].map(|d| FLOW[d]));
    }

    /// `docs/WATER_FLOW.md` T33: the clock starts again after
    /// [`CLOCK_SECONDS`] and the render anchor moves in steps of 4,096
    /// blocks, and at neither does the tile move by part of itself.
    #[test]
    fn the_scroll_wraps_without_a_step() {
        let whole = |tiles: f64| tiles.fract() == 0.0;
        for speeds in [WaterLook::GAME.speeds, [1, 1, 1, 1], [2, 2, 3, 15]] {
            for speed in speeds {
                assert!(whole(CLOCK_SECONDS * f64::from(speed)), "{speed}");
            }
        }
        for (d, [x, z]) in FLOW.into_iter().enumerate() {
            for (dx, dz) in [(4096.0, 0.0), (0.0, 4096.0), (4096.0, -8192.0)] {
                let (x, z) = (f64::from(x), f64::from(z));
                // Along the way it runs, and across it.
                assert!(whole(x * dx + z * dz) && whole(x * dz - z * dx), "{d}");
            }
        }
    }

    #[test]
    fn a_look_is_the_games_with_the_fields_that_were_named() {
        let game = WaterLook::GAME;
        assert_eq!(WaterLook::default(), game);
        let set = |text| WaterLook::parse(text).unwrap();
        assert_eq!(
            set(
                "speeds=1/1/1/1,foam=0.1,foam_alpha=0.2,white=0.3,edge=0.4,edge_wide=7,streaks=0.5"
            ),
            WaterLook {
                speeds: [1; 4],
                foam: 0.1,
                foam_alpha: 0.2,
                white: 0.3,
                edge: 0.4,
                edge_wide: 7.0,
                streaks: 0.5,
                ..game
            }
        );
        assert_eq!(
            set("fall=0.1,fall_alpha=0.2,strands=0.3,mist=0.4,drops=16,drops_high=1.5"),
            WaterLook {
                fall: 0.1,
                fall_alpha: 0.2,
                strands: 0.3,
                mist: 0.4,
                drops: 16,
                drops_high: 1.5,
                ..game
            }
        );
        for bad in [
            "",
            "foam",
            "foam=2",
            "foam=NaN",
            "edge_wide=17",
            "speeds=1/2/3",
            "speeds=1/2/x/3/4",
            "speeds=1/2/3/16",
            "waves=1",
            "drops=17",
            "drops=1.5",
            "drops_high=1.6",
            "foam=0.5,",
        ] {
            assert!(WaterLook::parse(bad).is_err(), "`{bad}`");
        }
    }
}
