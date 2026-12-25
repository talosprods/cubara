//! Throwaway: what a player sees of the summits from where a world starts.
//! cargo run --release -p cubara-server --example start_sight -- <seed>...
use cubara_server::Server;
use cubara_world::map::maps::{Maps, View};
use cubara_world::map::steepness::Steepness;
use cubara_world::map::summits::Summit;

fn world_with_seed(seed: u64) -> Server {
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-spawn-fixture"));
    s.new_world(seed);
    s
}

/// How clear the summit `s` stands from an eye at `(x, z)`: the angle its top stands over the
/// eye, and how far the skyline falls on both sides within 15 degrees; `None` if it is hidden.
fn clear(near: &View, far: &View, x: f64, z: f64, s: &Summit, top: f64) -> Option<(f64, f64)> {
    let g = |x: f64, z: f64, d: f64| {
        let v = if d < 4000.0 { near } else { far };
        (v.ground_lod(x as i32, z as i32) as f64 / 256.0).max(0.0)
    };
    let eye = g(x, z, 0.0) + 2.6;
    let (dx, dz) = (s.x - x, s.z - z);
    let away = dx.hypot(dz);
    let at = dz.atan2(dx);
    let line = |off: f64, to: f64| {
        let (sn, c) = (at + off.to_radians()).sin_cos();
        let (mut best, mut d) = (-90.0f64, 24.0);
        while d < to {
            best = best.max((g(x + d * c, z + d * sn, d) - eye).atan2(d).to_degrees());
            d *= 1.015;
        }
        best
    };
    let up = (top - eye).atan2(away).to_degrees();
    if line(0.0, away - 500.0) > up - 0.15 {
        return None;
    }
    let fall = [1.0, -1.0].map(|side| {
        let mut low = up;
        for k in 1..=30 {
            let o = line(side * 0.5 * k as f64, 30_000.0);
            if o > up {
                break;
            }
            low = low.min(o);
        }
        up - low
    });
    Some((up, fall[0].min(fall[1])))
}

fn main() {
    let (mut worlds, mut good, mut at_once) = (0, 0, 0);
    for seed in std::env::args().skip(1).map(|s| s.parse::<u64>().unwrap()) {
        let t = std::time::Instant::now();
        let srv = world_with_seed(seed);
        let at = srv.world_spawn().expect("a start");
        let took = t.elapsed().as_millis();
        let t = std::time::Instant::now();
        srv.world_spawn();
        println!(
            "asked again with the maps made: {} ms",
            t.elapsed().as_millis()
        );
        let (x, y, z) = (
            at.x.to_f32() as f64,
            at.y.to_f32() as f64,
            at.z.to_f32() as f64,
        );
        let maps: &Maps = srv.world.maps();
        let steep = maps.steepness();
        let around = |r: f64| {
            (
                [(x - r) as i32, (z - r) as i32],
                [(x + r) as i32, (z + r) as i32],
            )
        };
        let (a, b) = around(6000.0);
        let near = maps.view_lod(8, a, b);
        let (a, b) = around(45_000.0);
        let far = maps.view_lod(512, a, b);
        let mut all: Vec<Summit> = (-3..3)
            .flat_map(|j| (-3..3).map(move |i| (i, j)))
            .filter_map(|(i, j)| steep.summit(i, j))
            .collect();
        let d = |s: &Summit| (s.x - x).hypot(s.z - z);
        all.sort_by(|p, q| d(p).total_cmp(&d(q)));
        // Eyes: the start and three rings within five minutes' walk, on dry land.
        let mut eyes = vec![(x, z, 0.0)];
        for r in [400.0, 850.0, 1300.0] {
            for k in 0..12 {
                let q = k as f64 / 12.0 * std::f64::consts::TAU;
                eyes.push((x + r * q.cos(), z + r * q.sin(), r));
            }
        }
        eyes.retain(|e| near.ground_lod(e.0 as i32, e.1 as i32) >= 256);
        let sr = steep.near([x, z], [x, z]);
        println!(
            "seed {seed}: starts at {x:.0},{y:.0},{z:.0}, {:.1} km from the middle, a range weighs {:.2}, made in {took} ms",
            x.hypot(z) / 1e3,
            steep.range_weight(&sr, x, z)
        );
        let (mut any, mut now) = (false, false);
        for s in all.iter().take(4).filter(|s| d(s) < 24_000.0) {
            let v = maps.view_lod(
                1,
                [s.x as i32 - 40, s.z as i32 - 40],
                [s.x as i32 + 40, s.z as i32 + 40],
            );
            let top = v.ground(s.x as i32, s.z as i32) as f64 / 256.0;
            let sr = steep.near([s.x, s.z], [s.x, s.z]);
            let seen: Vec<(f64, f64, f64)> = eyes
                .iter()
                .filter_map(|e| clear(&near, &far, e.0, e.1, s, top).map(|c| (c.0, c.1, e.2)))
                .collect();
            let best = seen.iter().fold(
                (0.0f64, 0.0f64),
                |m, c| if c.1 > m.1 { (c.0, c.1) } else { m },
            );
            let here = seen.first().is_some_and(|c| c.2 == 0.0 && c.1 >= 2.0);
            let clear2 = seen.iter().filter(|c| c.1 >= 2.0).count();
            println!(
                "  kind {} {:.1} km off, form {:.0}, top {top:.0}, range {:.2}: seen from {} of {} places, clear by 2 degrees from {clear2}; best {:.1} up, clear by {:.1}{}",
                s.kind,
                d(s) / 1e3,
                s.high,
                steep.range_weight(&sr, s.x, s.z),
                seen.len(),
                eyes.len(),
                best.0,
                best.1,
                if here { "; from the start itself" } else { "" }
            );
            any |= clear2 > 0 && d(s) >= 4_000.0;
            now |= here;
        }
        worlds += 1;
        good += any as i32;
        at_once += now as i32;
        println!("  -> {}", if any { "a goal in sight" } else { "NOTHING" });
    }
    println!("{good} of {worlds} worlds have a summit in sight within 1,300 blocks of the start, {at_once} from the start itself");
}
