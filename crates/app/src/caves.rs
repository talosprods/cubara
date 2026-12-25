//! `--caves cracks`: the world with the caves along the cracks in its rock
//! (`docs/CAVES.md`), before the game has them. With `--screenshot`, with the
//! benchmarks that draw or make still land, and for the window with a test world
//! (`--world <dir>`). It goes with that design's step 5.

use cubara_world::World;

/// Whether the command line asks for them.
pub fn asked_for(args: &[String]) -> Result<bool, String> {
    let Some(i) = args.iter().position(|a| a == "--caves") else {
        return Ok(false);
    };
    match args.get(i + 1).map(String::as_str) {
        Some("cracks") => Ok(true),
        _ => Err("--caves takes one word: --caves cracks".into()),
    }
}

/// An unedited world of the game's own seed, with them or without.
pub fn world(cracks: bool) -> World {
    // A tool of the pictures, not for main: a seed for a picture of a place found by a test.
    let world = match std::env::var("CUBARA_SHOT_SEED")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        Some(seed) => World::with_seed(seed),
        None => World::new(),
    };
    if cracks {
        world.with_cracks()
    } else {
        world
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A word it does not know is refused: a picture of the other caves would look
    /// like an answer.
    #[test]
    fn the_flag_takes_one_word() {
        let asked = |list: &[&str]| {
            let args: Vec<String> = list.iter().map(|s| s.to_string()).collect();
            asked_for(&args)
        };
        assert_eq!(asked(&["cubara", "--screenshot", "a.png"]), Ok(false));
        assert_eq!(asked(&["cubara", "--caves", "cracks"]), Ok(true));
        assert!(asked(&["cubara", "--caves"]).is_err());
        assert!(asked(&["cubara", "--caves", "--world"]).is_err());
        assert!(asked(&["cubara", "--caves", "crack"]).is_err());
        assert!(world(true).maps().has_cracks() && !world(false).maps().has_cracks());
    }
}
