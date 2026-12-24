//! Lakes in the query (`docs/PHASE3_ARCHITECTURE.md` §12.18, issue #353 part 2).
//!
//! Each test has been seen to fail with the code it guards broken on purpose; the
//! pull request lists what was injected and what caught it.

use super::*;
use crate::worldgen::map::water::{DIP_REACH, KAPPA};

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
/// where a wet line may end: at sea level, on the shore of a lake (a block or less
/// from the outline), where the next line starts, or dried up. What is left stops on
/// dry land with water in it. Returns the pieces seen and those ends.
fn dangling(h: &Hydro, c: [f64; 2], half: f64, q: i32) -> (usize, Vec<(u8, i64, i64, u8)>) {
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
            || lakes.iter().any(|m| m.sdf(p.x, p.z).abs() < 1.0)
            || starts
                .iter()
                .any(|s| (s.0 - p.x).abs() < 1e-6 && (s.1 - p.z).abs() < 1e-6)
        {
            continue;
        }
        all.push((pc.level, pc.gx, pc.gz, pc.arm));
    }
    (out.len(), all)
}

/// The largest lake of map level 0 round the origin of a seed.
fn biggest_lake(h: &Hydro) -> Lake {
    lakes_of(h.maps(), 0)
        .into_iter()
        .filter(|l| l.level == 0)
        .max_by(|a, b| a.r.partial_cmp(&b.r).unwrap())
        .unwrap()
}

#[test]
fn a_wet_line_never_ends_on_dry_land_round_the_biggest_lake() {
    // Following a wet line down it reaches the sea, a lake's shore, a dried-up
    // stretch or another line; it never stops in between (the water of a level
    // was swallowed by a node of the line above that had none, §12.19). Level 3
    // (the voxels' footprint) and level 2.
    let h = lake_maps(1000);
    let l = biggest_lake(&h);
    let (n, ends) = dangling(&h, [l.x, l.z], 4000.0, 0);
    assert!(n > 5000, "{n} pieces");
    assert!(
        ends.is_empty(),
        "{} ends on dry land: {:?}",
        ends.len(),
        &ends[..ends.len().min(5)]
    );
    let (n, ends) = dangling(&h, [l.x, l.z], 4000.0, 600);
    assert!(n >= 40, "{n} pieces");
    assert!(
        ends.is_empty(),
        "level 2: {} ends on dry land: {:?}",
        ends.len(),
        ends
    );
}

#[test]
fn a_wet_line_never_ends_on_dry_land_elsewhere() {
    // Two other seeds, with the lakes off and on.
    for (seed, lakes) in [(2000u64, true), (3000, false)] {
        let h = if lakes {
            lake_maps(seed)
        } else {
            Hydro::new(Maps::new(seed))
        };
        let (n, ends) = dangling(&h, [30000.0, 30000.0], 4000.0, 0);
        assert!(n > 4000, "seed {seed}: {n} pieces");
        assert!(
            ends.is_empty(),
            "seed {seed}: {} ends on dry land: {:?}",
            ends.len(),
            &ends[..ends.len().min(5)]
        );
    }
}

#[test]
fn the_water_of_a_lake_goes_out_by_its_outlets() {
    // The prototype's rule takes nothing off a lake in a wet climate (the sea-level
    // evaporation is under 0.3 there); the rivers that leave carry at least what
    // the rivers that enter bring, on the voxels' map level. The river of the level
    // above runs past this lake, not through it (§12.19): its water is not in the
    // lake's own balance.
    let h = lake_maps(1000);
    let l = biggest_lake(&h);
    let mut out = Near::default();
    let e = 4.0 * l.r;
    h.near_area([l.x - e, l.z - e], [l.x + e, l.z + e], 0, &mut out);
    let (mut inflow, mut outflow, mut ins, mut outs) = (0i64, 0i64, 0, 0);
    for (_, pts) in out.pieces() {
        let (a, b) = (&pts[0], &pts[pts.len() - 1]);
        if l.sdf(b.x, b.z).abs() < 0.01 {
            inflow += b.q;
            ins += 1;
        }
        if l.sdf(a.x, a.z).abs() < 0.01 {
            outflow += a.q;
            outs += 1;
        }
    }
    assert!(ins >= 20 && outs >= 1, "{ins} in, {outs} out");
    assert!(outflow >= inflow, "{outflow} out, {inflow} in");
    assert!(outflow < 2 * inflow, "{outflow} out, {inflow} in");
}

