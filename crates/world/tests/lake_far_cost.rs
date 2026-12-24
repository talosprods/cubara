//! What a lake costs a far patch (the lakes' half of #355, `docs/PHASE3_ARCHITECTURE.md`
//! section 12.25): a measurement, so ignored in CI and run in a release build.
//!
//! ```text
//! cargo test --release -p cubara-world --test lake_far_cost -- --ignored --nocapture
//! ```

use std::time::Instant;

use cubara_world::far::{self, PatchKey};
use cubara_world::map::cache::RegionKey;
use cubara_world::map::maps::Maps;
use cubara_world::{WorldGen, CONTINENT_SEED_MIX};

#[test]
#[ignore = "a measurement; prints its table"]
fn what_a_lake_costs_a_far_patch() {
    let seed = 1000u64;
    let on = WorldGen::with_maps(seed ^ CONTINENT_SEED_MIX, Maps::with_lakes(seed));
    let off = WorldGen::with_maps(seed ^ CONTINENT_SEED_MIX, Maps::new(seed));
    let mut lakes = Vec::new();
    for rz in -1..=1 {
        for rx in -1..=1 {
            for l in on.maps().made(RegionKey::new(0, rx, rz)).lakes.iter() {
                if l.level == 0 && !l.dry {
                    lakes.push(*l);
                }
            }
        }
    }
    lakes.sort_by(|a, b| b.r.total_cmp(&a.r));
    let l = lakes[0];
    let median = |gen: &WorldGen, key: PatchKey| {
        far::prepare(gen, key);
        far::generate(gen, key);
        let mut t: Vec<f64> = (0..7)
            .map(|_| {
                let t0 = Instant::now();
                far::generate(gen, key);
                t0.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        t.sort_by(f64::total_cmp);
        t[3]
    };
    println!("far patch build, ms (median of 7): quad, lakes on over the lake, lakes off, lakes on far from any lake");
    for level in 3..=9u32 {
        let key = PatchKey::containing(level, l.x as i64, l.z as i64);
        let dry = PatchKey::containing(level, 4_000_000, 4_000_000);
        println!(
            "quad {:5}: {:8.2} {:8.2} {:8.2}",
            key.quad(),
            median(&on, key),
            median(&off, key),
            median(&on, dry)
        );
    }
}
