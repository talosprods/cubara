//! Scratch: a map of heights and water round a place. Not committed.
use cubara_world::{WorldGen, DEFAULT_SEED};
fn main() {
    let a: Vec<i32> = std::env::args()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    let (x, z, r) = (a[0], a[1], a[2]);
    let g = WorldGen::new(DEFAULT_SEED);
    let tile = g.tiled([x - r, z - r], [x + r, z + r]);
    for dz in (-r..=r).step_by(2) {
        let mut line = String::new();
        for dx in (-r..=r).step_by(2) {
            let c = tile.column(x + dx, z + dz);
            line += &match c.water_top {
                Some(w) => format!("~{:<4}", w),
                None => format!("{:<5}", c.surface),
            };
        }
        println!("{line}");
    }
}
