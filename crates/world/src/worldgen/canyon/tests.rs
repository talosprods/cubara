//! Where the canyons go (§12.21.3), and `P` (§12.21.2).

use std::sync::Arc;

use super::*;
use crate::worldgen::hydro::Hydro;
use crate::worldgen::map::maps::Maps;
use crate::worldgen::map::steepness::Steepness;

/// The seeds the statistics are taken over.
const SEEDS: [u64; 8] = [1000, 2000, 3000, 4000, 5000, 6000, 7000, 8000];

/// The four cells of the map-level-1 region that holds the first inland place of
/// `seed`: one region's work.
pub(super) fn cells_of(maps: &Maps) -> Vec<(i64, i64)> {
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
fn canyons_are_rare_and_large() {
    let (mut count, mut land, mut wide, mut ranged) = (0usize, 0.0f64, 0usize, 0usize);
    for seed in SEEDS {
        let maps = Maps::new(seed);
        let hydro = Hydro::new(maps.clone());
        let steep = maps.steepness();
        for cell in cells_of(&maps) {
            let share = land_share(&maps, cell);
            let plan = plan_cell(&hydro, cell.0, cell.1);
            land += share;
            count += plan.canyons.len();
            wide += plan.canyons.iter().filter(|c| c.kind == Kind::Wide).count();
            for c in &plan.canyons {
                // Whether a range lies under the lifted land: nothing may keep
                // ranges out (the owner, 2026-12-21).
                let (plo, phi) = lifted_rect(c);
                let near = steep.near(plo, phi);
                let range = grid(plo, phi)
                    .map(|[x, z]| steep.range_weight(&near, x, z))
                    .fold(0.0f64, f64::max);
                ranged += usize::from(range > 0.0);
                println!(
                    "seed {seed} cell {:?} land {share:.2}: {:?} lift {} steep {:.2} floor {:.0} half {:.0} nodes {} area {:.0} km2 joins {} range {range:.2}",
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
    println!(
        "{count} canyons ({wide} wide, {ranged} over a range) over {land:.1} cells of land: {per_cell:.2} per 64 x 64 km"
    );
    assert!(
        (1.0..=2.0).contains(&per_cell),
        "{per_cell:.2} canyons per 64 x 64 km of land"
    );
    assert!(
        wide > 0 && wide < count,
        "both kinds: {wide} of {count} wide"
    );
    assert!(
        ranged > 0,
        "no canyon over a range: something keeps them out"
    );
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
fn a_canyon_is_the_same_from_every_question() {
    // Two maps of one seed asked in the opposite order, one of them keeping
    // almost nothing: the regions are made in another order and made again.
    let a = Maps::new(1000);
    let b = Maps::with_keep(1000, [2, 2, 2, 2]);
    let cells = cells_of(&a);
    let (ha, hb) = (Hydro::new(a.clone()), Hydro::new(b.clone()));
    let first: Vec<CellPlan> = cells.iter().map(|&(i, j)| plan_cell(&ha, i, j)).collect();
    let mut second: Vec<CellPlan> = cells
        .iter()
        .rev()
        .map(|&(i, j)| plan_cell(&hb, i, j))
        .collect();
    second.reverse();
    assert_eq!(first, second);
    assert!(
        first.iter().any(|p| !p.canyons.is_empty()),
        "no canyon in the cells of seed 1000: the test compares nothing"
    );
    // And the cells the maps keep answer the same as a fresh decision, and
    // lift the land on every stretch by the whole lift.
    let kept = Maps::with_canyons(1000);
    for (plan, &(i, j)) in first.iter().zip(&cells) {
        let remembered = kept.canyon_cell(i, j).expect("maps with canyons");
        assert_eq!(*remembered, *plan);
        assert!(Arc::ptr_eq(&remembered, &kept.canyon_cell(i, j).unwrap()));
        for c in &plan.canyons {
            for p in &c.stretch {
                let (x, z) = (p[0].floor() as i32, p[1].floor() as i32);
                let lift = remembered.canyons.iter().map(|c| c.lift_at(x, z)).max();
                assert_eq!(lift, Some(c.lift), "the cache at {x} {z}");
            }
        }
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
                    let ((alo, ahi), (blo, bhi)) = (a.bounds(), b.bounds());
                    let apart =
                        ahi[0] < blo[0] || bhi[0] < alo[0] || ahi[1] < blo[1] || bhi[1] < alo[1];
                    assert!(apart, "two canyons overlap");
                }
            }
        }
    }
}

#[test]
fn a_stretch_runs_down_a_large_wet_river() {
    let mut seen = 0;
    for seed in [1000, 2000, 3000, 4000] {
        let (maps, plans) = plans(seed);
        let hydro = Hydro::new(maps.clone());
        let mut nodes = Nodes {
            maps: &maps,
            held: Vec::new(),
        };
        // Every candidate of the cells, not only the ones kept: a rule broken by
        // a candidate that loses is broken all the same.
        let all: Vec<Canyon> = plans
            .iter()
            .flat_map(|p| candidates(&hydro, p.cell.0, p.cell.1, A_TRUNK))
            .map(|c| c.canyon)
            .collect();
        for c in &all {
            seen += 1;
            // The river's own lines (§12.17), asked of the query again, edge by
            // edge down from the start: the stretch is exactly them.
            let (lo, hi) = aabb(&c.stretch);
            let mut near = Near::default();
            hydro.near_area_of_level(lo, hi, 1, &mut near);
            let (mut at, mut n) = (c.start, nodes.get(c.start.0, c.start.1).expect("its start"));
            assert!(n.area >= A_TRUNK, "a stretch starts at {} cells", n.area);
            let mut want: Vec<[f64; 2]> = Vec::new();
            for _ in 0..c.nodes {
                assert_eq!(
                    n.state,
                    wet_state::WET,
                    "a dry node on the stretch at {at:?}"
                );
                let next = (at.0 + DX[n.down as usize], at.1 + DZ[n.down as usize]);
                let arm = (n.down + 4) & 7;
                let (_, pts) = near
                    .pieces()
                    .find(|(p, _)| (p.gx, p.gz, p.arm) == (next.0, next.1, arm))
                    .expect("the line of the edge");
                let skip = usize::from(!want.is_empty());
                want.extend(pts[skip..].iter().map(|p| [p.x, p.z]));
                at = next;
                n = nodes.get(at.0, at.1).expect("the next node");
            }
            assert_eq!(n.state, wet_state::WET, "a dry node at the stretch's end");
            assert_eq!(c.stretch, want, "the stretch is not the river's line");
        }
    }
    assert!(seen > 0, "no canyon to look at");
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
            let (mut off, mut n) = (0.0, 0usize);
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
                    if d > c.half && d < c.half + FRONT {
                        // The smoothstep written out here, not the planner's.
                        let t = (c.half + FRONT - d) / FRONT;
                        let want = f64::from(c.lift) * t * t * (3.0 - 2.0 * t);
                        off += (f64::from(l) - want).abs() / f64::from(c.lift);
                        n += 1;
                    }
                    x += 97;
                }
                z += 97;
            }
            // Across the front the lift follows a smoothstep: on average within
            // 2% of the lift (a straight fall is 6% off; the lattice's own error
            // is large only where two bends of the river meet).
            let mean = off / n as f64;
            assert!(
                mean < 0.02,
                "the front is {:.1}% off a smoothstep",
                100.0 * mean
            );
        }
    }
    assert!(seen > 0, "no canyon to look at");
}

