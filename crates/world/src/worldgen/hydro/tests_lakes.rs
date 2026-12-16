//! Lakes in the query (`docs/PHASE3_ARCHITECTURE.md` §12.18, issue #353 part 2).
//!
//! Each test has been seen to fail with the code it guards broken on purpose; the
//! pull request lists what was injected and what caught it.

use super::*;

/// The lakes of map levels 0 to 2 in the nine regions of level 0 round the origin
/// (those listed by the regions of level `level`), by id.
fn lakes_of(maps: &Maps, level: usize) -> Vec<Lake> {
    let mut all: Vec<Lake> = Vec::new();
    for rz in -1..=1 {
        for rx in -1..=1 {
            for l in maps.made(RegionKey::new(level, rx, rz)).lakes.iter() {
                if !all.iter().any(|m| m.id == l.id) {
                    all.push(*l);
                }
            }
        }
    }
    all.sort_by_key(|l| l.id);
    all
}

fn lake_maps(seed: u64) -> Hydro {
    Hydro::new(Maps::with_lakes(seed))
}

/// Every lake of map levels 1 and 2 round the origin of a seed (those the tests
/// can afford to draw the rivers round), smallest first.
fn small_lakes(h: &Hydro, level: usize) -> Vec<Lake> {
    let mut all: Vec<Lake> = lakes_of(h.maps(), level)
        .into_iter()
        .filter(|l| l.level as usize == level)
        .collect();
    all.sort_by(|a, b| a.r.partial_cmp(&b.r).unwrap());
    all
}

/// Where a river meets a lake: `(lake, bed at the shore, bed of the point beside
/// it, whether the river runs in)`, for every piece end on a shore of the lakes,
/// and how many points lie inside a lake.
fn meetings(h: &Hydro, lakes: &[Lake]) -> (Vec<(Lake, i32, i32, bool)>, usize) {
    let mut out = Near::default();
    let (mut found, mut inside) = (Vec::new(), 0);
    for l in lakes {
        h.near_into(l.x, l.z, 2.5 * l.r, 0, &mut out);
        for (_, pts) in out.pieces() {
            for p in pts {
                if let Some(m) = out.lakes().iter().find(|m| m.sdf(p.x, p.z) < 0.0) {
                    if inside < 4 {
                        println!("INSIDE lv{} r {:.0} sdf {:.2} own lake {} same {} state {} bed {} top {:?}", m.level, m.r, m.sdf(p.x, p.z), l.level, m.id == l.id, p.state, p.bed, lake_top(m));
                    }
                    inside += 1;
                }
            }
            let (a, b) = (&pts[0], &pts[pts.len() - 1]);
            if l.sdf(b.x, b.z).abs() < 0.01 {
                found.push((*l, b.bed, pts[pts.len() - 2].bed, true));
            }
            if l.sdf(a.x, a.z).abs() < 0.01 {
                found.push((*l, a.bed, pts[1].bed, false));
            }
        }
    }
    (found, inside)
}

/// The lakes of map level `level` of the three seeds, wet and dry, smallest first,
/// with the query over their seed.
fn lakes_of_seeds(level: usize) -> Vec<(Hydro, Lake)> {
    let mut all = Vec::new();
    for seed in [1000u64, 2000, 3000] {
        let h = lake_maps(seed);
        for l in small_lakes(&h, level) {
            all.push((h.clone(), l));
        }
    }
    all.sort_by(|a, b| a.1.r.partial_cmp(&b.1.r).unwrap());
    all
}

#[test]
fn a_lake_is_one_record_from_every_question() {
    let h = lake_maps(3000);
    let l = small_lakes(&h, 1)[0];
    let mut out = Near::default();
    // From the voxels' footprint to a far quad: the map level changes, the lake
    // does not.
    for q in [0, 600, 2048] {
        h.near_into(l.x, l.z, 10.0, q, &mut out);
        assert_eq!(out.lakes().iter().find(|m| m.id == l.id), Some(&l), "q {q}");
        let mut area = Near::default();
        h.near_area([l.x - 5.0, l.z - 5.0], [l.x + 5.0, l.z + 5.0], q, &mut area);
        assert_eq!(area.lakes(), out.lakes(), "q {q}");
    }
    // A place beyond its extent has none of it.
    h.near_into(l.x + 3.0 * l.r, l.z, 10.0, 0, &mut out);
    assert!(out.lakes().iter().all(|m| m.id != l.id));
    // Without the switch there is no lake, where the lake is.
    let off = Hydro::new(Maps::new(3000));
    off.near_into(l.x, l.z, 10.0, 0, &mut out);
    assert!(out.lakes().is_empty());
}

