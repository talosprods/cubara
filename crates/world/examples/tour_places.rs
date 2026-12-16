//! Scratch, not committed: heights on a lattice, as rows of numbers.
use cubara_world::{map::maps::Maps, WorldGen, DEFAULT_SEED};
fn main() {
    let a: Vec<i32> = std::env::args()
        .skip(1)
        .map(|s| s.parse().unwrap())
        .collect();
    let (cx, cz, half, step, rock) = (a[0], a[1], a[2], a[3], a[4] == 1);
    let g = if rock {
        WorldGen::with_maps(DEFAULT_SEED, Maps::with_rock(DEFAULT_SEED))
    } else {
        WorldGen::new(DEFAULT_SEED)
    };
    let mut z = cz - half;
    while z <= cz + half {
        let mut x = cx - half;
        let mut line = String::new();
        while x <= cx + half {
            line += &format!("{} ", g.surface_height(x, z));
            x += step;
        }
        println!("{line}");
        z += step;
    }
}