/// Where a line ends and another starts, the water must not fall by more than dry
/// land takes along an edge (`water::downstream`, at most `KAPPA` x the length of
/// the longest edge, 2.43 spacings, in square roots of the water; a node on the line
/// of the level above has the water of that line, which loses it a whole edge of
/// that level at a time, and the level above takes its water from the one above
/// that: the edge of level 1, 2,048 blocks, counts on levels 2 and 3). Returns how many
/// joins were looked at and those where it falls more.
type Fall = (u8, i64, i64, i64, i64);

fn falls(h: &Hydro, c: [f64; 2], half: f64, q: i32) -> (usize, Vec<Fall>) {
    use std::collections::BTreeMap;
    let mut out = Near::default();
    let e = half + 1000.0;
    h.near_area([c[0] - e, c[1] - e], [c[0] + e, c[1] + e], q, &mut out);
    let key = |x: f64, z: f64| ((x * 64.0).round() as i64, (z * 64.0).round() as i64);
    // The water that leaves a join: the lines that start there.
    let mut leaving: BTreeMap<(i64, i64), Vec<i64>> = BTreeMap::new();
    for (_, pts) in out.pieces() {
        if pts[0].state == wet_state::WET {
            leaving
                .entry(key(pts[0].x, pts[0].z))
                .or_default()
                .push(pts[0].q);
        }
    }
    let (mut checked, mut bad) = (0, Vec::new());
    // Along one edge.
    for (pc, pts) in out.pieces() {
        let (f, p) = (pts[0], pts[pts.len() - 1]);
        if f.state != wet_state::WET || p.state != wet_state::WET {
            continue;
        }
        if (f.x - c[0]).abs() > half || (f.z - c[1]).abs() > half {
            continue;
        }
        checked += 1;
        let loss =
            KAPPA * 2.43 * SPACING[if pc.level >= 2 { 1 } else { pc.level as usize }] / 1000.0;
        let least = ((f.q as f64).sqrt() - loss).max(0.0);
        // (and a share of 1/DIP_REACH: the excess of a joined river fades)
        if p.q < (least * least) as i64 * (DIP_REACH as i64 - 1) / DIP_REACH as i64 {
            bad.push((pc.level, pc.gx, pc.gz, f.q, p.q));
        }
    }
    for (pc, pts) in out.pieces() {
        let p = pts[pts.len() - 1];
        if p.state != wet_state::WET || (p.x - c[0]).abs() > half || (p.z - c[1]).abs() > half {
            continue;
        }
        let Some(next) = leaving.get(&key(p.x, p.z)) else {
            continue;
        };
        let loss =
            KAPPA * 2.43 * SPACING[if pc.level >= 2 { 1 } else { pc.level as usize }] / 1000.0;
        let least = ((p.q as f64).sqrt() - loss).max(0.0);
        let least = (least * least) as i64;
        for &n in next {
            checked += 1;
            if n < least * (DIP_REACH as i64 - 1) / DIP_REACH as i64 {
                bad.push((pc.level, pc.gx, pc.gz, p.q, n));
            }
        }
    }
    // The worst first.
    bad.sort_by(|a, b| (a.4 * b.3).cmp(&(b.4 * a.3)));
    (checked, bad)
}

#[test]
fn the_water_does_not_fall_at_a_join_round_the_biggest_lake() {
    // Going down a wet line the water never falls by more than dry land takes
    // (a pinch after a junction was the line's own, smaller, water taking over
    // from the river that joined it, §12.19). Level 3 and level 2.
    let h = lake_maps(1000);
    let l = biggest_lake(&h);
    for (q, least) in [(0, 3000), (600, 20)] {
        let (n, bad) = falls(&h, [l.x, l.z], 4000.0, q);
        assert!(n > least, "q {q}: {n} joins");
        assert!(
            bad.is_empty(),
            "q {q}: {} of {n} joins lose water: {:?}",
            bad.len(),
            &bad[..bad.len().min(4)]
        );
    }
}

#[test]
fn the_water_does_not_fall_at_a_join_elsewhere() {
    let h = Hydro::new(Maps::new(2000));
    let (n, bad) = falls(&h, [30000.0, 30000.0], 4000.0, 0);
    assert!(n > 3000, "{n} joins");
    assert!(
        bad.is_empty(),
        "{} of {n} joins lose water: {:?}",
        bad.len(),
        &bad[..bad.len().min(4)]
    );
}