#[test]
fn a_lake_thinner_than_the_footprint_is_left_out() {
    let h = lake_maps(3000);
    let lakes = small_lakes(&h, 2);
    let mut out = Near::default();
    let mut checked = [0usize; 2];
    for l in &lakes {
        for q in [1024, 2047] {
            h.near_into(l.x, l.z, 1.0, q, &mut out);
            let listed = out.lakes().iter().any(|m| m.id == l.id);
            assert_eq!(listed, 2.0 * l.r >= q as f64 / 32.0, "r {} q {q}", l.r);
            checked[listed as usize] += 1;
        }
    }
    assert!(checked[0] > 0 && checked[1] > 0, "{checked:?}");
    // Many at once come in the order of their ids, each once.
    h.near_area([-20000.0, -20000.0], [35000.0, 5000.0], 1024, &mut out);
    assert!(out.lakes().len() >= 10, "{}", out.lakes().len());
    assert!(out.lakes().windows(2).all(|w| w[0].id < w[1].id));
}

#[test]
fn the_ground_in_a_lake_follows_the_rule() {
    // #354 decision 6: the water at the lake's height, the ground 0.12 per block
    // from the shore below it and half a block more, at most 40; bare at its
    // height if dry.
    let mut l = Lake {
        x: 0.0,
        z: 0.0,
        r: 2000.0,
        ux: 1.0,
        uz: 0.0,
        h: 100 * 256,
        id: 7,
        level: 0,
        dry: false,
    };
    assert_eq!(lake_top(&l), Some(100 * 256));
    // Next to the shore: a hair inside.
    let shore = (0..4000)
        .map(|k| k as f64)
        .find(|&x| l.sdf(x, 0.0) >= 0.0)
        .unwrap();
    let inside = lake_ground(&l, shore - 1.0, 0.0).unwrap();
    let d = -l.sdf(shore - 1.0, 0.0);
    assert!(d > 0.0 && d < 5.0);
    assert!((inside - (100.0 - 0.12 * d - 0.5)).abs() < 1e-9);
    // Deep inside: the 40 blocks stop it.
    assert_eq!(lake_ground(&l, 0.0, 0.0), Some(100.0 - 40.0 - 0.5));
    // Outside it says nothing.
    assert_eq!(lake_ground(&l, 3.0 * l.r, 0.0), None);
    // A lake under one block above the sea is drawn at the sea (decision 12).
    l.h = 200;
    assert_eq!(lake_top(&l), Some(0));
    assert_eq!(lake_ground(&l, 0.0, 0.0), Some(0.0 - 40.0 - 0.5));
    // A dry lake has no water, and bare ground at its height.
    l.h = 100 * 256;
    l.dry = true;
    assert_eq!(lake_top(&l), None);
    assert_eq!(lake_ground(&l, 0.0, 0.0), Some(100.0));
    assert_eq!(lake_ground(&l, shore - 1.0, 0.0), Some(100.0));
}

#[test]
fn some_lakes_are_dry_and_some_hold_water() {
    let all = lakes_of_seeds(1);
    let dry = all.iter().filter(|(_, l)| l.dry).count();
    let wet = all.len() - dry;
    assert!(
        dry >= 3 && wet >= 3,
        "{dry} dry, {wet} wet of {}",
        all.len()
    );
    // The same lake from the level that handed it down and from the one below.
    let (h, l) = all.iter().find(|(_, l)| l.dry).unwrap();
    let mut out = Near::default();
    for q in [0, 600, 2048] {
        h.near_into(l.x, l.z, 1.0, q, &mut out);
        let m = out.lakes().iter().find(|m| m.id == l.id).unwrap();
        assert!(m.dry && lake_top(m).is_none(), "q {q}");
    }
}

