//! The query of the rivers (`docs/PHASE3_ARCHITECTURE.md` §12.17, issue #353).
//!
//! Each test has been seen to fail with the code it guards broken on purpose; the
//! pull request lists what was injected and what caught it.

use super::*;
use crate::worldgen::map::check::sites;
use crate::worldgen::map::node::NodeGrid;
use crate::worldgen::map::steepness::RangeSteepness;
use crate::worldgen::map::{Region, RegionBuilder, Window, MARGIN};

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
    b.patch(
        level,
        rx * r - 1,
        rz * r - 1,
        REGION_NODES + 2,
        REGION_NODES + 2,
    )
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
    bed_height(h)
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
    for j in 1..g.h - 1 {
        for i in 1..g.w - 1 {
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
    // Some from the whole middle, and some from the edge, whose arms lie in the
    // next region.
    let edge = |v: usize| {
        let (i, j) = (v % g.w, v / g.w);
        i == 1 || j == 1 || i == g.w - 2 || j == g.h - 2
    };
    let (edges, middle): (Vec<_>, Vec<_>) = all.into_iter().partition(|&(v, _)| edge(v));
    let pick = |v: Vec<(usize, u8)>, n: usize| {
        let step = (v.len() / n.max(1)).max(1);
        v.into_iter().step_by(step).take(n).collect::<Vec<_>>()
    };
    let mut out = pick(middle, count);
    out.extend(pick(edges, count / 2 + 1));
    out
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
                    lakes: false,
                    lake_list: &[],
                };
                for (v, arm) in some_rivers(&g, 4) {
                    let line = reference(&env, level, &g, v, arm);
                    let want = trimmed(&line);
                    if want.is_empty() {
                        continue;
                    }
                    let at = want[want.len() / 2];
                    h.collect(
                        [at.x - 1.0, at.z - 1.0],
                        [at.x + 1.0, at.z + 1.0],
                        None,
                        (level, 0.0),
                        &mut out,
                    );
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

/// Whether region `a` has a wet node that runs into the sea within three nodes
/// of its border on the side `(dx, dz)`.
fn mouth_near_border(a: &Region, (dx, dz): (i64, i64)) -> bool {
    let r = REGION_NODES;
    (0..r).any(|j| {
        (0..r).any(|i| {
            let near = (dx > 0 && i >= r - 3)
                || (dx < 0 && i < 3)
                || (dz > 0 && j >= r - 3)
                || (dz < 0 && j < 3);
            near && a.grid.nodes[j * r + i].flags & flag::END != 0
                && a.water
                    .get(i as i16, j as i16)
                    .is_some_and(|w| w.state == wet_state::WET)
        })
    })
}

/// Regions of map level 3 round the first site of that level, six by six.
fn square_of_regions(b: &mut RegionBuilder<RangeSteepness>) -> Vec<(i64, i64)> {
    let (_, rx0, rz0) = sites(b).into_iter().find(|s| s.0 == 3).unwrap();
    let mut v = Vec::new();
    for dz in -3..3 {
        for dx in -3..3 {
            v.push((rx0 + dx, rz0 + dz));
        }
    }
    v
}

#[test]
fn two_regions_give_the_same_water_at_a_river_mouth() {
    // Decision 12. Two neighbouring regions of map level 3 each compute the nodes
    // along their border: a river that has been cut down to the sea's height in
    // one window can stand a fraction of a block higher in the other (the issue
    // found 2/256 against 61/256 at a mouth). Where a node of one region stands in
    // the margin of the next, the two say the same once water under one block is
    // drawn at sea level; the state and the water of every river node there are
    // the same outright.
    let (mut nodes, mut mouths, mut raw) = (0usize, 0usize, 0usize);
    for seed in SEEDS {
        let mut b = builder(seed, false);
        for (ax, az) in square_of_regions(&mut b) {
            let a = b.region(3, ax, az);
            for (bx, bz) in [(ax + 1, az), (ax, az + 1), (ax - 1, az), (ax, az - 1)] {
                if !mouth_near_border(&a, (bx - ax, bz - az)) {
                    continue;
                }
                let g = b.window(&Window::of_region(3, bx, bz, MARGIN[3]));
                for j in 0..REGION_NODES {
                    for i in 0..REGION_NODES {
                        let (gx, gz) = (a.grid.x0 + i as i64, a.grid.z0 + j as i64);
                        // Nodes of `a` within three of the other region.
                        let (di, dj) = (
                            (bx * 64 - gx).max(gx - (bx * 64 + 63)).max(0),
                            (bz * 64 - gz).max(gz - (bz * 64 + 63)).max(0),
                        );
                        if di.max(dj) == 0 || di.max(dj) > 3 {
                            continue;
                        }
                        let (wi, wj) = ((gx - g.x0) as usize, (gz - g.z0) as usize);
                        let (na, nb) =
                            (&a.grid.nodes[j * REGION_NODES + i], &g.nodes[wj * g.w + wi]);
                        let (wa, wb) = (
                            a.water
                                .get(i as i16, j as i16)
                                .map_or((0, 0), |w| (w.state, w.q)),
                            (
                                g.water[wj * g.w + wi].state,
                                if g.water[wj * g.w + wi].state == wet_state::WET {
                                    g.water[wj * g.w + wi].q
                                } else {
                                    0
                                },
                            ),
                        );
                        nodes += 1;
                        mouths += (na.flags & flag::END != 0 && wa.0 == wet_state::WET) as usize;
                        let (ha, hb) = (na.key >> 20, nb.key >> 20);
                        raw += (ha != hb) as usize;
                        assert_eq!(
                            snap(ha),
                            snap(hb),
                            "seed {seed}, nodes {gx} {gz}: {ha} against {hb}"
                        );
                        assert_eq!(
                            snap(na.mid >> 20),
                            snap(nb.mid >> 20),
                            "seed {seed}, nodes {gx} {gz}: mid"
                        );
                        assert_eq!(wa, wb, "seed {seed}, nodes {gx} {gz}: the water");
                    }
                }
            }
        }
    }
    eprintln!(
        "{nodes} border nodes, {mouths} river mouths among them, {raw} with another raw height"
    );
    assert!(nodes > 500 && mouths > 0, "{nodes} nodes, {mouths} mouths");
}

#[test]
fn water_under_a_block_above_the_sea_is_at_the_sea() {
    // Decision 12 on what the query returns: no bed lies between the sea (0) and
    // one block above it, and the lines of the river mouths do reach the sea.
    let (mut at_sea, mut points) = (0usize, 0usize);
    for seed in SEEDS {
        let mut b = builder(seed, false);
        let h = Hydro::new(maps(seed, false));
        let mut out = Near::default();
        for (rx, rz) in square_of_regions(&mut b) {
            let a = b.region(3, rx, rz);
            if !a.grid.nodes.iter().any(|n| n.flags & flag::END != 0) {
                continue;
            }
            let (x0, z0) = (rx as f64 * 2048.0, rz as f64 * 2048.0);
            h.near_area([x0, z0], [x0 + 2048.0, z0 + 2048.0], 0, &mut out);
            for (_, pts) in out.pieces() {
                for p in pts {
                    points += 1;
                    at_sea += (p.bed == 0) as usize;
                    assert!(
                        p.bed == 0 || p.bed >= 256,
                        "a bed of {}/256 above the sea",
                        p.bed
                    );
                }
            }
        }
    }
    assert!(
        points > 1_000 && at_sea > 0,
        "{points} points, {at_sea} at the sea"
    );
}

#[test]
fn the_network_is_the_same_from_any_vantage_point() {
    // `near` at 1,000 points on the borders of regions, three ways: from maps with
    // a cold cache, in the reverse order from maps warmed by a place 50 km away,
    // and from maps whose regions were made by 8 threads in shuffled orders:
    // bit-identical pieces (positions, beds, water), on every platform.
    let total = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for (seed, rock) in [(1000, false), (2000, true)] {
            let total = &total;
            sc.spawn(move || {
                let mut b = builder(seed, rock);
                let squares = square_of_regions(&mut b);
                // 500 points on the borders (the lines between regions) of the square.
                let (rx0, rz0) = squares[0];
                let mut points = Vec::new();
                let mut k = 0u64;
                while points.len() < 500 {
                    k += 1;
                    let t = (k * 7919 % 1000) as f64 / 1000.0 * 4.0 * 2048.0;
                    let line = (k % 5) as f64 * 2048.0;
                    let (x, z) = if k.is_multiple_of(2) {
                        (rx0 as f64 * 2048.0 + line, rz0 as f64 * 2048.0 + t)
                    } else {
                        (rx0 as f64 * 2048.0 + t, rz0 as f64 * 2048.0 + line)
                    };
                    points.push([x, z]);
                }
                let ask = |h: &Hydro, order: &mut dyn Iterator<Item = usize>| {
                    let mut got: Vec<Near> = Vec::new();
                    let mut res: Vec<(usize, Near)> = Vec::new();
                    for i in order {
                        let mut n = Near::default();
                        h.near_into(points[i][0], points[i][1], 200.0, 0, &mut n);
                        res.push((i, n));
                    }
                    res.sort_by_key(|r| r.0);
                    got.extend(res.into_iter().map(|r| r.1));
                    got
                };
                // 1: cold maps, in order.
                let cold = Hydro::new(maps(seed, rock));
                let one = ask(&cold, &mut (0..points.len()));
                // 2: warmed 50 km away first, then in reverse.
                let warm = Hydro::new(maps(seed, rock));
                let mut far = Near::default();
                warm.near_into(
                    rx0 as f64 * 2048.0 + 50_000.0,
                    rz0 as f64 * 2048.0,
                    200.0,
                    0,
                    &mut far,
                );
                let two = ask(&warm, &mut (0..points.len()).rev());
                // 3: regions made by 8 threads in shuffled orders.
                let shuffled = maps(seed, rock);
                let mut keys: Vec<RegionKey> = Vec::new();
                for &(rx, rz) in &squares {
                    for level in 0..4 {
                        let (n, r) = (1i64 << (3 * (3 - level)), level);
                        let _ = r;
                        let key = RegionKey::new(level, rx.div_euclid(n), rz.div_euclid(n));
                        if !keys.contains(&key) {
                            keys.push(key);
                        }
                    }
                }
                std::thread::scope(|s2| {
                    for t in 0..8u64 {
                        let (m, mut ks) = (shuffled.clone(), keys.clone());
                        s2.spawn(move || {
                            let mut x = 0x9e3779b97f4a7c15u64.wrapping_mul(t + 1);
                            for i in (1..ks.len()).rev() {
                                x ^= x << 13;
                                x ^= x >> 7;
                                x ^= x << 17;
                                ks.swap(i, (x % (i as u64 + 1)) as usize);
                            }
                            for k in ks {
                                let _ = m.made(k);
                            }
                        });
                    }
                });
                let three = ask(&Hydro::new(shuffled), &mut (0..points.len()));
                let mut pieces = 0;
                for i in 0..points.len() {
                    assert!(
                        one[i] == two[i],
                        "seed {seed}: the cold and the warmed disagree at {:?}",
                        points[i]
                    );
                    assert!(
                        one[i] == three[i],
                        "seed {seed}: the shuffled disagree at {:?}",
                        points[i]
                    );
                    pieces += one[i].len();
                }
                total.fetch_add(pieces, std::sync::atomic::Ordering::Relaxed);
            });
        }
    });
    assert!(total.into_inner() > 300, "the points must meet rivers");
}

