//! The query of the rivers (`docs/PHASE3_ARCHITECTURE.md` §12.17, issue #353).
//!
//! Each test has been seen to fail with the code it guards broken on purpose; the
//! pull request lists what was injected and what caught it.

use super::*;
use crate::worldgen::map::check::sites;
use crate::worldgen::map::node::NodeGrid;
use crate::worldgen::map::steepness::RangeSteepness;
use crate::worldgen::map::{RegionBuilder, Window, MARGIN};

const SEEDS: [u64; 3] = [1000, 2000, 3000];

fn builder(seed: u64, rock: bool) -> RegionBuilder<RangeSteepness> {
    let s = RangeSteepness::new(seed);
    RegionBuilder::new(seed, if rock { s.with_rock() } else { s })
}

fn maps(seed: u64, rock: bool) -> Arc<Maps> {
    if rock {
        Maps::with_rock(seed)
    } else {
        Maps::new(seed)
    }
}

fn ring(b: &mut RegionBuilder<RangeSteepness>, level: usize, rx: i64, rz: i64) -> NodeGrid {
    let r = REGION_NODES as i64;
    b.patch(level, rx * r - 1, rz * r - 1, REGION_NODES + 2, REGION_NODES + 2)
}

/// The line the maps draw for arm `z` into node `v` of a grid with water, as
/// `seeds.rs` draws it: the reference the query is compared with.
fn reference<S: Steepness>(
    env: &LineEnv<S>,
    level: usize,
    g: &NodeGrid,
    v: usize,
    arm: u8,
) -> Vec<LinePoint> {
    let up = g.ups(v);
    let from = (arm < 8).then(|| &g.nodes[g.step(v, arm)]);
    let z = (0..up.count).find(|&z| arm < 8 && g.step(v, arm) == up.nodes[z]);
    let z = z.unwrap_or(0);
    let water = LineWater {
        from: from.map(|_| g.water[up.nodes[z]]),
        node: g.water[v],
        mode: line_mode(
            up.count == 0,
            z == up.main,
            up.main_wet != 8,
            up.main_wet == z,
        ),
    };
    let mut pts = Vec::new();
    river_line(
        env,
        level,
        from,
        &g.nodes[v],
        z == up.main,
        LINE_STEPS,
        Some(water),
        &mut pts,
    );
    pts
}

fn snap(h: i64) -> i32 {
    if h < SEA_SNAP {
        0
    } else {
        h as i32
    }
}

fn trimmed(pts: &[LinePoint]) -> &[LinePoint] {
    let a = pts.iter().position(|p| p.w != wet_state::NEVER);
    let b = pts.iter().rposition(|p| p.w != wet_state::NEVER);
    match (a, b) {
        (Some(a), Some(b)) => &pts[a..=b],
        _ => &[],
    }
}

/// Up to `count` river nodes of the middle of the ring of a region, evenly
/// spread: `(index, arm)` pairs whose line is not empty.
fn some_rivers(g: &NodeGrid, count: usize) -> Vec<(usize, u8)> {
    let mut all = Vec::new();
    for j in 2..g.h - 2 {
        for i in 2..g.w - 2 {
            let v = j * g.w + i;
            let n = &g.nodes[v];
            if g.water[v].state == wet_state::NEVER
                || n.flags & (flag::SEA | flag::BAD) != 0
                || n.flags & flag::SINK != 0
            {
                continue;
            }
            let up = g.ups(v);
            if up.count == 0 {
                all.push((v, 8));
            }
            for z in 0..up.count {
                let u = up.nodes[z];
                let d = (0..8u8).find(|&d| g.step(v, d) == u).unwrap();
                if g.water[u].state != wet_state::NEVER || z == up.main {
                    all.push((v, d));
                }
            }
        }
    }
    let step = (all.len() / count.max(1)).max(1);
    all.into_iter().step_by(step).take(count).collect()
}

