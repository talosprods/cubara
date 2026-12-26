//! `CUBARA_TRY`: ways of drawing a frame that are being weighed against each other (#365),
//! measured by turns on the scene of `--bench gate`. For the time being: a way that is chosen
//! becomes the game's, and its switch goes.
//!
//! `CUBARA_TRY="old/game/game,no-far-trees"` measures three: a list of switches each, with
//! `game` for none of them.

use cubara_render::far_trees::Drawn;
use cubara_render::TreesDrawn;

/// The parts of a frame left out, to learn what each costs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    pub near: bool,
    pub near_trees: bool,
    pub far: bool,
    pub far_trees: bool,
}

/// One way of drawing the frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Try {
    pub name: String,
    pub far_trees: Drawn,
    pub near_trees: TreesDrawn,
    pub left_out: LeftOut,
}

impl Try {
    fn parse(name: &str) -> Result<Self, String> {
        let mut out = Self {
            name: name.to_string(),
            far_trees: Drawn::GAME,
            near_trees: TreesDrawn::GAME,
            left_out: LeftOut::default(),
        };
        // As they were drawn before #365: every face of a model, its haze by the pixel.
        const OLD_NEAR: TreesDrawn = TreesDrawn {
            toward_the_eye: false,
            haze_at_corners: false,
        };
        for switch in name.split(',') {
            match switch.trim() {
                "game" => {}
                // As it was drawn before #365: all of the ways below together.
                "old" => {
                    out.far_trees = Drawn {
                        in_view: false,
                        corners: false,
                    };
                    out.near_trees = OLD_NEAR;
                }
                "all-round" => out.far_trees.in_view = false,
                "own-corners" => out.far_trees.corners = false,
                "old-near-trees" => out.near_trees = OLD_NEAR,
                "all-faces" => out.near_trees.toward_the_eye = false,
                "pixel-haze" => out.near_trees.haze_at_corners = false,
                "no-near" => out.left_out.near = true,
                "no-near-trees" => out.left_out.near_trees = true,
                "no-far" => out.left_out.far = true,
                "no-far-trees" => out.left_out.far_trees = true,
                other => return Err(format!("CUBARA_TRY: no switch is called {other:?}")),
            }
        }
        Ok(out)
    }
}

/// What a run measures by turns: nothing, for the bench as ever.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tries {
    pub each: Vec<Try>,
    pub turns: usize,
}

impl Tries {
    /// Of the value of `CUBARA_TRY`, if there is one, each measured `turns` times.
    pub fn of(asked: Option<&str>, turns: usize) -> Result<Self, String> {
        let each = asked.map(|asked| asked.split('/').map(Try::parse).collect());
        Ok(Self {
            each: each.transpose()?.unwrap_or_default(),
            turns: turns.max(1),
        })
    }

    /// What was measured, a line a way: every frame rate as it came out, the one in the
    /// middle, and the milliseconds a frame it takes more than the first way does.
    pub fn lines(&self, rates: &[Vec<f64>]) -> Vec<String> {
        let middle = |rates: &[f64]| {
            let mut sorted = rates.to_vec();
            sorted.sort_by(f64::total_cmp);
            sorted[sorted.len() / 2]
        };
        let first = rates.first().map(|rates| 1000.0 / middle(rates));
        let line = |(way, rates): (&Try, &Vec<f64>)| {
            let each: Vec<String> = rates.iter().map(|fps| format!("{fps:.0}")).collect();
            let (fps, ms) = (middle(rates), 1000.0 / middle(rates));
            let more = ms - first.unwrap_or(ms);
            format!(
                "{}: {} FPS, middle {fps:.0} = {ms:.3} ms ({more:+.3})",
                way.name,
                each.join(" / ")
            )
        };
        self.each.iter().zip(rates).map(line).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ways_asked_for_are_read_by_name() {
        assert_eq!(
            Tries::of(None, 3),
            Ok(Tries {
                each: vec![],
                turns: 3
            })
        );
        let tries = Tries::of(Some("old/game/own-corners,no-far"), 0).expect("ways");
        assert_eq!(tries.turns, 1);
        let [old, game, last] = &tries.each[..] else {
            panic!("{} ways", tries.each.len());
        };
        let drawn = |in_view, corners| Drawn { in_view, corners };
        assert_eq!(old.far_trees, drawn(false, false));
        assert_eq!(
            (game.far_trees, game.left_out),
            (Drawn::GAME, LeftOut::default())
        );
        assert_eq!(last.far_trees, drawn(true, false));
        let near = |way: &str| Try::parse(way).expect("a way").near_trees;
        let own = |toward_the_eye, haze_at_corners| TreesDrawn {
            toward_the_eye,
            haze_at_corners,
        };
        assert_eq!(near("game"), own(true, true));
        assert_eq!(near("all-faces"), own(false, true));
        assert_eq!(near("pixel-haze"), own(true, false));
        assert_eq!(near("old-near-trees"), own(false, false));
        assert_eq!(old.near_trees, own(false, false));
        assert!(last.left_out.far && !last.left_out.far_trees);
        assert!(Tries::of(Some("game/fast"), 3).is_err());
    }

    #[test]
    fn a_line_says_every_rate_and_the_middle_one() {
        let tries = Tries::of(Some("old/game"), 3).expect("ways");
        let lines = tries.lines(&[vec![900.0, 1000.0, 990.0], vec![1250.0, 1240.0, 1260.0]]);
        assert_eq!(
            lines[0],
            "old: 900 / 1000 / 990 FPS, middle 990 = 1.010 ms (+0.000)"
        );
        assert_eq!(
            lines[1],
            "game: 1250 / 1240 / 1260 FPS, middle 1250 = 0.800 ms (-0.210)"
        );
    }
}