fn ids(n: &Near) -> Vec<(u8, i64, i64, u8)> {
    n.pieces()
        .map(|(p, _)| (p.level, p.gx, p.gz, p.arm))
        .collect()
}

fn widest(pts: &[PiecePoint]) -> f64 {
    pts.iter()
        .map(|p| 2.0 * p.half_width as f64)
        .fold(0.0, f64::max)
}

#[test]
fn a_far_view_leaves_out_the_channels_it_cannot_see() {
    // `near_lod` with a footprint of `q` blocks keeps exactly the pieces that are
    // `q / 32` across somewhere; `near` is `near_lod` with nothing left out and
    // lies inside the area form's answer.
    let mut b = builder(1000, false);
    let (_, rx0, rz0) = sites(&mut b).into_iter().find(|s| s.0 == 3).unwrap();
    let h = Hydro::new(maps(1000, false));
    let (mut all_pieces, mut dropped) = (0usize, 0usize);
    for k in 0..12 {
        let (x, z) = (
            rx0 as f64 * 2048.0 + (k % 4) as f64 * 1300.0,
            rz0 as f64 * 2048.0 + (k / 4) as f64 * 1700.0,
        );
        let full = h.near(x, z, 600.0);
        let mut area = Near::default();
        h.near_area([x - 600.0, z - 600.0], [x + 600.0, z + 600.0], 0, &mut area);
        let in_area = ids(&area);
        assert!(
            ids(&full).iter().all(|i| in_area.contains(i)),
            "near is inside the area form"
        );
        assert_eq!(full, h.near_lod(x, z, 600.0, 0), "q 0 leaves nothing out");
        all_pieces += full.len();
        // Footprints of every map level; the level asked for is the ground's.
        for q in [64, 256, 1024, 4096] {
            let level = lod_level(q);
            let mut every = Near::default();
            let area = ([x - 600.0, z - 600.0], [x + 600.0, z + 600.0]);
            h.collect(
                area.0,
                area.1,
                Some(([x, z], 600.0)),
                (level, 0.0),
                &mut every,
            );
            let lod = h.near_lod(x, z, 600.0, q);
            let want = q as f64 / 32.0;
            for (p, pts) in lod.pieces() {
                assert!(
                    widest(pts) >= want,
                    "{p:?} is {} across at q {q}",
                    widest(pts)
                );
            }
            for (p, pts) in every.pieces() {
                let kept = ids(&lod).contains(&(p.level, p.gx, p.gz, p.arm));
                assert_eq!(
                    kept,
                    widest(pts) >= want,
                    "{p:?}: {} across at q {q}",
                    widest(pts)
                );
            }
            dropped += every.len() - lod.len();
        }
    }
    assert!(
        all_pieces > 20 && dropped > 10,
        "{all_pieces} pieces, {dropped} left out"
    );
}

