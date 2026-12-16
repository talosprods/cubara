//! What a flight along a tour's path asks of the far terrain, with no GPU and nothing late: which patches the finished frame's
//! selection wants at each moment, how many of them are new each second, and how long each takes to make on one thread.
//! A measurement, never merged. usage: far_demand PATH SECONDS SCREEN_HEIGHT
use cubara_world::far::{self, FarView, Hole, PatchKey};
use cubara_world::{node, ChunkCoord, World, WorldGen};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let text = std::fs::read_to_string(&args[1]).expect("a path");
    let seconds: usize = args[2].parse().expect("seconds");
    let h: f64 = args[3].parse().expect("a height");
    let rows: Vec<Vec<f64>> = text
        .lines()
        .skip(1)
        .map(|l| {
            l.split_whitespace()
                .map(|w| w.parse().expect("a number"))
                .collect()
        })
        .collect();
    let gen = WorldGen::new(World::new().seed());
    let pixel = std::f64::consts::FRAC_PI_3 / h * 2.7;
    let radius = 262_144.0;
    let blocks = |c: [i32; 3]| c.map(|v| f64::from(v * 16));
    let mut errors: HashMap<PatchKey, f32> = HashMap::new();
    let mut held: HashSet<PatchKey> = HashSet::new();
    let (mut made, mut ms) = ([0usize; 12], [0f64; 12]);
    let mut all = [0f64; 2];
    for (i, r) in rows.iter().enumerate().take(seconds * 10 + 1) {
        let eye = [r[0], r[1], r[2]];
        let center = ChunkCoord::from_world_pos(eye.map(|v| v as f32));
        let (lo, hi) = node::covered_box_3d(center, node::DEFAULT_RING_SCHEDULE);
        let hole = Hole {
            min: blocks(lo),
            max: blocks(hi),
        };
        // Ahead as the plan looks ahead (a sixteenth), and a strip of the finest round the box.
        let view = FarView {
            eye,
            split_ratio: far::split_ratio_for(16.0 * 2.7, h, std::f64::consts::FRAC_PI_3),
            max_error: 4.0 * pixel,
            min_quad: 4.0 * pixel,
            radius,
            hole: Some(hole),
        };
        let mut want: HashSet<PatchKey>;
        loop {
            let walk = far::select_walk_bounded(
                &view,
                |k| errors.get(&k).copied(),
                |k| far::maps_bound(&gen)(k),
            );
            want = walk.patches.iter().chain(&walk.split).copied().collect();
            let missing: Vec<PatchKey> = want
                .iter()
                .filter(|k| !errors.contains_key(k))
                .copied()
                .collect();
            if missing.is_empty() {
                want = walk.patches.into_iter().collect();
                break;
            }
            for k in missing {
                far::prepare(&gen, k);
                let start = Instant::now();
                let p = far::generate(&gen, k);
                ms[k.level as usize] += start.elapsed().as_secs_f64() * 1e3;
                made[k.level as usize] += 1;
                errors.insert(k, p.error);
            }
        }
        let new = want.difference(&held).count();
        held.clone_from(&want);
        if i % 10 == 0 {
            let total: f64 = ms.iter().sum();
            if i > 0 {
                all[0] += made.iter().sum::<usize>() as f64;
                all[1] += total;
            }
            let per: Vec<String> = (0..12)
                .filter(|&l| made[l] > 0)
                .map(|l| format!("L{l} {} x {:.1}", made[l], ms[l] / made[l] as f64))
                .collect();
            println!(
                "t {:4.1}: wanted {:3} (+{new} since the last tenth) | made this second: {} = {total:.0} ms",
                i as f64 / 10.0, want.len(), per.join(", ")
            );
            (made, ms) = ([0; 12], [0.0; 12]);
        }
    }
    println!(
        "after the start: {:.1} patches and {:.0} ms a second",
        all[0] / seconds as f64,
        all[1] / seconds as f64
    );
}
