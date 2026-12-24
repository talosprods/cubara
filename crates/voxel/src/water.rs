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
/// The fastest of the four speeds a face can have ([`WaterLook::speeds`]).
pub const MAX_SPEED: u32 = 3;
/// The whitest of the four foams a face can have: 0 is none.
pub const MAX_FOAM: u32 = 3;

/// Which way each `flow_dir` runs over the ground, as `[x, z]`: 1 is +x, and
/// they count on toward +z in steps of 45 degrees, the order the river's
/// record counts in (`river_ground::compass`). [`STILL`] and [`FALLING`] run
/// no way over it. `water.wgsl` holds the same table
/// (`the_shader_runs_the_ways_the_mesher_names`).
///
/// A diagonal is 181/256 along each axis and not the root of a half: short by
/// one part in nine thousand, which nobody can see, and 4,096 blocks of it --
/// the steps the render anchor moves in -- are then a whole number of tiles.
/// With the root, a diagonal river's streaks would jump by a part of a tile
/// each time the anchor moved.
pub const FLOW: [[f32; 2]; 10] = {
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
    ]
};

/// How long the clock of the running water counts before it starts again, in
/// seconds: at every speed of [`WaterLook::speeds`], a whole number of blocks
/// a second, the water has run a whole number of tiles by then, so the start
/// again is not seen.
pub const CLOCK_SECONDS: f64 = 256.0;

/// The tile water that runs is drawn with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlowTile {
    /// Streaks along the way it runs.
    #[default]
    Streaks,
    /// The same, with more contrast.
    Strong,
    /// The still water's own tile, moving. It is so even that almost nothing
    /// is seen of it. Foam is on the first's.
    Still,
}

impl FlowTile {
    /// The tile's textures, one for each foam a face can have, or `None` for
    /// the water block's own. All three are the same streaks; their alpha is
    /// where foam lies, from a few of the streaks to nearly all of the tile.
    /// A face without foam wears the first and does not ask.
    pub fn textures(self) -> Option<[&'static str; MAX_FOAM as usize]> {
        match self {
            Self::Streaks => Some(["water_flow_1", "water_flow_2", "water_flow_3"]),
            Self::Strong => Some([
                "water_flow_strong_1",
                "water_flow_strong_2",
                "water_flow_strong_3",
            ]),
            Self::Still => None,
        }
    }

    /// Every texture that is a tile's and no block's.
    pub fn all_textures() -> impl Iterator<Item = &'static str> {
        [Self::Streaks, Self::Strong, Self::Still]
            .into_iter()
            .filter_map(Self::textures)
            .flatten()
    }
}

/// How moving water looks: the numbers and tiles that are chosen from
/// pictures and not derived (`docs/WATER_FLOW.md` section 12.1, where each
/// has its variants). The default is the game's; `--water-look` sets a field
/// for one run, to see another beside it.
///
/// State, not a global (`ARCHITECTURE.md` Rule 2): whoever draws water is
/// handed one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterLook {
    /// How many blocks a second each of the four speeds runs. Whole, for
    /// [`CLOCK_SECONDS`].
    pub speeds: [u8; 4],
    pub tile: FlowTile,
    /// How white foam is: the share of its own colour in the water's, 0 to 1.
    pub foam_mix: f32,
    /// How opaque foam is, 0 to 1: it lifts the water's own opacity and never
    /// lowers it.
    pub foam_alpha: f32,
    /// How opaque a sheet of falling water is, whatever stands behind it: the
    /// one side of it that is seen, since its inside is not drawn. `None` is
    /// the sea's rule, by the way the view runs through to what is behind:
    /// right for a sea over its bed, and for a sheet a block thick solid
    /// against the sky.
    pub fall_alpha: Option<f32>,
}

impl WaterLook {
    /// The game's.
    pub const GAME: Self = Self {
        speeds: [1, 2, 3, 4],
        tile: FlowTile::Streaks,
        // 0.85 was too white, seen running (the owner).
        foam_mix: 0.6,
        foam_alpha: 0.9,
        // The sea's at its shore.
        fall_alpha: Some(0.65),
    };

    /// `--water-look`'s `FIELD=VALUE[,FIELD=VALUE...]`: the game's look with
    /// those fields set.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut look = Self::GAME;
        for part in text.split(',') {
            let (field, value) = part
                .split_once('=')
                .ok_or_else(|| format!("`{part}` is not FIELD=VALUE"))?;
            let share = || match value.parse::<f32>() {
                Ok(v) if (0.0..=1.0).contains(&v) => Ok(v),
                _ => Err(format!("{field} is a number from 0 to 1, not `{value}`")),
            };
            match field {
                "speeds" => {
                    let speeds: Vec<u8> = value.split('/').flat_map(str::parse).collect();
                    look.speeds = <[u8; 4]>::try_from(speeds)
                        .ok()
                        .filter(|s| s.iter().all(|v| *v < 16) && value.split('/').count() == 4)
                        .ok_or_else(|| {
                            format!(
                                "speeds are four whole numbers under 16, as 1/2/3/4, not `{value}`"
                            )
                        })?;
                }
                "tile" => {
                    look.tile = match value {
                        "streaks" => FlowTile::Streaks,
                        "strong" => FlowTile::Strong,
                        "still" => FlowTile::Still,
                        _ => {
                            return Err(format!("tile is streaks, strong or still, not `{value}`"))
                        }
                    }
                }
                "foam_mix" => look.foam_mix = share()?,
                "foam_alpha" => look.foam_alpha = share()?,
                "fall_alpha" if value == "sea" => look.fall_alpha = None,
                "fall_alpha" => look.fall_alpha = Some(share()?),
                _ => {
                    return Err(format!(
                        "no field `{field}`: speeds, tile, foam_mix, foam_alpha, fall_alpha"
                    ))
                }
            }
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
        assert_eq!(set("speeds=1/1/1/1").speeds, [1; 4], "every field is read");
        assert_eq!(set("tile=strong").tile, FlowTile::Strong);
        assert_eq!(set("tile=still").tile, FlowTile::Still);
        assert_eq!(set("tile=streaks"), game);
        assert_eq!(set("fall_alpha=sea").fall_alpha, None);
        assert_eq!(
            set("foam_mix=0.85,foam_alpha=1,fall_alpha=0.41"),
            WaterLook {
                foam_mix: 0.85,
                foam_alpha: 1.0,
                fall_alpha: Some(0.41),
                ..game
            }
        );
        for bad in [
            "",
            "foam_mix",
            "foam_mix=2",
            "foam_mix=NaN",
            "foam_alpha=sea",
            "tile=blue",
            "speeds=1/2/3",
            "speeds=1/2/x/3/4",
            "speeds=1/2/3/16",
            "waves=1",
            "foam_mix=0.5,",
        ] {
            assert!(WaterLook::parse(bad).is_err(), "`{bad}`");
        }
    }
}