#[test]
fn the_outlet_of_the_biggest_lake_keeps_its_water_past_the_first_join() {
    // The river that leaves the lake with the most water (the picture of the
    // outlet, §12.19): going down it for 60 pieces its water never drops under
    // three quarters of what it left the lake with (a pinch: the river was 3
    // pixels wide for 60 after a join, 13% of its water, then 8 again).
    let h = lake_maps(1000);
    let l = biggest_lake(&h);
    let mut out = Near::default();
    let e = 4.0 * l.r;
    h.near_area([l.x - e, l.z - e], [l.x + e, l.z + e], 0, &mut out);
    let key = |x: f64, z: f64| ((x * 64.0).round() as i64, (z * 64.0).round() as i64);
    let (mut at, mut q0) = ((0, 0), 0);
    let mut starts = std::collections::BTreeMap::new();
    for (_, pts) in out.pieces() {
        let f = pts[0];
        if l.sdf(f.x, f.z).abs() < 0.01 && f.q > q0 {
            (at, q0) = (key(f.x, f.z), f.q);
        }
        starts
            .entry(key(f.x, f.z))
            .or_insert_with(Vec::new)
            .push(pts[pts.len() - 1]);
    }
    assert!(q0 > 1000, "an outlet with water: {q0}");
    let (mut worst, mut steps) = (q0, 0);
    for _ in 0..60 {
        let Some(next) = starts.get(&at) else { break };
        let n = next.iter().max_by_key(|p| p.q).unwrap();
        if n.state != wet_state::WET {
            break;
        }
        worst = worst.min(n.q);
        at = key(n.x, n.z);
        steps += 1;
    }
    assert!(steps >= 40, "followed {steps} pieces");
    assert!(
        worst * 4 >= q0 * 3,
        "{worst} of the outlet's {q0} after {steps} pieces"
    );
}

/// No lake holds water under the sea. A lake's water is its height with decision
/// 12 applied ([`lake_top`]): less than one block above the sea is the sea's level.
/// The far selection relies on it: a patch's box reaches no lower than the water
/// just under the sea (`far::maps_bound`'s `lowest_water`, `SEA_LEVEL - 1`), so a
/// lake's water under that would be drawn outside its box.
#[test]
fn no_lake_holds_water_under_the_sea() {
    let mut wet = vec![];
    for seed in [1000u64, 2000] {
        let maps = Maps::with_lakes(seed);
        for level in 0..3 {
            for l in lakes_of(&maps, level) {
                if let Some(top) = lake_top(&l) {
                    assert!(
                        top >= 0,
                        "seed {seed}: lake {} holds water {top}/256 blocks off the sea",
                        l.id
                    );
                    wet.push(l);
                }
            }
        }
    }
    assert!(wet.len() > 100, "{} lakes that hold water", wet.len());
    // The rule itself, at and under the sea, whatever height a lake has.
    for h in [-1_000_000, -257, -256, -1, 0, 255] {
        assert_eq!(lake_top(&Lake { h, ..wet[0] }), Some(0), "a lake at {h}");
    }
    assert_eq!(lake_top(&Lake { h: 256, ..wet[0] }), Some(256));
}

/// The river nodes of map level `level` (those a query draws lines for) in the square of
/// half side `half` round `c`: the node, its indices and its region's corner.
fn river_nodes(
    h: &Hydro,
    level: usize,
    c: [f64; 2],
    half: f64,
) -> Vec<(RiverNode, (i64, i64), (f64, f64))> {
    let r = REGION_NODES as i64;
    let rsz = r as f64 * SPACING[level];
    let mut all = Vec::new();
    for rz in ((c[1] - half) / rsz).floor() as i64..=((c[1] + half) / rsz).floor() as i64 {
        for rx in ((c[0] - half) / rsz).floor() as i64..=((c[0] + half) / rsz).floor() as i64 {
            let made = h.maps().made(RegionKey::new(level, rx, rz));
            let (ox, oz) = (rx as f64 * rsz, rz as f64 * rsz);
            for n in &made.water.nodes {
                let (x, z) = (ox + n.x as f64 / 256.0, oz + n.z as f64 / 256.0);
                let inside = (0..r as i16).contains(&n.ix) && (0..r as i16).contains(&n.iz);
                if inside
                    && n.state != wet_state::NEVER
                    && (x - c[0]).abs() <= half
                    && (z - c[1]).abs() <= half
                {
                    all.push((*n, (rx * r + n.ix as i64, rz * r + n.iz as i64), (ox, oz)));
                }
            }
        }
    }
    all
}