#[test]
fn a_river_is_one_line() {
    // A question is answered from one map level, the one whose ground is drawn at
    // the footprint (`lod_level`): no query returns pieces of two levels, whatever
    // the footprint, so that a river is cut as one channel and not as the three
    // that its trunk, valley and stream lines would make. The footprints are the
    // edges of the levels' ranges and beyond them.
    let mut b = builder(1000, false);
    let sites = sites(&mut b);
    let h = Hydro::new(maps(1000, false));
    let mut out = Near::default();
    let mut seen = [0usize; 4];
    for &(level, rx, rz) in sites.iter().filter(|s| s.0 >= 1) {
        let rsz = REGION_NODES as f64 * SPACING[level];
        let (x, z) = ((rx as f64 + 0.5) * rsz, (rz as f64 + 0.5) * rsz);
        // Centre on the widest channel of the level, where the coarse footprints
        // that keep any channel at all can find one.
        let mut every = Near::default();
        h.collect(
            [x - 12.0 * SPACING[level], z - 12.0 * SPACING[level]],
            [x + 12.0 * SPACING[level], z + 12.0 * SPACING[level]],
            None,
            (level, 0.0),
            &mut every,
        );
        let mut wide = (0.0, x, z);
        for (_, pts) in every.pieces() {
            for p in pts {
                if p.half_width as f64 > wide.0 {
                    wide = (p.half_width as f64, p.x, p.z);
                }
            }
        }
        let (_, x, z) = wide;
        for q in [0, 1, 8, 511, 512, 1024, 2047, 2048, 4096, 100_000] {
            h.near_into(x, z, 3.0 * SPACING[lod_level(q)], q, &mut out);
            for (p, _) in out.pieces() {
                assert_eq!(p.level as usize, lod_level(q), "q {q} at ({x}, {z})");
                seen[p.level as usize] += 1;
            }
        }
    }
    // (Map level 1 is asked for at 2,048 blocks and more, which keeps channels 64
    // across: too rare to count on in a box of this size.)
    eprintln!("pieces seen per level: {seen:?}");
    assert!(
        seen[2] > 0 && seen[3] > 0,
        "pieces seen per level: {seen:?}"
    );
}

