//! Where the canyons go (§12.21.3), and `P` (§12.21.2).

use std::sync::Arc;

use super::*;
use crate::worldgen::hydro::Hydro;
use crate::worldgen::map::maps::Maps;

/// The seeds the statistics are taken over.
const SEEDS: [u64; 8] = [1000, 2000, 3000, 4000, 5000, 6000, 7000, 8000];

/// The four cells of the map-level-1 region that holds the first inland place of
/// `seed`: one region's work.
fn cells_of(maps: &Maps) -> Vec<(i64, i64)> {
    let (x, z) = maps
        .land()
        .find_place(0.25, 0.40, 16_000.0)
        .expect("an inland place");
    let (ci, cj) = cell_of(x as i64, z as i64);
    let (c0, d0) = (ci.div_euclid(2) * 2, cj.div_euclid(2) * 2);
    vec![(c0, d0), (c0 + 1, d0), (c0, d0 + 1), (c0 + 1, d0 + 1)]
}

/// The share of a cell that is land, from the land field every 2 km.
fn land_share(maps: &Maps, (ci, cj): (i64, i64)) -> f64 {
    let n = 32;
    let step = CELL as f64 / n as f64;
    let mut land = 0;
    for j in 0..n {
        for i in 0..n {
            let x = (ci * CELL) as f64 + (i as f64 + 0.5) * step;
            let z = (cj * CELL) as f64 + (j as f64 + 0.5) * step;
            land += usize::from(maps.land_field(x, z).0 > 0.0);
        }
    }
    land as f64 / (n * n) as f64
}

#[test]
#[ignore = "release: eight seeds' map-level-1 regions; the numbers go in the PR"]
fn canyons_are_rare_and_large() {
    let (mut count, mut land, mut wide) = (0usize, 0.0f64, 0usize);
    for seed in SEEDS {
        let maps = Maps::new(seed);
        let hydro = Hydro::new(maps.clone());
        for cell in cells_of(&maps) {
            let share = land_share(&maps, cell);
            let plan = plan_cell(&hydro, cell.0, cell.1);
            land += share;
            count += plan.canyons.len();
            wide += plan.canyons.iter().filter(|c| c.kind == Kind::Wide).count();
            for c in &plan.canyons {
                println!(
                    "seed {seed} cell {:?} land {share:.2}: {:?} lift {} steep {:.2} floor {:.0} half {:.0} nodes {} area {:.0} km2 joins {}",
                    cell,
                    c.kind,
                    c.lift / 256,
                    c.steep,
                    c.floor,
                    c.half,
                    c.nodes,
                    c.area as f64 / 976.5625,
                    c.joins
                );
            }
            if plan.canyons.is_empty() {
                println!("seed {seed} cell {cell:?} land {share:.2}: none");
            }
        }
    }
    let per_cell = count as f64 / land;
    println!("{count} canyons ({wide} wide) over {land:.1} cells of land: {per_cell:.2} per 64 x 64 km");
    assert!(
        (1.0..=2.0).contains(&per_cell),
        "{per_cell:.2} canyons per 64 x 64 km of land"
    );
    assert!(wide > 0 && wide < count, "both kinds: {wide} of {count} wide");
}

/// The plans of the four cells of one region of `seed`.
fn plans(seed: u64) -> (Arc<Maps>, Vec<CellPlan>) {
    let maps = Maps::new(seed);
    let hydro = Hydro::new(maps.clone());
    let plans = cells_of(&maps)
        .into_iter()
        .map(|(ci, cj)| plan_cell(&hydro, ci, cj))
        .collect();
    (maps, plans)
}

#[test]
fn a_cell_is_the_same_from_every_question() {
    // Two maps of one seed asked in the opposite order, one of them keeping
    // almost nothing: the regions are made in another order and made again.
    let a = Maps::new(1000);
    let b = Maps::with_keep(1000, [2, 2, 2, 2]);
    let cells = cells_of(&a);
    let (ha, hb) = (Hydro::new(a.clone()), Hydro::new(b.clone()));
    let first: Vec<CellPlan> = cells.iter().map(|&(i, j)| plan_cell(&ha, i, j)).collect();
    let mut second: Vec<CellPlan> = cells.iter().rev().map(|&(i, j)| plan_cell(&hb, i, j)).collect();
    second.reverse();
    assert_eq!(first, second);
    assert!(
        first.iter().any(|p| !p.canyons.is_empty()),
        "no canyon in the cells of seed 1000: the test compares nothing"
    );
    // And the remembered cells answer the same as a fresh decision.
    let canyons = Canyons::new(a.clone());
    for (plan, &(i, j)) in first.iter().zip(&cells) {
        assert_eq!(*canyons.cell(i, j), *plan);
    }
}

