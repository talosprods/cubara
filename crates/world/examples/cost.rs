//! Throwaway: what the maps cost, map level by map level.
use cubara_world::map::maps::Maps;
use std::time::Instant;
fn main() {
    for seed in std::env::args().skip(1).map(|s| s.parse::<u64>().unwrap()) {
        let maps = Maps::for_the_game(seed);
        let mut line = format!("maps {seed}:");
        for level in 0..4 {
            let t = Instant::now();
            maps.view(level, [-1, -1], [0, 0]);
            line += &format!(" level {level} {} ms,", t.elapsed().as_millis());
        }
        let t = Instant::now();
        for k in 0..16 {
            let (x, z) = (5_000 + 2_048 * (k % 4), 5_000 + 2_048 * (k / 4));
            maps.view(3, [x, z], [x, z]);
        }
        line += &format!(" then {} ms a region of level 3,", t.elapsed().as_millis() / 16);
        let (t, mut sum) = (Instant::now(), 0i64);
        for k in 0..20_000 {
            sum += i64::from(maps.ground(5_000 + (k * 37) % 4_000, 5_000 + (k * 91) % 4_000));
        }
        line += &format!(" {:.1} us a single read,", t.elapsed().as_micros() as f64 / 2e4);
        let v = maps.view(3, [5_000, 5_000], [9_000, 9_000]);
        let t = Instant::now();
        for k in 0..20_000 {
            sum += i64::from(v.ground(5_000 + (k * 37) % 4_000, 5_000 + (k * 91) % 4_000));
        }
        println!("{line} {:.2} us in a view ({sum})", t.elapsed().as_micros() as f64 / 2e4);
    }
}