/// **What the bound of the walk leaves** (§12.30): a line looks [`LAKE_WALK`] nodes down
/// its river for the lake it runs into; the rule itself has no bound. From every river node
/// round lakes of the game's maps, on the three map levels the game asks, a walk four times
/// as long finds the lakes the short one stops short of, and how far each stands over the
/// node's lowest bed: the step that is left at the joint where the walk ends. It is under a
/// block everywhere looked at (flat land, where a river lies a fraction of a block under its
/// lake for kilometres), and the deep dips, which the issue is about, lie in the first nodes.
/// Prints, per number of nodes down, the lines under their lake and the deepest dip.
#[test]
fn a_lake_past_the_walk_stands_under_a_block_over_a_lines_bed() {
    const FAR: usize = 4 * LAKE_WALK;
    let mut count = [0usize; FAR + 1];
    let mut deepest = [0i32; FAR + 1];
    let mut nodes = 0usize;
    for seed in [1000u64, 2000, 3000] {
        let h = Hydro::new(Maps::for_the_game(crate::worldgen::maps_seed(seed)));
        let mut out = Near::default();
        for lake_level in 0..3usize {
            let lakes = small_lakes(&h, lake_level);
            let step = (lakes.len() / 12).max(1);
            for l in lakes.iter().step_by(step).take(12) {
                for level in lake_level.max(1)..=3 {
                    let half =
                        (LAKE_REACH * l.r + 12.0 * SPACING[level]).min(6000.0 * (4 - level) as f64);
                    for (n, at, corner) in river_nodes(&h, level, [l.x, l.z], half) {
                        nodes += 1;
                        let near = h.lake_ahead(&mut out, level, at, &n, corner, LAKE_WALK);
                        let far = h.lake_ahead(&mut out, level, at, &n, corner, FAR);
                        assert!(
                            near.is_none() || far == near,
                            "the first lake down the river is one lake"
                        );
                        // The lowest bed of the node's lines: the end they share.
                        let low = bed_height(n.h_mid as i64);
                        if let Some((top, hop)) = far.filter(|(top, _)| *top > low) {
                            count[hop] += 1;
                            deepest[hop] = deepest[hop].max(top - low);
                        }
                    }
                }
            }
        }
    }
    println!(
        "{nodes} river nodes; lines under the lake ahead, by nodes down (count, deepest/256):"
    );
    for hop in 1..=FAR {
        println!("  {hop}: {} {}", count[hop], deepest[hop]);
    }
    let (held, left): (usize, usize) = (
        count[..=LAKE_WALK].iter().sum(),
        count[LAKE_WALK + 1..].iter().sum(),
    );
    let worst = deepest[LAKE_WALK + 1..].iter().copied().max().unwrap_or(0);
    println!("{held} held by the walk, {left} past it, the deepest of those {worst}/256");
    assert!(nodes > 1000 && held > 0, "{nodes} nodes, {held} held");
    assert!(
        worst < 256,
        "a lake past the walk stands {worst}/256 over a line's bed"
    );
}

/// **A line that takes its lake's level is the same line from every question** (§12.30):
/// the lines round a lake, asked for in one large area, are the lines a small question at
/// each of them returns from a scratch that has drawn nothing else, among them lines that
/// stand at the level of a lake another node's line enters.
#[test]
fn a_line_held_by_the_lake_ahead_is_the_same_from_any_place() {
    let (mut compared, mut held) = (0usize, 0usize);
    for seed in [1000u64, 2000] {
        let h = Hydro::new(Maps::for_the_game(crate::worldgen::maps_seed(seed)));
        let old = h.clone().walking(0);
        for level in [1usize, 2] {
            for l in small_lakes(&h, 1).iter().rev() {
                if compared >= 40 * (seed as usize / 1000) {
                    break;
                }
                let e = LAKE_REACH * l.r + 6.0 * SPACING[level];
                let (min, max) = ([l.x - e, l.z - e], [l.x + e, l.z + e]);
                let (mut big, mut was) = (Near::default(), Near::default());
                h.near_area_of_level(min, max, level, &mut big);
                old.near_area_of_level(min, max, level, &mut was);
                for ((p, pts), (_, before)) in big.pieces().zip(was.pieces()) {
                    if pts == before {
                        continue;
                    }
                    held += 1;
                    // Asked alone, at the line's own first point.
                    let mut small = Near::default();
                    let c = pts[0];
                    h.near_area_of_level(
                        [c.x - 1.0, c.z - 1.0],
                        [c.x + 1.0, c.z + 1.0],
                        level,
                        &mut small,
                    );
                    let (_, alone) = small
                        .pieces()
                        .find(|(q, qs)| {
                            (q.level, q.gx, q.gz, q.arm) == (p.level, p.gx, p.gz, p.arm)
                                && qs[0].x == c.x
                                && qs[0].z == c.z
                        })
                        .expect("the line is in the small answer");
                    assert_eq!(
                        pts, alone,
                        "seed {seed} level {level}: node ({}, {})",
                        p.gx, p.gz
                    );
                    compared += 1;
                }
            }
        }
    }
    println!("{held} lines stand at the level of a lake ahead, {compared} asked alone");
    assert!(compared >= 10, "{compared}");
}