#[test]
fn the_finest_level_carries_every_river() {
    // The query leaves the coarse levels out because the next finer level holds
    // the same river. So for the wet points of a coarse line (away from the coast:
    // the bed 4 blocks up) the next finer level has a wet line within half a
    // spacing of the coarse level (the finer climb starts from the coarse line and
    // takes its water; its valley is where its own ground has it), carrying about
    // the same water. The distances and the water ratios are printed.
    let (mut out, mut fine) = (Near::default(), Near::default());
    let mut dist: Vec<f64> = vec![];
    let mut ratio: Vec<f64> = vec![];
    let mut missing = 0usize;
    for seed in [1000, 2000] {
        let mut b = builder(seed, false);
        let sites = sites(&mut b);
        let h = Hydro::new(maps(seed, false));
        for (level, &sp) in SPACING.iter().enumerate().take(3) {
            let &(_, rx, rz) = sites.iter().find(|s| s.0 == level).unwrap();
            let rsz = REGION_NODES as f64 * sp;
            let c = [(rx as f64 + 0.5) * rsz, (rz as f64 + 0.5) * rsz];
            let (lo, hi) = (
                [c[0] - 4.0 * sp, c[1] - 4.0 * sp],
                [c[0] + 4.0 * sp, c[1] + 4.0 * sp],
            );
            h.collect(lo, hi, None, (level, 0.0), &mut out);
            let mut points = vec![];
            for (_, pts) in out.pieces() {
                for w in pts.windows(2) {
                    if w[0].state == wet_state::WET
                        && w[1].state == wet_state::WET
                        && w[0].bed >= 1024
                    {
                        points.push((w[0].x, w[0].z, w[0].q));
                    }
                }
            }
            let step = (points.len() / 40).max(1);
            for &(x, z, q) in points.iter().step_by(step) {
                let bound = sp / 2.0;
                h.collect(
                    [x - bound, z - bound],
                    [x + bound, z + bound],
                    None,
                    (level + 1, 0.0),
                    &mut fine,
                );
                // The nearest wet fine line; its water is the largest among the wet
                // points within a twentieth of a spacing of that distance (at a
                // junction the nearest point can belong to the small branch).
                let (mut best, mut qs) = (f64::MAX, 0i64);
                let wet: Vec<(f64, i64)> = fine
                    .pieces()
                    .flat_map(|(_, pts)| pts.windows(2))
                    .filter(|w| w[0].state == wet_state::WET && w[1].state == wet_state::WET)
                    .map(|w| {
                        (
                            segment_distance([x, z], [w[0].x, w[0].z], [w[1].x, w[1].z]),
                            w[0].q,
                        )
                    })
                    .collect();
                for &(d, _) in &wet {
                    best = best.min(d);
                }
                for &(d, w) in &wet {
                    if d <= best + sp / 20.0 {
                        qs = qs.max(w);
                    }
                }
                if best > bound {
                    missing += 1;
                } else {
                    dist.push(best / sp);
                    ratio.push(qs as f64 / q as f64);
                }
            }
        }
    }
    dist.sort_by(|a, b| a.total_cmp(b));
    ratio.sort_by(|a, b| a.total_cmp(b));
    let at = |v: &[f64], p: usize| v[(v.len() - 1) * p / 100];
    eprintln!(
        "{} coarse points, {missing} with no finer line within half a spacing; distance in coarse spacings p50 {:.3} p90 {:.3} max {:.3}; water ratio p5 {:.2} p50 {:.2} p95 {:.2}",
        dist.len() + missing,
        at(&dist, 50), at(&dist, 90), at(&dist, 100), at(&ratio, 5), at(&ratio, 50), at(&ratio, 95)
    );
    assert!(dist.len() > 30, "{} points compared", dist.len());
    assert_eq!(missing, 0, "a coarse river without a finer line");
    // Not a trunk that is much thinner on the finer level.
    assert!(at(&ratio, 5) >= 0.8, "water ratio p5 {}", at(&ratio, 5));
    assert!(
        (0.9..=1.1).contains(&at(&ratio, 50)),
        "water ratio p50 {}",
        at(&ratio, 50)
    );
}