#[test]
fn the_conditions_hold_between_the_samples_too() {
    // The planner samples the land every `CHECK_STEP`; here four times finer,
    // with the coast's margin less one step.
    for seed in [1000, 2000, 3000, 4000] {
        let (maps, plans) = plans(seed);
        for c in plans.iter().flat_map(|p| &p.canyons) {
            let (plo, phi) = lifted_rect(c);
            let r = REGION_NODES as i64;
            let rsz = r as f64 * SPACING[1];
            for rz in (plo[1] / rsz).floor() as i64..=(phi[1] / rsz).floor() as i64 {
                for rx in (plo[0] / rsz).floor() as i64..=(phi[0] / rsz).floor() as i64 {
                    let region = maps.region(1, rx, rz);
                    for (gx, gz) in
                        (0..r).flat_map(|j| (0..r).map(move |i| (rx * r + i, rz * r + j)))
                    {
                        let Some(n) = region.node(gx, gz) else {
                            continue;
                        };
                        let inside =
                            n.x >= plo[0] && n.x <= phi[0] && n.z >= plo[1] && n.z <= phi[1];
                        assert!(
                            !inside || (n.basin == 0 && n.flags & (flag::SINK | flag::SEA) == 0),
                            "a basin, lake or sea node under the lifted land at {} {}",
                            n.x,
                            n.z
                        );
                    }
                }
            }
            let step = CHECK_STEP / 4.0;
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

/// How many canyons the cells hold with another least area and other chances:
/// what `A_TRUNK` and `KEEP` are tuned from.
#[test]
#[ignore = "a table for tuning, no assertion"]
fn how_many_with_other_numbers() {
    let km2 = [150, 200, 250, 300, 400, 500, 1_000, 2_000];
    let keeps = [[1.0, 1.0], [1.0, 0.8], [0.9, 0.7], [0.9, 0.6]];
    let mut found = vec![[0usize; 4]; km2.len()];
    let mut land = 0.0;
    for seed in SEEDS {
        let maps = Maps::new(seed);
        let hydro = Hydro::new(maps.clone());
        for (ci, cj) in cells_of(&maps) {
            land += land_share(&maps, (ci, cj));
            for (i, a) in km2.iter().enumerate() {
                let a_trunk = (*a as f64 * 976.5625) as i64;
                for (j, keep) in keeps.iter().enumerate() {
                    found[i][j] += plan_cell_with(&hydro, ci, cj, a_trunk, keep).canyons.len();
                }
            }
        }
    }
    println!(
        "canyons per 64 x 64 km over {land:.1} cells of land, by the least area and the chances"
    );
    println!("| least area, km2 | 1, 1 | 1, 0.8 | 0.9, 0.7 | 0.9, 0.6 |");
    println!("|---|---|---|---|---|");
    for (i, a) in km2.iter().enumerate() {
        let f = found[i].map(|n| n as f64 / land);
        println!(
            "| {a} | {:.2} | {:.2} | {:.2} | {:.2} |",
            f[0], f[1], f[2], f[3]
        );
    }
}
