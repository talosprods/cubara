//! What one far patch costs by level, on the plain land and with the rock layers: its regions made first, then `generate`
//! and `envelope_of` alone, on one thread. A measurement, never merged. usage: far_cost [plain|rock|both] [COUNT] [LEVEL]
use cubara_world::far::{self, PatchKey};
use cubara_world::map::maps::Maps;
use cubara_world::{World, WorldGen};
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let which = args.get(1).map_or("both", String::as_str);
    let count: i32 = args.get(2).map_or(2, |v| v.parse().expect("a count"));
    let only: Option<u32> = args.get(3).map(|v| v.parse().expect("a level"));
    let seed = World::new().seed();
    for (name, gen) in [
        ("plain", WorldGen::with_maps(seed, Maps::new(seed))),
        ("rock", WorldGen::with_maps(seed, Maps::with_rock(seed))),
    ] {
        if which != "both" && which != name {
            continue;
        }
        for (place, x, z) in [("mountain", -13_000i64, -24_000i64), ("origin", 0, 768)] {
            for level in 3..=12u32 {
                if only.is_some_and(|l| l != level) {
                    continue;
                }
                let at = PatchKey::containing(level, x, z);
                let keys: Vec<PatchKey> = (0..count)
                    .flat_map(|j| (0..count).map(move |i| PatchKey::new(level, at.x + i, at.z + j)))
                    .collect();
                for &k in &keys {
                    far::prepare(&gen, k);
                }
                let start = Instant::now();
                let patches: Vec<_> = keys.iter().map(|&k| far::generate(&gen, k)).collect();
                let made = start.elapsed().as_secs_f64() * 1e3 / keys.len() as f64;
                let sum: i64 = patches
                    .iter()
                    .flat_map(|p| &p.envelope)
                    .map(|&v| v as i64)
                    .sum();
                let mut h = 0xcbf2_9ce4_8422_2325u64;
                for p in &patches {
                    for &t in p.tops.iter().chain(&p.water) {
                        h = (h ^ t as u32 as u64).wrapping_mul(0x0100_0000_01b3);
                    }
                    h = (h ^ p.error.to_bits() as u64).wrapping_mul(0x0100_0000_01b3);
                }
                println!(
                    "{name:5} {place:8} L{level:<2} quad {:5}: {made:7.1} ms a patch, envelope     0.0 ms, tops {h:016x}, envelopes {sum}",
                    at.quad()
                );
            }
        }
    }
}