#[test]
fn rivers_stop_at_the_shore_at_the_lakes_level() {
    // Wet and dry lakes of every seed: no point of a river is inside a lake, and
    // where a river comes to a lake its last point is on the shore at the lake's
    // height, where it leaves its first is, with no step: it never rises into the
    // lake nor falls away from it before the shore.
    let mut seen = [0usize; 4];
    let mut inside = 0;
    for level in [1usize, 2] {
        let mut taken = [0usize; 2];
        for (h, l) in lakes_of_seeds(level) {
            if taken[l.dry as usize] >= 5 {
                continue;
            }
            taken[l.dry as usize] += 1;
            let (found, n) = meetings(&h, &[l]);
            inside += n;
            let top = bed_height(l.h);
            for (lake, shore, beside, entering) in found {
                assert_eq!(shore, top, "lake r {} dry {}", lake.r, lake.dry);
                if entering {
                    assert!(beside >= shore, "rises into the lake: {beside} < {shore}");
                } else {
                    assert!(beside <= shore, "rises out of the lake: {beside} > {shore}");
                }
                seen[2 * lake.dry as usize + entering as usize] += 1;
            }
        }
    }
    assert_eq!(inside, 0, "points of rivers inside lakes");
    // Enough of each kind to mean something.
    assert!(seen[0] >= 3 && seen[1] >= 3, "wet lakes: {seen:?}");
    // A dry lake is fed by no wet river (that is what makes it dry), so rivers
    // meet it rarely or never; they must still not run inside it (above).
}

#[test]
fn a_piece_cut_at_a_lake_is_the_same_from_any_place() {
    let h = lake_maps(3000);
    let l = small_lakes(&h, 1)[0];
    let (mut a, mut b) = (Near::default(), Near::default());
    h.near_into(l.x, l.z, 2.5 * l.r, 0, &mut a);
    let e = 3.5 * l.r;
    h.near_area([l.x - e, l.z - e], [l.x + e, l.z + e], 0, &mut b);
    let mut compared = 0;
    for (p, pts) in a.pieces() {
        let (_, other) = b
            .pieces()
            .find(|(q, qs)| {
                (q.level, q.gx, q.gz, q.arm) == (p.level, p.gx, p.gz, p.arm) && qs[0] == pts[0]
            })
            .expect("the piece is in the bigger answer");
        assert_eq!(pts, other);
        compared += 1;
    }
    assert!(compared >= 5, "{compared}");
}

/// The wet river ends inside the square of half side `half` round `c` that are not
/// on a shore of the lakes, not at sea level and not the start of another piece.
fn dangling(
    h: &Hydro,
    c: [f64; 2],
    half: f64,
    q: i32,
) -> (usize, Vec<(u8, i64, i64, u8, f64, f64, i64)>) {
    let mut out = Near::default();
    let e = half + 1000.0;
    h.near_area([c[0] - e, c[1] - e], [c[0] + e, c[1] + e], q, &mut out);
    let lakes: Vec<Lake> = out.lakes().to_vec();
    let starts: Vec<(f64, f64)> = out.pieces().map(|(_, p)| (p[0].x, p[0].z)).collect();
    let mut all = Vec::new();
    for (pc, pts) in out.pieces() {
        let p = pts[pts.len() - 1];
        if p.state != wet_state::WET
            || p.bed == 0
            || (p.x - c[0]).abs() > half
            || (p.z - c[1]).abs() > half
        {
            continue;
        }
        if lakes.iter().any(|m| m.sdf(p.x, p.z).abs() < 1.0) {
            continue;
        }
        if starts
            .iter()
            .any(|s| (s.0 - p.x).abs() < 1e-6 && (s.1 - p.z).abs() < 1e-6)
        {
            continue;
        }
        let near = out
            .pieces()
            .map(|(o, q)| {
                (
                    (q[0].x - p.x).hypot(q[0].z - p.z),
                    o.gx,
                    o.gz,
                    o.arm,
                    q[0].state,
                    q[0].bed - p.bed,
                )
            })
            .fold(
                (f64::MAX, 0, 0, 0, 0, 0),
                |a, b| if b.0 < a.0 { b } else { a },
            );
        println!(
            "      nearest start {near:?} end bed {} state {}",
            p.bed, p.state
        );
        let mut tiny = Near::default();
        h.near_area(
            [p.x - 300.0, p.z - 300.0],
            [p.x + 300.0, p.z + 300.0],
            q,
            &mut tiny,
        );
        for m in tiny.lakes() {
            println!(
                "      lake here lv{} r {:.0} sdf {:.3} dry {} id {}",
                m.level,
                m.r,
                m.sdf(p.x, p.z),
                m.dry,
                m.id
            );
        }
        println!("      lakes in the big answer: {}", lakes.len());
        all.push((pc.level, pc.gx, pc.gz, pc.arm, p.x, p.z, p.q));
    }
    (out.len(), all)
}

