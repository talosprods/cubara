//! Which margin the maps' windows need over the summits: `summit_margins [level] [count]`.
use cubara_world::map::maps::Maps;
use cubara_world::map::summits::summit;
use cubara_world::map::{LandRules, RegionBuilder, REGION_NODES, SPACING};

fn main() {
    let a: Vec<usize> = std::env::args()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    let (level, count) = (a[0], a[1]);
    let tries = [20usize, 24, 28, 32, 36, 40, 44];
    let size = REGION_NODES as f64 * SPACING[level];
    let (mut all, mut wrong) = (0, [0; 7]);
    for seed in [1000u64, 2000, 3000] {
        let maps = Maps::for_the_game(seed);
        let mut b = RegionBuilder::new(
            seed,
            if std::env::var("TODAY").is_ok() {
                cubara_world::map::RangeSteepness::new(seed).with_rules(LandRules::DECIDED)
            } else {
                Maps::steep_of_the_game(seed, LandRules::DECIDED)
            },
        )
        .with_rules(LandRules::DECIDED);
        let mut done = 0;
        'cells: for j in -5..5 {
            for i in -5..5 {
                let Some(s) = summit(seed, i, j) else {
                    continue;
                };
                if maps.land().sample(s.x, s.z).0 < 0.05 {
                    continue;
                }
                let r = s.radius * 0.7;
                let cell = |v: f64| (v / size).floor() as i64;
                for rz in cell(s.z - r)..=cell(s.z + r) {
                    for rx in cell(s.x - r)..=cell(s.x + r) {
                        let want = b.build(level, rx, rz, 56).to_bytes();
                        all += 1;
                        let before = wrong[2];
                        for (k, &m) in tries.iter().enumerate() {
                            wrong[k] += i32::from(b.build(level, rx, rz, m).to_bytes() != want);
                        }
                        if wrong[2] > before && std::env::var("SAY").is_ok() {
                            println!("seed {seed} region {rx} {rz}, summit {:?}", s);
                        }
                    }
                }
                done += 1;
                if done == count {
                    break 'cells;
                }
            }
        }
    }
    println!("level {level}: of {all} regions on summits, margins {tries:?} give other nodes in {wrong:?}");
}