#[test]
fn a_nodes_box_holds_every_line_through_it() {
    // The box a region keeps for each river node (what the query skips a node by)
    // holds every point of every line through the node, the warp and the widest
    // channel included: on every map level, plain and with rock.
    let mut lines = 0usize;
    for rock in [false, true] {
        let seed = 1000;
        let mut b = builder(seed, rock);
        for (level, rx, rz) in sites(&mut b) {
            let region = b.region(level, rx, rz);
            let g = ring(&mut b, level, rx, rz);
            let wb = Window::of_region(level, rx, rz, MARGIN[level]);
            let (blo, bhi) = wb.blocks();
            let seas = NearSeas::over(blo, bhi);
            let sampler = LandSampler::new(b.land(), &seas);
            let near = b.steepness().near(
                [blo[0] as f64, blo[1] as f64],
                [bhi[0] as f64, bhi[1] as f64],
            );
            let env = LineEnv {
                seed,
                land: &sampler,
                steep: b.steepness(),
                near: &near,
                water: None,
                lakes: false,
                lake_list: &[],
            };
            let rsz = REGION_NODES as f64 * SPACING[level];
            let (ox, oz) = (rx as f64 * rsz, rz as f64 * rsz);
            for j in 1..g.h - 1 {
                for i in 1..g.w - 1 {
                    let v = j * g.w + i;
                    let (ix, iz) = (i as i16 - 1, j as i16 - 1);
                    let Some(node) = region
                        .water
                        .get(ix, iz)
                        .filter(|n| n.state != wet_state::NEVER)
                    else {
                        continue;
                    };
                    let up = g.ups(v);
                    let arms: Vec<u8> = if up.count == 0 {
                        vec![8]
                    } else {
                        (0..up.count)
                            .map(|z| (0..8u8).find(|&d| g.step(v, d) == up.nodes[z]).unwrap())
                            .collect()
                    };
                    for arm in arms {
                        let pts = reference(&env, level, &g, v, arm);
                        for p in trimmed(&pts) {
                            lines += 1;
                            let b = node.bbox;
                            // The box lies within `REACH` spacings of the node.
                            let (nx, nz) = (node.x as f64 / 256.0, node.z as f64 / 256.0);
                            let reach = REACH * SPACING[level];
                            assert!(
                                b[0] as f64 >= nx - reach && b[2] as f64 <= nx + reach
                                    && b[1] as f64 >= nz - reach && b[3] as f64 <= nz + reach,
                                "level {level}: the box {b:?} of ({nx}, {nz}) is more than {REACH} spacings wide"
                            );
                            assert!(
                                p.x >= ox + b[0] as f64 && p.x <= ox + b[2] as f64
                                    && p.z >= oz + b[1] as f64 && p.z <= oz + b[3] as f64,
                                "seed {seed} rock {rock}, level {level}, node {ix} {iz}, arm {arm}: ({}, {}) outside {:?}",
                                p.x - ox, p.z - oz, b
                            );
                        }
                    }
                }
            }
        }
    }
    assert!(lines > 10_000, "{lines} points checked");
}

