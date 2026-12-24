//! A cut through the rock layers, as a picture (`docs/ROCK_LAYERS.md`): the rock
//! of every block of an upright plane, one pixel a block, up is up. No ground, no
//! caves and no ore: the rock alone.
//!
//! ```text
//! cargo run --release -p cubara-world --example rock_cut -- <seed> <x> <y> <z> <width> <height> <file.ppm>
//! ```
//! `<x> <y> <z>` is the lowest corner in the west; the cut runs to the east. The
//! share of each rock in it goes to standard output.

use cubara_voxel::rock::ROCKS;
use cubara_world::layers::Layers;
use cubara_world::map::rock::Stack;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    assert_eq!(a.len(), 7, "<seed> <x> <y> <z> <width> <height> <file.ppm>");
    let seed: u64 = a[0].parse().expect("a seed");
    let n: Vec<i32> = a[1..6].iter().map(|v| v.parse().expect("blocks")).collect();
    let [x0, y0, z, w, h] = n[..] else {
        unreachable!("five numbers");
    };
    let layers = Layers::new(&Stack::new(seed, false), seed);
    let mut picture = format!("P6\n{w} {h}\n255\n").into_bytes();
    let mut blocks = [0u32; ROCKS.len()];
    for y in (y0..y0 + h).rev() {
        for x in x0..x0 + w {
            let rock = layers.rock_at(x, y, z);
            blocks[rock] += 1;
            picture.extend(ROCKS[rock].srgb);
        }
    }
    std::fs::write(&a[6], picture).expect("write the picture");
    for (rock, n) in ROCKS.iter().zip(blocks) {
        let share = 100.0 * f64::from(n) / f64::from(w * h);
        println!("{:14} {share:5.1}%", rock.block);
    }
}