#[test]
fn everything_of_a_canyon_lies_inside_its_cell() {
    for seed in [1000, 2000, 3000] {
        let (_, plans) = plans(seed);
        for plan in &plans {
            let (ci, cj) = plan.cell;
            let (lo, hi) = (
                [(ci * CELL) as f64, (cj * CELL) as f64],
                [((ci + 1) * CELL) as f64, ((cj + 1) * CELL) as f64],
            );
            for c in &plan.canyons {
                let (blo, bhi) = c.bounds();
                assert!(
                    blo[0] >= lo[0] && blo[1] >= lo[1] && bhi[0] < hi[0] && bhi[1] < hi[1],
                    "seed {seed} cell {:?}: {blo:?} {bhi:?}",
                    plan.cell
                );
                let (plo, phi) = c.lifted_area();
                assert!(
                    f64::from(plo[0]) >= blo[0]
                        && f64::from(plo[1]) >= blo[1]
                        && f64::from(phi[0]) <= bhi[0]
                        && f64::from(phi[1]) <= bhi[1],
                    "the lifted land outside the bounds"
                );
            }
            for (k, a) in plan.canyons.iter().enumerate() {
                for b in &plan.canyons[k + 1..] {
                    assert!(!overlap(a.bounds(), b.bounds()), "two canyons overlap");
                }
            }
        }
    }
}

#[test]
fn p_is_one_on_the_stretch_and_nothing_beyond_the_front() {
    let mut seen = 0;
    for seed in [1000, 2000, 3000] {
        let (_, plans) = plans(seed);
        for c in plans.iter().flat_map(|p| &p.canyons) {
            seen += 1;
            for p in &c.stretch {
                let (x, z) = (p[0].floor() as i32, p[1].floor() as i32);
                assert_eq!(c.lift_at(x, z), c.lift, "on the stretch at {x} {z}");
            }
            // Over the lifted land, every 97 blocks: lifted by at most the lift,
            // fully within `half` less a lattice cell's diagonal, and not at all
            // beyond the front and that diagonal.
            let (lo, hi) = c.lifted_area();
            let far = c.half + FRONT + f64::from(P_STEP) * 1.5;
            let mut z = lo[1];
            while z <= hi[1] {
                let mut x = lo[0];
                while x <= hi[0] {
                    let (l, d) = (c.lift_at(x, z), c.distance(f64::from(x), f64::from(z)));
                    assert!((0..=c.lift).contains(&l), "{l} at {x} {z}");
                    if d >= far {
                        assert_eq!(l, 0, "lifted {l} at {d:.0} blocks from the stretch");
                    }
                    if d <= c.half - f64::from(P_STEP) * 1.5 {
                        assert_eq!(l, c.lift, "not fully lifted at {d:.0} blocks");
                    }
                    x += 97;
                }
                z += 97;
            }
        }
    }
    assert!(seen > 0, "no canyon to look at");
}

#[test]
fn the_conditions_hold_between_the_samples_too() {
    // The planner samples the land and the ranges every `CHECK_STEP`; here four
    // times finer, with the coast's margin less one step.
    for seed in [1000, 2000, 3000, 4000] {
        let (maps, plans) = plans(seed);
        let steep = maps.steepness();
        for c in plans.iter().flat_map(|p| &p.canyons) {
            let (lo, hi) = aabb(&c.stretch);
            let r = c.half + FRONT;
            let (plo, phi) = ([lo[0] - r, lo[1] - r], [hi[0] + r, hi[1] + r]);
            let near = steep.near(plo, phi);
            let step = CHECK_STEP / 4.0;
            let mut z = plo[1];
            while z <= phi[1] {
                let mut x = plo[0];
                while x <= phi[0] {
                    assert_eq!(steep.range_weight(&near, x, z), 0.0, "a range at {x} {z}");
                    assert_eq!(steep.ring_weight(&near, x, z), 0.0, "a ring at {x} {z}");
                    x += step;
                }
                z += step;
            }
            let m = COAST - CHECK_STEP;
            let mut z = plo[1] - m;
            while z <= phi[1] + m {
                let mut x = plo[0] - m;
                while x <= phi[0] + m {
                    assert!(maps.land_field(x, z).0 > 0.0, "the sea at {x} {z}");
                    x += step;
                }
                z += step;
            }
        }
    }
}