#[test]
fn explore_ends() {
    for (seed, lakes) in [
        (1000u64, false),
        (1000, true),
        (2000, false),
        (2000, true),
        (3000, false),
        (3000, true),
    ] {
        let h = if lakes {
            lake_maps(seed)
        } else {
            Hydro::new(Maps::new(seed))
        };
        let c = [1010602.0, -205295.0];
        let c = if seed == 1000 { c } else { [30000.0, 30000.0] };
        for q in [0, 600] {
            let (n, d) = dangling(&h, c, 4000.0, q);
            println!(
                "seed {seed} lakes {lakes} q {q}: {n} pieces, {} dangling ends",
                d.len()
            );
            for e in d.iter().take(4) {
                println!("    {e:?}");
            }
        }
    }
}

#[test]
fn explore_one_end() {
    use crate::worldgen::map::steepness::RangeSteepness;
    use crate::worldgen::map::{RegionBuilder, Window, MARGIN};
    let mut b = RegionBuilder::new(1000, RangeSteepness::new(1000)).with_lakes();
    let r = REGION_NODES as i64;
    for (level, gx, gz) in [(2usize, 3932i64, -809i64), (3, 31519, -6453)] {
        let (rx, rz) = (gx.div_euclid(r), gz.div_euclid(r));
        let w = Window::of_region(level, rx, rz, MARGIN[level]);
        let g = b.window(&w);
        println!("level {level}");
        let mut node = (gx, gz);
        for k in 0..5 {
            let v = ((node.1 - w.z0) as usize) * w.n + (node.0 - w.x0) as usize;
            let (n, wt) = (&g.nodes[v], &g.water[v]);
            println!(
                "  step {k}: node {:?} flags {:#04x} down {} area {} q {} st {}",
                node, n.flags, n.down, n.area, wt.q, wt.state
            );
            if n.down >= 8 {
                break;
            }
            node = (node.0 + DX[n.down as usize], node.1 + DZ[n.down as usize]);
        }
    }
}

#[test]
fn explore_balance() {
    let h = lake_maps(1000);
    let l = lakes_of(h.maps(), 0)
        .into_iter()
        .filter(|l| l.level == 0)
        .max_by(|a, b| a.r.partial_cmp(&b.r).unwrap())
        .unwrap();
    let size = REGION_NODES as f64 * SPACING[0];
    let (rx, rz) = ((l.x / size).floor() as i64, (l.z / size).floor() as i64);
    let reg = h.maps().region(0, rx, rz);
    let g = &reg.grid;
    let v = (0..g.nodes.len())
        .min_by(|&a, &b| {
            let d = |i: usize| (g.nodes[i].x - l.x).powi(2) + (g.nodes[i].z - l.z).powi(2);
            d(a).partial_cmp(&d(b)).unwrap()
        })
        .unwrap();
    let w = g.water.get(v).copied().unwrap_or_default();
    let open = 3.0 * l.r * l.r / 1024.0 * (w.evap as f64 / 1000.0 - 0.3);
    println!(
        "lake r {:.0} dry {} level-0 node q {} state {} evap {} -> open water loses {:.0}",
        l.r, l.dry, w.q, w.state, w.evap, open
    );
    for q in [0, 600, 2048] {
        let mut out = Near::default();
        let e = 4.0 * l.r;
        h.near_area([l.x - e, l.z - e], [l.x + e, l.z + e], q, &mut out);
        let (mut ins, mut outs) = (Vec::new(), Vec::new());
        for (pc, pts) in out.pieces() {
            let (a, b) = (&pts[0], &pts[pts.len() - 1]);
            if l.sdf(b.x, b.z).abs() < 0.01 {
                ins.push(b.q);
            }
            if l.sdf(a.x, a.z).abs() < 0.01 {
                outs.push((pc.level, a.q, a.bed));
            }
        }
        ins.sort();
        println!(
            "q {q}: {} rivers enter: sum {} (largest {:?}); outlets {:?}",
            ins.len(),
            ins.iter().sum::<i64>(),
            ins.iter().rev().take(4).collect::<Vec<_>>(),
            outs
        );
    }
}