#[test]
fn the_maps_and_the_builder_make_the_same_water() {
    // The maps (the game's cache) and a builder (the tests') draw the climate's
    // rain shadow from the same ground: the water is one thing.
    let mut compared = 0;
    for seed in SEEDS {
        let m = maps(seed, false);
        let mut b = builder(seed, false);
        for (level, rx, rz) in sites(&mut b) {
            let a = m.made(RegionKey::new(level, rx, rz));
            let c = b.region(level, rx, rz);
            assert!(
                a.water.nodes == c.water.nodes,
                "seed {seed}, map level {level}, region {rx} {rz}"
            );
            compared += a.water.nodes.len();
        }
    }
    assert!(compared > 5_000, "{compared} nodes compared");
}

#[test]
fn the_query_returns_the_lines_the_maps_draw() {
    // For river nodes of every map level: the piece the query returns at a point
    // of the line is the line `river_line` draws from the window's own nodes, point
    // for point (positions bit for bit), with the bed as decision 12 says; and a
    // piece's bed never rises along it.
    let compared = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for rock in [false, true] {
            for seed in SEEDS {
                let compared = &compared;
                sc.spawn(move || one_land(seed, rock, compared));
            }
        }
    });
    let compared = compared.into_inner();
    assert!(compared > 150, "{compared} lines compared");
}

fn one_land(seed: u64, rock: bool, compared: &std::sync::atomic::AtomicUsize) {
    {
        {
            let (m, mut b) = (maps(seed, rock), builder(seed, rock));
            let h = Hydro::new(m.clone());
            let mut out = Near::default();
            for (level, rx, rz) in sites(&mut b) {
                if rock && level < 2 {
                    continue; // no rock on map levels 0 and 1
                }
                let g = ring(&mut b, level, rx, rz);
                let wb = Window::of_region(level, rx, rz, MARGIN[level]);
                let (blo, bhi) = wb.blocks();
                let seas = NearSeas::over(blo, bhi);
                let sampler = LandSampler::new(b.land(), &seas);
                let steep_near = b.steepness().near(
                    [blo[0] as f64, blo[1] as f64],
                    [bhi[0] as f64, bhi[1] as f64],
                );
                let env = LineEnv {
                    seed,
                    land: &sampler,
                    steep: b.steepness(),
                    near: &steep_near,
                    water: None,
                };
                for (v, arm) in some_rivers(&g, 4) {
                    let line = reference(&env, level, &g, v, arm);
                    let want = trimmed(&line);
                    if want.is_empty() {
                        continue;
                    }
                    let at = want[want.len() / 2];
                    h.near_area([at.x - 1.0, at.z - 1.0], [at.x + 1.0, at.z + 1.0], 0, &mut out);
                    let (gx, gz) = (g.x0 + (v % g.w) as i64, g.z0 + (v / g.w) as i64);
                    let got = out
                        .pieces()
                        .find(|(p, _)| {
                            p.level as usize == level && p.gx == gx && p.gz == gz && p.arm == arm
                        })
                        .map(|(_, pts)| pts);
                    let got = got.unwrap_or_else(|| {
                        panic!("seed {seed} rock {rock}, level {level}, node {gx} {gz} arm {arm}: no piece")
                    });
                    assert_eq!(got.len(), want.len(), "{seed} {level} {gx} {gz} {arm}");
                    for (p, w) in got.iter().zip(want) {
                        assert!(
                            p.x == w.x && p.z == w.z && p.bed == snap(w.h) && p.q == w.q && p.state == w.w,
                            "seed {seed} rock {rock}, level {level}, node {gx} {gz} arm {arm}: {p:?} against {w:?}"
                        );
                    }
                    compared.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                // Whatever the query returned is a line that goes down.
                for (p, pts) in out.pieces() {
                    assert!(
                        pts.windows(2).all(|w| w[1].bed <= w[0].bed),
                        "{p:?}: the bed rises along a line"
                    );
                }
            }
        }
    }
}
