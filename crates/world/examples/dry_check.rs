//! Scratch: how many river pieces lie within `r` blocks of each candidate. Not committed.
use cubara_world::hydro::{Hydro, Near};
use cubara_world::map::maps::Maps;
use cubara_world::DEFAULT_SEED;
fn main() {
    let a: Vec<f64> = std::env::args()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    let r = a[0];
    let hydro = Hydro::new(Maps::new(DEFAULT_SEED));
    let mut near = Near::default();
    for c in a[1..].chunks(2) {
        hydro.near_area([c[0] - r, c[1] - r], [c[0] + r, c[1] + r], 0, &mut near);
        let n: usize = near.pieces().map(|(_, p)| p.len()).sum();
        println!("({}, {}) r {r}: {} piece points", c[0], c[1], n);
    }
}