#[test]
#[ignore]
fn dbg_joint() {
    for (seed, level, id) in [
        (1000u64, 2usize, 0x8d5fa96a45b50575u64),
        (2000, 2, 0xc7d537bd95a1cc3b),
        (1000, 2, 0xbf0108aef4971d0a),
        (2000, 2, 0x6ba691cb8312880),
    ] {
        let h = Hydro::new(Maps::for_the_game(crate::worldgen::maps_seed(seed)));
        let old = h.clone().walking(0);
        let l = *lakes_of(h.maps(), 1)
            .iter()
            .find(|l| l.id == id)
            .expect("lake");
        let top = bed_height(l.h);
        println!(
            "== seed {seed} level {level} lake {id:x} level {} r {:.0} top {top}",
            l.level, l.r
        );
        let e = LAKE_REACH * l.r + 8.0 * SPACING[level];
        let (mut a, mut b) = (Near::default(), Near::default());
        h.near_area_of_level([l.x - e, l.z - e], [l.x + e, l.z + e], level, &mut a);
        old.near_area_of_level([l.x - e, l.z - e], [l.x + e, l.z + e], level, &mut b);
        for m in a.lakes() {
            println!(
                "  lake {:x} lvl {} r {:.0} top {} dry {} at ({:.0},{:.0})",
                m.id,
                m.level,
                m.r,
                bed_height(m.h),
                m.dry,
                m.x,
                m.z
            );
        }
        let ps: Vec<_> = a.pieces().collect();
        let os: Vec<_> = b.pieces().collect();
        let mut at: Vec<usize> = (0..ps.len())
            .filter(|&i| {
                let end = ps[i].1[ps[i].1.len() - 1];
                end.bed == top && l.sdf(end.x, end.z).abs() < 1.5
            })
            .collect();
        for hop in 0..4 {
            let mut next = Vec::new();
            for &i in &at {
                let (p, pts) = ps[i];
                let o = os[i].1;
                let sd = |q: &PiecePoint| {
                    a.lakes()
                        .iter()
                        .map(|m| m.sdf(q.x, q.z))
                        .fold(f64::MAX, f64::min)
                };
                println!(
                    "  hop {hop} piece ({},{}) arm {} n {} state {}..{} bed {}..{} (was {}..{}) max {} sdf first {:.0} last {:.0} at ({:.0},{:.0})->({:.0},{:.0})",
                    p.gx, p.gz, p.arm, pts.len(), pts[0].state, pts[pts.len() - 1].state,
                    pts[0].bed, pts[pts.len() - 1].bed, o[0].bed, o[o.len() - 1].bed,
                    pts.iter().map(|q| q.bed).max().unwrap(),
                    sd(&pts[0]), sd(&pts[pts.len() - 1]),
                    pts[0].x, pts[0].z, pts[pts.len() - 1].x, pts[pts.len() - 1].z
                );
                for k in 0..ps.len() {
                    let q = ps[k].1;
                    let last = q[q.len() - 1];
                    if k != i && (last.x - pts[0].x).abs() < 0.5 && (last.z - pts[0].z).abs() < 0.5
                    {
                        println!(
                            "      joint with ({},{}) arm {}: rise {}",
                            ps[k].0.gx,
                            ps[k].0.gz,
                            ps[k].0.arm,
                            pts[0].bed - last.bed
                        );
                        next.push(k);
                    }
                }
            }
            at = next;
        }
    }
}
