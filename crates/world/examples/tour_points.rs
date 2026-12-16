//! Scratch, not committed: the ground under each `x z` line of the input, with rock.
use cubara_world::{map::maps::Maps, WorldGen, DEFAULT_SEED};
fn main() {
    let g = WorldGen::with_maps(DEFAULT_SEED, Maps::with_rock(DEFAULT_SEED));
    for line in std::io::stdin().lines() {
        let l = line.unwrap();
        let v: Vec<i32> = l.split_whitespace().map(|s| s.parse().unwrap()).collect();
        println!("{}", g.surface_height(v[0], v[1]));
    }
}