#[test]
fn a_kept_scratch_gives_the_answers_of_a_fresh_one() {
    // The lines a `Near` remembers between calls change no answer: a walk with one
    // kept `Near` (and a second `Hydro` of other maps in between, which must not
    // leak into it, nor it into the other's answer) returns what a fresh `Near` returns at every step.
    let mut b = builder(1000, false);
    let (_, rx0, rz0) = sites(&mut b).into_iter().find(|s| s.0 == 3).unwrap();
    let (h, other) = (Hydro::new(maps(1000, false)), Hydro::new(maps(2000, false)));
    let mut kept = Near::default();
    let mut met = 0usize;
    for k in 0..300 {
        let (x, z) = (
            rx0 as f64 * 2048.0 + (k % 30) as f64 * 97.0,
            rz0 as f64 * 2048.0 + (k / 30) as f64 * 500.0,
        );
        if k % 50 == 49 {
            other.near_into(x, z, 300.0, 0, &mut kept);
            assert!(
                kept == other.near(x, z, 300.0),
                "step {k}: the other maps' answer"
            );
        }
        h.near_into(x, z, 300.0, 0, &mut kept);
        assert!(kept == h.near(x, z, 300.0), "step {k}");
        met += kept.len();
    }
    assert!(met > 50, "{met} pieces met");
}

#[test]
fn a_kept_scratch_is_never_taken_for_the_maps_of_another_world() {
    // One kept `Near` is asked of maps that are then dropped, and at once of maps of
    // another seed made in their place; the allocator is free to give the new maps
    // the address the old ones had (with the address alone kept as the owner it did, in
    // the first round). Every answer is a fresh `Near`'s. Keeping only the address
    // of the maps would take the new world for the old one.
    let mut kept = Near::default();
    let (mut met, mut comebacks) = (0usize, 0usize);
    for round in 0..ROUNDS {
        let old = Hydro::new(maps(1000, false));
        old.near_into(0.0, 0.0, 2000.0, 0, &mut kept);
        let address = Arc::as_ptr(old.maps());
        drop(old);
        let new = Hydro::new(maps(2000, false));
        comebacks += (Arc::as_ptr(new.maps()) == address) as usize;
        new.near_into(0.0, 0.0, 2000.0, 0, &mut kept);
        assert!(kept == new.near(0.0, 0.0, 2000.0), "round {round}");
        met += kept.len();
    }
    eprintln!("{comebacks} of {ROUNDS} rounds gave the new maps the old address");
    assert_eq!(
        comebacks, 0,
        "a scratch holds the old allocation, so its address is not free"
    );
    assert!(met > 20, "{met} pieces met");
}

const ROUNDS: usize = 2;
