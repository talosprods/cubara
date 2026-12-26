//! The properties of the machinery around the maps (`docs/PHASE3_ARCHITECTURE.md`
//! §12.11, issue #350 part 2): the cache, the ground at a point, the far levels,
//! the bound over an area, who makes regions, and the shape of the world.
//!
//! Each has been seen to fail with the code it guards broken on purpose; the pull
//! request lists what was injected and what caught it.

use std::sync::Arc;

use super::cache::RegionKey;
use super::check::world_shape;
use super::hashing::{hash, hi01, lo01};
use super::maps::{lod_level, wanted, Maps, Tile, View, LOD_SWITCH, VALLEY_SQUARE};
use super::steepness::REACH;
use super::*;
use crate::worldgen::SEA_LEVEL;

/// Places of a seed to look at: at a coast, inland, and further inland, found
/// from the land field (blocks).
fn places(maps: &Maps) -> Vec<(f64, f64)> {
    let mut out = vec![];
    for (lo, hi, step) in [
        (0.03, 0.08, 4096.0),
        (0.25, 0.40, 8192.0),
        (0.5, 0.9, 16384.0),
    ] {
        if let Some(p) = maps.land().find_place(lo, hi, step) {
            out.push(p);
        }
    }
    assert!(out.len() >= 2, "the seed has land to look at");
    out
}

/// Columns on and around region borders of map levels 3 and 2 near a place.
fn border_columns(p: (f64, f64)) -> Vec<(i32, i32)> {
    let mut out = vec![];
    for size in [2048i32, 16_384] {
        let (bx, bz) = (
            (p.0 as i32).div_euclid(size) * size,
            (p.1 as i32).div_euclid(size) * size,
        );
        for (dx, dz) in [(-1, -1), (0, 0), (1, 5)] {
            out.push((bx + dx, bz + dz));
            out.push((bx + size + dx, bz + 40 + dz));
        }
    }
    out
}

#[test]
fn a_cold_cache_and_one_warmed_from_far_away_agree() {
    for seed in [1000u64, 2000, 3000] {
        let cold = Maps::new(seed);
        // A cache that keeps a handful of regions of each map level, warmed from the other side of the
        // world, in another order, so it has evicted and re-made what it gave.
        let warm = Maps::with_keep(seed, [5, 5, 6, 6]);
        for k in 0..6i64 {
            let (x, z) = (
                (hash(seed, k, 1) % 4_000_000) as i32 - 2_000_000,
                (hash(seed, k, 2) % 4_000_000) as i32 - 2_000_000,
            );
            warm.ground(x, z);
            warm.ground_lod(x, z, 600);
        }
        for p in places(&cold) {
            // Warm it at the place too, from a corner no query below starts at.
            warm.ground(p.0 as i32 + 3000, p.1 as i32 - 5000);
            for (x, z) in border_columns(p) {
                assert_eq!(
                    cold.ground(x, z),
                    warm.ground(x, z),
                    "seed {seed}: ground {x} {z}"
                );
                for q in [8, 511, 512, 2048] {
                    assert_eq!(
                        cold.ground_lod(x, z, q),
                        warm.ground_lod(x, z, q),
                        "seed {seed}: ground_lod {x} {z} q {q}"
                    );
                }
            }
            // The rivers of the parent regions too, bit for bit.
            for (level, spacing) in SPACING.iter().enumerate().take(3) {
                let size = (REGION_NODES as f64 * spacing) as i64;
                let (rx, rz) = ((p.0 as i64).div_euclid(size), (p.1 as i64).div_euclid(size));
                assert_eq!(
                    cold.region(level, rx, rz).fingerprint(),
                    warm.region(level, rx, rz).fingerprint(),
                    "seed {seed}: map level {level} region {rx} {rz}"
                );
            }
        }
    }
}

#[test]
fn a_view_answers_what_single_calls_answer() {
    let maps = Maps::new(1000);
    let p = places(&maps)[0];
    let (x0, z0) = (p.0 as i32 - 700, p.1 as i32 - 300);
    for q in [8, 512, 2048] {
        let v = maps.view_lod(q, [x0, z0], [x0 + 1500, z0 + 900]);
        for k in 0..40i64 {
            let (x, z) = (
                x0 + (lo01(hash(1, k, 7)) * 1500.0) as i32,
                z0 + (hi01(hash(1, k, 7)) * 900.0) as i32,
            );
            assert_eq!(
                v.ground_lod(x, z),
                maps.ground_lod(x, z, q),
                "q {q} at {x} {z}"
            );
        }
    }
}

#[test]
fn threads_that_need_one_region_make_it_once() {
    let maps = Maps::new(4000);
    let key = RegionKey::new(3, 12, -7);
    let made: Vec<_> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..6).map(|_| s.spawn(|| maps.made(key))).collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for m in &made {
        assert!(Arc::ptr_eq(m, &made[0]), "two threads made it twice");
    }
    // One of each region and of each parent, not six: as many as one thread
    // makes.
    let alone = Maps::new(4000);
    alone.made(key);
    let (c, one) = (maps.census(), alone.census());
    for l in 0..4 {
        assert_eq!(c[l].0, one[l].0, "map level {l}: {c:?} against {one:?}");
    }
}

#[test]
fn eviction_keeps_what_somebody_holds_and_drops_the_oldest_of_the_rest() {
    let maps = Maps::with_keep(5000, [16, 64, 512, 2]);
    let held = maps.made(RegionKey::new(3, 0, 0));
    let a = maps.made(RegionKey::new(3, 1, 0));
    drop(a);
    let b = maps.made(RegionKey::new(3, 2, 0));
    drop(b);
    // Over the limit of 2: the held one stays, the least recently used of the
    // others (1, 0) goes.
    maps.made(RegionKey::new(3, 3, 0));
    let c = maps.census()[3].0;
    assert!(c <= 3, "{c} regions kept of map level 3");
    assert!(
        Arc::ptr_eq(&held, &maps.made(RegionKey::new(3, 0, 0))),
        "the region somebody holds was taken from its holder"
    );
    // The other levels are not counted against level 3.
    assert!(maps.census()[2].0 >= 1);
}

#[test]
fn what_is_made_for_a_place_is_ready_for_it_and_nothing_else_is() {
    let maps = Maps::new(1000);
    let p = places(&maps)[0];
    let (x, z) = (p.0 as i32, p.1 as i32);
    for q in [8, 600, 3000] {
        assert!(!maps.ready([x, z], [x + 100, z + 100], q), "q {q}");
    }
    maps.ground_lod(x + 50, z + 50, 600);
    assert!(maps.ready([x, z], [x + 100, z + 100], 600));
    assert!(
        !maps.ready([x, z], [x + 100, z + 100], 8),
        "map level 3 was not made"
    );
    assert!(!maps.ready([x + 500_000, z], [x + 500_100, z + 100], 600));
}

#[test]
fn wanted_is_pure_and_coarse_before_fine_then_near_then_ahead() {
    let w = wanted([9_216.0, -3_072.0], [1.0, 0.0], 120_000.0);
    assert_eq!(
        w.keys(),
        wanted([9_216.0, -3_072.0], [1.0, 0.0], 120_000.0).keys()
    );
    let levels: Vec<u8> = w.keys().iter().map(|k| k.level).collect();
    assert!(levels.windows(2).all(|p| p[0] <= p[1]), "coarse first");
    assert!(levels.contains(&0) && levels.contains(&3));
    // Map level 3 only to 30 km: about 700 regions of 2 km.
    let n3 = w.keys().iter().filter(|k| k.level == 3).count();
    assert!((500..900).contains(&n3), "{n3} regions of map level 3");
    // Nearest first: the region under the eye comes first on its level.
    let first3 = w.keys().iter().find(|k| k.level == 3).unwrap();
    assert_eq!((first3.rx, first3.rz), (4, -2));
    // Ahead breaks the ties of equal rings: going east, the one to the east of the
    // eye's region comes before the one to the west.
    let at = |rx: i64, rz: i64| {
        w.keys()
            .iter()
            .position(|k| *k == RegionKey::new(3, rx, rz))
            .unwrap()
    };
    assert!(at(5, -2) < at(3, -2));
    let back = wanted([9_216.0, -3_072.0], [-1.0, 0.0], 120_000.0);
    let at_back = |rx: i64, rz: i64| {
        back.keys()
            .iter()
            .position(|k| *k == RegionKey::new(3, rx, rz))
            .unwrap()
    };
    assert!(at_back(3, -2) < at_back(5, -2));
}

#[test]
fn make_next_makes_parents_first_and_ends_when_everything_wanted_is() {
    let maps = Maps::new(1000);
    let p = places(&maps)[0];
    let w = wanted([p.0, p.1], [0.0, 0.0], 2_500.0);
    let mut steps = 0;
    let mut order = vec![];
    while maps.make_next(&w) {
        steps += 1;
        assert!(steps < 200, "make_next does not end");
        let c = maps.census();
        order.push((c[0].0, c[1].0, c[2].0, c[3].0));
    }
    // The first region it makes is a map level 0 one: nothing is made from a
    // parent that is not there.
    assert_eq!(order[0], (1, 0, 0, 0));
    for k in w.keys() {
        assert!(maps.is_made(*k), "{k:?} is wanted and was not made");
    }
    assert!(!maps.make_next(&w), "nothing is left to make");
    // The cursor stepped over exactly what is made and no further.
    assert_eq!(w.done(), w.keys().len());
}

#[test]
fn a_call_makes_one_region_and_the_parent_of_a_wanted_one_comes_first() {
    // A list that names a region of map level 2 only: one call makes one region,
    // and it is the one of map level 0 that the wanted one grows from.
    let maps = Maps::new(1000);
    let key = RegionKey::new(2, 3, -2);
    let w = super::maps::Wanted::new(vec![key]);
    assert!(maps.make_next(&w));
    assert_eq!(maps.census().map(|c| c.0), [1, 0, 0, 0]);
    assert!(!maps.is_made(key));
    assert_eq!(
        w.done(),
        0,
        "the cursor does not pass a region that is not made"
    );
    // More calls and the wanted region is there, then the cursor has passed it.
    let mut calls = 1;
    while !maps.is_made(key) {
        assert_eq!(w.done(), 0);
        assert!(maps.make_next(&w));
        calls += 1;
        assert!(calls < 200);
    }
    assert!(!maps.make_next(&w));
    assert_eq!(w.done(), 1);
}

#[test]
fn ground_lod_at_8_and_below_is_ground_and_the_switches_are_pinned() {
    let maps = Maps::new(1000);
    let p = places(&maps)[1];
    for k in 0..30i64 {
        let (x, z) = (
            p.0 as i32 + (lo01(hash(3, k, 0)) * 3000.0) as i32,
            p.1 as i32 + (hi01(hash(3, k, 0)) * 3000.0) as i32,
        );
        for q in [1, 2, 8] {
            assert_eq!(maps.ground_lod(x, z, q), maps.ground(x, z));
        }
    }
    assert_eq!(LOD_SWITCH, [512, 2048]);
    assert_eq!(
        [8, 16, 511, 512, 2047, 2048, 100_000].map(lod_level),
        [3, 3, 3, 2, 2, 1, 1]
    );
}

/// Left-over of map level `coarse` against the mean of map level 3, over cells.
fn leftovers(maps: &Maps, p: (f64, f64), q: i32, cells: usize) -> Vec<f64> {
    let mut out = vec![];
    for k in 0..cells as i64 {
        // A cell of `q` blocks on the grid of `q`, somewhere near `p`.
        let ci = (p.0 as i64).div_euclid(q as i64) + (hash(11, k, q as i64) % 9) as i64 - 4;
        let cj = (p.1 as i64).div_euclid(q as i64) + (hash(12, k, q as i64) % 9) as i64 - 4;
        let (x0, z0) = (ci * q as i64, cj * q as i64);
        // The mean of map level 3 over the cell's columns, on a grid of 8 x 8.
        let v3 = maps.view(
            3,
            [x0 as i32, z0 as i32],
            [(x0 + q as i64) as i32, (z0 + q as i64) as i32],
        );
        let mut sum = 0.0;
        for b in 0..8 {
            for a in 0..8 {
                let (x, z) = (
                    x0 + (a * q as i64) / 8 + q as i64 / 16,
                    z0 + (b * q as i64) / 8 + q as i64 / 16,
                );
                sum += v3.ground(x as i32, z as i32) as f64 / 256.0;
            }
        }
        let mean = sum / 64.0;
        let (cx, cz) = ((x0 + q as i64 / 2) as i32, (z0 + q as i64 / 2) as i32);
        out.push(maps.ground_lod(cx, cz, q) as f64 / 256.0 - mean);
    }
    out
}

#[test]
fn ground_lod_matches_the_finer_mean_within_the_leftover_of_plains() {
    // The rise reproduces the mean of the finer level where the land is plain:
    // measured against map level 3 directly, for map level 2 (q = 512) and map
    // level 1 (q = 2048, which carries both rises).
    let maps = Maps::new(2000);
    let p = places(&maps)[1];
    for (q, median_max, p90_max) in [(512, 6.0, 20.0), (2048, 14.0, 45.0)] {
        let mut d: Vec<f64> = leftovers(&maps, p, q, 60)
            .into_iter()
            .map(f64::abs)
            .collect();
        d.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let (median, p90) = (d[d.len() / 2], d[d.len() * 9 / 10]);
        assert!(median < median_max, "q {q}: median left-over {median}");
        assert!(p90 < p90_max, "q {q}: 90% left-over {p90}");
    }
}

#[test]
fn coasts_descend_gently() {
    // 80% of the land within 2 km of the sea is below altitude 40.
    for seed in [1000u64, 2000, 3000] {
        let maps = Maps::new(seed);
        let (mut land, mut low) = (0, 0);
        for k in 0..300i64 {
            // The first land east of a sea place: a coast.
            let mut x = (hash(seed + 5, k, 0) % 800_000) as f64 - 400_000.0;
            let z = (hash(seed + 5, k, 1) % 800_000) as f64 - 400_000.0;
            if maps.land_field(x, z).0 >= 0.0 {
                continue;
            }
            let mut steps = 0;
            while maps.land_field(x, z).0 < 0.0 && steps < 400 {
                x += 1000.0;
                steps += 1;
            }
            if steps == 400 {
                continue;
            }
            land += 1;
            if maps.ground(x as i32, z as i32) < 40 * 256 {
                low += 1;
            }
        }
        assert!(land >= 20, "seed {seed}: only {land} places near a coast");
        assert!(
            low * 10 >= land * 8,
            "seed {seed}: {low} of {land} near the coast are under 40"
        );
    }
}

/// The shape of 512 x 512 km of each of 8 seeds, sampled every 1,024 blocks.
fn shapes() -> Vec<super::check::WorldShape> {
    (1..=8u64)
        .map(|seed| {
            let maps = Maps::new(seed * 1000);
            world_shape(
                &mut |x, z| maps.land_field(x, z).0 < 0.0,
                -256_000.0,
                -256_000.0,
                512,
                1024.0,
            )
        })
        .collect()
}

/// The land share of the 8 seeds together, as measured (#350 part 2). A field
/// that changes moves it.
const MEAN_LAND: f64 = 0.507;

#[test]
fn a_world_of_continents_and_seas() {
    // Bounds measured on 8 seeds of 512 x 512 km (the issue's own thresholds were
    // never measured and were replaced by these): they hold with room and notice
    // a changed field (`SEA_BIAS` moved by 0.1 breaks the land share).
    let shapes = shapes();
    let mut sum = 0.0;
    for (i, s) in shapes.iter().enumerate() {
        let seed = (i + 1) * 1000;
        eprintln!("shape seed {seed}: {s:?}");
        sum += s.land;
        assert!(
            (0.40..=0.66).contains(&s.land),
            "seed {seed}: land share {}",
            s.land
        );
        assert!(
            (15.0..=45.0).contains(&s.shore_median_km),
            "seed {seed}: median distance to the sea {} km",
            s.shore_median_km
        );
        assert!(
            s.shore_p95_km <= 130.0,
            "seed {seed}: p95 {} km",
            s.shore_p95_km
        );
        assert!(
            s.sea_median_km >= 150.0,
            "seed {seed}: median sea {} km across",
            s.sea_median_km
        );
    }
    let mean = sum / shapes.len() as f64;
    eprintln!("mean land share {mean}");
    assert!((mean - MEAN_LAND).abs() <= 0.04, "mean land share {mean}");
}

#[test]
fn the_land_sampler_is_the_field() {
    // On both sides of the borders of cells near an inland sea and over it, with
    // seas kept for an area that covers some of the places and not others: the
    // area is a speed, never a result.
    let maps = Maps::new(3000);
    let sea = (-12..12)
        .flat_map(|j| (-12..12).map(move |i| (i, j)))
        .find_map(|(i, j)| maps.land().inland_sea(i, j))
        .expect("an inland sea");
    let cell = 196_000.0;
    let (bx, bz) = (
        (sea.cx * 1000.0 / cell).floor() * cell,
        (sea.cz * 1000.0 / cell).floor() * cell,
    );
    let (min, max) = (
        [bx as i32 - 3000, bz as i32 - 3000],
        [bx as i32 + 300_000, bz as i32 + 100_000],
    );
    let near = super::land::NearSeas::over(min, max);
    let mut seen_sea = false;
    for k in 0..4000i64 {
        let x = bx - 400_000.0 + (k % 200) as f64 * 4000.0;
        let z = bz - 100_000.0 + (k / 200) as f64 * 17_000.0;
        let want = maps.land().sample(x, z);
        assert_eq!(maps.land().sample_near(&near, x, z), want, "at {x}, {z}");
        seen_sea |= want.1;
    }
    assert!(seen_sea, "the walk crosses an inland sea");
}

#[test]
fn views_and_tiles_can_be_kept_and_sent() {
    fn shared<T: Send + Sync>() {}
    shared::<View<'static>>();
    shared::<Tile>();
    shared::<super::land::NearSeas>();
    // A view that owns a share of the maps outlives the borrow, and answers the same.
    let maps = Arc::new(Maps::new(1000));
    let view = maps.view_shared(3, [0, 0], [63, 63]);
    let want = maps.ground(17, 33);
    drop(maps);
    assert_eq!(view.ground(17, 33), want);
    assert_eq!(view.tile([0, 0], [63, 63]).ground(17, 33), want);
}

#[test]
fn a_tile_answers_only_inside_its_rectangle() {
    let maps = Maps::new(1000);
    let tile = maps.view(3, [0, 0], [15, 15]).tile([0, 0], [15, 15]);
    assert_eq!(tile.get(15, 15), Some(maps.ground(15, 15)));
    assert!(tile.get(0, 0).is_some());
    assert!(tile.get(16, 0).is_none() && tile.get(-1, 0).is_none() && tile.get(0, 100).is_none());
}

/// **A tile's area is the columns it answers for**, no more and no fewer:
/// every corner of it has its ground, and the next column out on each side
/// has none. A job's column memory is laid over that area
/// (`WorldGen::remembering`): one column short and the last row is worked out
/// again and again, one too many and a column is kept that the tile cannot
/// give.
#[test]
fn a_tiles_area_is_the_columns_it_answers_for() {
    let maps = Maps::new(1000);
    for (min, max) in [
        ([0, 0], [15, 15]),
        ([-37, 100], [80, 131]),
        ([-200, -9], [-185, 40]),
    ] {
        let tile = maps.tile(min, max);
        let (lo, hi) = tile.area();
        let within = lo[0] <= min[0] && lo[1] <= min[1] && max[0] <= hi[0] && max[1] <= hi[1];
        assert!(within, "{min:?}..{max:?} is not in {lo:?}..{hi:?}");
        for [x, z] in [lo, hi, [lo[0], hi[1]], [hi[0], lo[1]]] {
            assert!(tile.get(x, z).is_some(), "({x}, {z}) of {lo:?}..{hi:?}");
        }
        for [x, z] in [
            [lo[0] - 1, lo[1]],
            [lo[0], lo[1] - 1],
            [hi[0] + 1, hi[1]],
            [hi[0], hi[1] + 1],
        ] {
            assert!(tile.get(x, z).is_none(), "({x}, {z}) beside {lo:?}..{hi:?}");
        }
    }
}

#[test]
fn an_inland_sea_lies_where_the_rule_puts_one_in_the_maps_too() {
    // The cell of the first inland sea: its floor is below sea level and its rim is land.
    let maps = Maps::new(3000);
    let found = (-12..12)
        .flat_map(|j| (-12..12).map(move |i| (i, j)))
        .find_map(|(i, j)| maps.land().inland_sea(i, j));
    let sea = found.expect("a cell with the rule's conditions");
    let (c, inland) = maps.land_field(sea.cx * 1000.0, sea.cz * 1000.0);
    assert!(c < 0.0 && inland);
    assert!(
        maps.land_field((sea.cx + 2.0 * sea.radius) * 1000.0, sea.cz * 1000.0)
            .0
            > 0.0
    );
    // And the ground over it is below sea level.
    assert!(maps.ground((sea.cx * 1000.0) as i32, (sea.cz * 1000.0) as i32) < 0);
}

/// What one pass of random areas found: areas with a sampled surface outside the
/// bound, samples taken, lowland areas, and the worst the bound lay over the
/// sampled top of a lowland area up to 16 km wide and of a wider one.
#[derive(Default, Debug)]
struct BoundRun {
    outside: u32,
    samples: u32,
    lowland: u32,
    worst_small: i32,
    worst_wide: i32,
    /// The first samples outside the bound, said in words.
    seen: Vec<String>,
}

/// `count` random areas of 32 to 131,072 blocks round each of the places of
/// `seed` (a coast, inland, further inland: plains, young and old ranges, rings),
/// each sampled in six columns at the widths of far quads that would draw it.
fn bound_run(maps: &Maps, count: i64) -> BoundRun {
    let ps: Vec<_> = places(maps).into_iter().map(|p| (p, 8_000.0)).collect();
    bound_run_at(maps, &ps, count)
}

/// [`bound_run`] round the places `ps`: `(place, spread)`, an area's corner
/// within `spread / 2` blocks of its place either way.
fn bound_run_at(maps: &Maps, ps: &[((f64, f64), f64)], count: i64) -> BoundRun {
    let seed = maps.seed();
    let mut run = BoundRun::default();
    for k in 0..count {
        let (p, spread) = ps[k as usize % ps.len()];
        let h = hash(seed + 77, k, 0);
        // A power of two from 32 to 131,072, times a fraction between 1 and 2.
        let size = (((32i64 << (h % 13)) as f64 * (1.0 + hi01(h))) as i32).min(131_072);
        let x0 = (p.0 + (lo01(hash(seed + 78, k, 0)) - 0.5) * spread) as i32;
        let z0 = (p.1 + (lo01(hash(seed + 79, k, 0)) - 0.5) * spread) as i32;
        let (min, max) = ([x0, z0], [x0 + size, z0 + size]);
        let (lo, hi) = maps.surface_bound(min, max);
        let (nlo, nhi, wet) = maps.node_range(min, max);
        // Lowland: land all of it, no node 100 blocks up. (A sea area's bound is
        // the sea floor's, which the nodes do not say.)
        let all_low = !wet && nlo > -100 * 256 && nhi < 100 * 256;
        let (mut top, mut outside) = (i32::MIN, false);
        for s in 0..6i64 {
            let sx = x0 + (lo01(hash(seed + 80, k, s)) * size as f64) as i32;
            let sz = z0 + (lo01(hash(seed + 81, k, s)) * size as f64) as i32;
            // The width of a far quad that would draw this area: small areas from
            // map level 3, wide ones only from the coarse levels.
            let q = if size <= 4096 {
                [8, 64][(hash(seed + 82, k, s) % 2) as usize]
            } else if size <= 32_768 {
                512
            } else {
                [2048, 4096][(hash(seed + 82, k, s) % 2) as usize]
            };
            let g = maps.ground_lod(sx, sz, q);
            if !(lo <= g && g <= hi) && run.seen.len() < 12 {
                run.seen.push(format!(
                    "({sx}, {sz}) q {q} in an area of {size} (bound of map level {}): ground {:.1}, bound {:.1} to {:.1}, nodes {:.1} to {:.1}",
                    super::maps::bound_level(min, max),
                    g as f64 / 256.0,
                    lo as f64 / 256.0,
                    hi as f64 / 256.0,
                    nlo as f64 / 256.0,
                    nhi as f64 / 256.0
                ));
            }
            outside |= !(lo <= g && g <= hi);
            top = top.max(g);
            run.samples += 1;
        }
        run.outside += outside as u32;
        if all_low {
            run.lowland += 1;
            let over = hi - top;
            if size <= 16_384 {
                run.worst_small = run.worst_small.max(over);
            } else {
                run.worst_wide = run.worst_wide.max(over);
            }
        }
    }
    run
}

#[test]
fn surface_bound_holds() {
    // Random areas round the places of three seeds: every sampled surface within
    // the bound, the rise of the coarse levels included (`REACH` itself is measured
    // by `reach_covers_the_climb_of_the_finer_levels`);
    // over lowland up to 16 km wide the bound's top is at most 128 above the
    // sampled top.
    let (mut lowland, mut worst_small, mut worst_wide) = (0, 0, 0);
    for seed in [1000u64, 2000, 3000] {
        let at_reach = bound_run(&Maps::new(seed), 3000);
        eprintln!("seed {seed}: {at_reach:?}");
        assert_eq!(
            at_reach.outside, 0,
            "seed {seed}: a surface outside the bound"
        );
        assert!(at_reach.samples > 15_000);
        lowland += at_reach.lowland;
        worst_small = worst_small.max(at_reach.worst_small);
        worst_wide = worst_wide.max(at_reach.worst_wide);
    }
    eprintln!(
        "lowland areas {lowland}, worst bound over the sampled top: {} blocks up to 16 km wide, {} wider",
        worst_small / 256,
        worst_wide / 256
    );
    assert!(lowland > 300, "{lowland} lowland areas");
    assert!(
        worst_small <= 128 * 256,
        "the bound reaches {} blocks over the sampled top of a lowland area",
        worst_small / 256
    );
}

#[test]
fn a_bound_reads_the_finest_level_whose_region_covers_the_area() {
    // Pure and instant: the level the bound of an area reads. A region of map
    // level 3 is 2,048 blocks wide, of level 2 16,384, of level 1 131,072.
    use super::maps::bound_level;
    for (extent, level) in [
        (1, 3),
        (2_048, 3),
        (2_049, 2),
        (16_384, 2),
        (16_385, 1),
        (131_072, 1),
        (131_073, 0),
        (262_144, 0),
    ] {
        assert_eq!(
            bound_level([0, 0], [extent - 1, extent - 1]),
            level,
            "extent {extent}"
        );
    }
}

#[test]
fn a_bound_never_makes_a_region_of_map_level_3_for_an_area_wider_than_one() {
    let maps = Maps::new(6000);
    maps.surface_bound([100_000, 100_000], [100_000 + 5_000, 100_000 + 5_000]);
    assert_eq!(maps.census()[3].0, 0);
    maps.surface_bound([100_000, 100_000], [100_000 + 1_500, 100_000 + 1_500]);
    assert!(maps.census()[3].0 >= 1);
}

#[test]
fn a_map_level_3_region_keeps_its_ground_only_and_exactly() {
    let maps = Maps::new(1000);
    let p = places(&maps)[0];
    let (rx, rz) = ((p.0 as i64).div_euclid(2048), (p.1 as i64).div_euclid(2048));
    let made = maps.made(RegionKey::new(3, rx, rz));
    assert!(made.rivers.is_none(), "map level 3 keeps no rivers");
    // 12 bytes a node, and the squares of the bound beside them.
    assert!(
        made.ground.bytes() < 4096 * 12 * 3 / 2,
        "{} bytes",
        made.ground.bytes()
    );
    // The nodes are exactly the ones of the full region made again: the same
    // positions and heights, to the last bit.
    let mut b = RegionBuilder::new(1000, super::maps::Steep::new(1000));
    let full = b.region(3, rx, rz);
    for j in 0..REGION_NODES {
        for i in 0..REGION_NODES {
            let (g, n) = (
                made.ground.node(i, j),
                full.grid.nodes[j * REGION_NODES + i],
            );
            assert_eq!((g.x, g.z), (n.x, n.z), "node {i} {j}");
            if !n.is_sea() {
                assert_eq!(
                    g.h,
                    full.grid.height_256(j * REGION_NODES + i) as f64 / 256.0
                );
            }
        }
    }
    // Map levels 0 to 2 keep both.
    assert!(maps.made(RegionKey::new(2, 0, 0)).rivers.is_some());
}

/// **A column asked alone is the same from the fits the jobs share as from its own**, and
/// opens no view where they are made: at every place in a cell of the lattice, and where the
/// cell lies over the border of two patches of fits.
#[test]
fn a_lone_column_reads_the_shared_fits() {
    for maps in [Maps::new(1000), Maps::for_the_game(1000)] {
        let p = maps
            .land()
            .find_place(0.25, 0.40, 1_024.0)
            .expect("a place");
        let [x0, z0] = [p.0, p.1].map(|v| (v as i32).div_euclid(64) * 64);
        let columns = || (0..40).map(|k| (x0 + 44 + k, z0 + 50 + (k * 7) % 31));
        let alone: Vec<i32> = columns().map(|(x, z)| maps.ground(x, z)).collect();
        assert_eq!(maps.fits().made(), 0, "a lone column makes no patch");
        let tile = maps.tile([x0, z0], [x0 + 127, z0 + 127]);
        let views = maps.views_opened();
        for ((x, z), alone) in columns().zip(alone) {
            assert_eq!(maps.ground(x, z), alone, "{x} {z}");
            assert_eq!(tile.ground(x, z), alone, "{x} {z}");
        }
        assert_eq!(maps.views_opened(), views, "read from the shared fits");
    }
}

/// **The nodes round a place are those its regions hold** ([`Maps::nodes_round`]): the one its
/// column belongs to, and the lowest and the highest of the 64 within 128 blocks, at a coast
/// and inland, and where the square lies over the border of two regions or four.
#[test]
fn the_nodes_round_a_place_are_those_of_its_regions() {
    let maps = Maps::with_rules(1000, LandRules::DECIDED);
    let r = REGION_NODES as i64;
    let height = |i: i64, j: i64| {
        let key = RegionKey::new(3, i.div_euclid(r), j.div_euclid(r));
        let (i, j) = (i.rem_euclid(r) as usize, j.rem_euclid(r) as usize);
        (maps.made(key).ground.node(i, j).h * 256.0) as i32
    };
    let (mut borders, mut at_sea) = ([0; 3], 0);
    for (low, high) in [(0.0, 0.004), (0.25, 0.40)] {
        let p = maps.land().find_place(low, high, 1_024.0).expect("a place");
        for (a, b) in (0..64).map(|k| (k % 8, k / 8)) {
            let at = |v: f64, k: i64| (v as i64).div_euclid(2048) * 64 + 8 * k;
            let (i, j) = (at(p.0, a), at(p.1, b));
            let square = (j - 4..j + 4).flat_map(|j| (i - 4..i + 4).map(move |i| (i, j)));
            let all: Vec<i32> = square.map(|(i, j)| height(i, j)).collect();
            let (low, high) = (all.iter().min().unwrap(), all.iter().max().unwrap());
            let found = maps.nodes_round(32 * i as i32, 32 * j as i32, 128);
            assert_eq!(found, (height(i, j), *low, *high), "node {i} {j}");
            borders[usize::from(a == 0) + usize::from(b == 0)] += 1;
            at_sea += usize::from(*low == 0);
        }
    }
    assert!(
        borders.iter().all(|&n| n > 0) && at_sea > 0,
        "{borders:?} {at_sea}"
    );
}

/// Ground columns pinned, in 1/256 block: coast, inland and over a basin of seed
/// 1000, as `ground` and as `ground_lod` at q = 512 and 2,048. A change is a
/// change of every world. (Pinned anew when the maps took the ranges, #351.)
const PINNED_GROUND: [(i32, i32, i32, i32); 9] = [
    (0, 95976, 91019, 84733),
    (1, 95946, 91016, 84732),
    (2047, 71546, 78319, 68040),
    (-24576, 193448, 195512, 202250),
    (-24575, 193413, 195460, 202230),
    (-22529, 203722, 200482, 196841),
    (-32768, 425154, 412548, 388950),
    (-32767, 425361, 412589, 388978),
    (-30721, 478051, 488302, 430493),
];

#[test]
fn the_ground_is_the_same_on_every_system() {
    let maps = Maps::new(1000);
    let ps = places(&maps);
    let mut got = vec![];
    for p in &ps {
        for (dx, dz) in [(0, 0), (1, 0), (2047, 33)] {
            let (x, z) = (p.0 as i32 + dx, p.1 as i32 + dz);
            got.push((
                x,
                maps.ground(x, z),
                maps.ground_lod(x, z, 512),
                maps.ground_lod(x, z, 2048),
            ));
        }
    }
    assert_eq!(got, PINNED_GROUND.to_vec());
}

#[test]
fn a_bay_is_sea_from_afar() {
    // Over stretches of coast, sea (below zero) or land is the same at q = 8, 512
    // and 2,048 for the columns sampled: a bay or lagoon narrower than the nodes
    // of a coarse level has no node at sea in the window and must still be sea.
    let (mut total, mut sea8, mut differ) = (0u64, 0u64, 0u64);
    for seed in [1000u64, 2000, 3000] {
        let maps = Maps::new(seed);
        let mut stretches = 0;
        for k in 0..400i64 {
            let x0 = (hash(seed + 9, k, 0) % 800_000) as f64 - 400_000.0;
            let z0 = (hash(seed + 9, k, 1) % 800_000) as f64 - 400_000.0;
            let (mut x, mut steps) = (x0, 0);
            let start_sea = maps.land_field(x, z0).0 < 0.0;
            while (maps.land_field(x, z0).0 < 0.0) == start_sea && steps < 300 {
                x += 1000.0;
                steps += 1;
            }
            if steps == 300 {
                continue;
            }
            stretches += 1;
            // 12 columns across the coast, 80 blocks apart in a ring around it.
            for s in 0..96i64 {
                let cx = (x as i64 + (s - 48) * 23) as i32;
                let cz = (z0 as i64 + (s % 5 - 2) * 61) as i32;
                let (g8, g512, g2048) = (
                    maps.ground_lod(cx, cz, 8) < 0,
                    maps.ground_lod(cx, cz, 512) < 0,
                    maps.ground_lod(cx, cz, 2048) < 0,
                );
                // Wherever the field says sea, every level says sea.
                if maps.land_field(cx as f64, cz as f64).0 < 0.0 {
                    assert!(
                        g512 && g2048,
                        "seed {seed}: sea of the field is land at {cx}, {cz}"
                    );
                }
                total += 1;
                sea8 += g8 as u64;
                differ += (g8 != g512 || g8 != g2048) as u64;
                // The two coarse levels both follow the field: they agree always.
                assert_eq!(g512, g2048, "seed {seed} at {cx}, {cz}");
            }
            if stretches >= 60 {
                break;
            }
        }
    }
    eprintln!("coast columns {total}, sea {sea8}, level 3 differs from a coarser one in {differ}");
    assert!(total > 2000 && sea8 > 300);
    // Level 3 sees no pond smaller than its own spacing.
    assert!(differ * 100 <= total, "{differ} of {total} columns differ");
}

/// #350 decision 6: regions made by `make_next` are not counted against the
/// callers that ask for a column; one a caller had to make is.
#[test]
fn a_column_over_made_regions_makes_none() {
    let maps = Maps::new(11);
    let eye = [100.0, -300.0];
    let list = super::maps::wanted(eye, [1.0, 0.0], 3_000.0);
    while maps.make_next(&list) {}
    assert_eq!(maps.made_by_others(), 0, "make_next's own are not counted");
    for k in 0..40 {
        maps.ground(100 + k * 37, -300 + k * 11);
    }
    assert_eq!(maps.made_by_others(), 0, "columns over made regions");
    // A column far outside what was wanted has to make its own.
    maps.ground(900_000, 900_000);
    assert!(
        maps.made_by_others() > 0,
        "the counter sees one made in place"
    );
}

/// #350 decision 5: a worker calls `prepare` before it starts, and what it then
/// reads is made: the columns of the job, read the way a tick or a frame
/// would read them, make nothing in place. Without it they do.
#[test]
fn a_worker_prepares_what_its_job_reads() {
    let maps = Maps::new(12);
    let (min, max) = ([5_000, -3_000], [5_300, -2_700]);
    maps.follow([5_100.0, -2_900.0], [1.0, 0.0], 6_000.0);
    assert!(
        !maps.ready(min, max, 8),
        "nothing is made before the worker"
    );
    maps.prepare(min, max, 8);
    assert!(maps.ready(min, max, 8));
    assert_eq!(maps.made_by_others(), 0, "a worker's regions are its own");
    for k in 0..30 {
        maps.ground(min[0] + k * 9, min[1] + k * 7);
        maps.ground_lod(min[0] + k * 9, min[1] + k * 7, 8);
    }
    maps.surface_bound(min, max);
    maps.surface_bound([min[0] - 64, min[1] - 64], [max[0] + 64, max[1] + 64]);
    assert_eq!(maps.made_by_others(), 0, "the job's reads made a region");
    // Not prepared: the reader has to make one in place, and it is counted.
    let cold = Maps::new(12);
    cold.ground(min[0], min[1]);
    assert!(cold.made_by_others() > 0);
}

/// `follow` keeps the list while the eye stays in its level-3 region and makes
/// a new one when it leaves.
#[test]
fn the_list_follows_the_eye_by_level_3_regions() {
    let maps = Maps::new(13);
    maps.follow([10.0, 10.0], [0.0, 0.0], 3_000.0);
    let first = maps.current_list().expect("a list");
    maps.follow([900.0, 1_000.0], [0.0, 0.0], 3_000.0);
    assert!(
        Arc::ptr_eq(&first, &maps.current_list().unwrap()),
        "same region: same list"
    );
    maps.follow([5_000.0, 10.0], [0.0, 0.0], 3_000.0);
    assert!(
        !Arc::ptr_eq(&first, &maps.current_list().unwrap()),
        "left the region"
    );
}

#[test]
fn a_tile_is_what_single_columns_are() {
    // Tiles across region borders of map level 3 (every 2,048 blocks), at negative
    // coordinates and at the origin: every column equals the single call, the
    // lattice columns equal the fit.
    let maps = Maps::new(1000);
    for (x0, z0) in [(-2060, -2050), (2030, 4090), (-30, -10), (30_000, -61_000)] {
        let (min, max) = ([x0, z0], [x0 + 70, z0 + 53]);
        let view = maps.view(3, min, max);
        let tile = view.tile(min, max);
        for z in min[1]..=max[1] {
            for x in min[0]..=max[0] {
                let g = tile.ground(x, z);
                assert_eq!(g, maps.ground(x, z), "at {x}, {z}");
                assert_eq!(g, view.ground(x, z));
                if x.rem_euclid(4) == 0 && z.rem_euclid(4) == 0 {
                    assert_eq!(
                        g,
                        view.ground_fit(x, z),
                        "the lattice is the fit at {x}, {z}"
                    );
                }
            }
        }
    }
}

/// **A tile of the fits the jobs share is the one a view of its own makes**,
/// to the bit: on plain land and on rock layers, over the borders of the
/// patches they are kept in (every 64 blocks) and of the regions, at negative
/// coordinates, for a chunk's area and for a coarse node's, and read a second
/// time when every patch is there.
#[test]
fn a_tile_of_kept_fits_is_the_one_a_view_makes() {
    for maps in [Maps::new(1000), Maps::with_rock(1000)] {
        for (x0, z0) in [(0, 0), (-70, 61), (2030, 4090), (-30_001, -61_003)] {
            for side in [0, 17, 55, 64, 223] {
                let (min, max) = ([x0, z0], [x0 + side, z0 + side]);
                let want = maps.view(3, min, max).tile(min, max);
                for read in 0..2 {
                    assert_eq!(maps.tile(min, max), want, "{min:?} {side} read {read}");
                }
            }
        }
    }
}

/// **A fit is made once**, whoever reads it and however many at the same
/// time: the areas of a place's nodes of every level make the patches under
/// the widest of them, and nothing more; past what is kept, the ones used
/// longest ago are made again and the ones in use are not.
#[test]
fn the_jobs_share_their_fits() {
    let maps = Maps::with_rock(1000);
    // 224 blocks from -48 on: patches -1 to 2 each way (the last point is
    // 176, in patch 2).
    let widest = ([-48, -48], [175, 175]);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for (min, max) in [widest, ([-20, -20], [35, 35]), ([-32, -32], [95, 95])] {
                    maps.tile(min, max);
                }
            });
        }
    });
    assert_eq!(maps.fits().made(), 16);

    let fits = super::fits::Fits::new(8);
    let read = |a: i32| {
        // One patch: the points from 16 a on.
        let g = fits.over((16 * a, 0), (16, 16), |min, _| vec![min[0]; 256]);
        assert_eq!(g, [64 * a; 256]);
    };
    for a in 0..8 {
        read(a);
        read(0);
    }
    assert_eq!(fits.made(), 8);
    // The ninth: the ones used longest ago go (1, 2 and 3), not 0.
    read(8);
    (4..=8).chain([0]).for_each(read);
    assert_eq!(fits.made(), 9);
    read(1);
    assert_eq!(fits.made(), 10);
}

#[test]
fn the_lattice_differs_little_from_the_fit_everywhere() {
    // 100,000 columns on land, mountains and at the coast: the difference of the
    // lattice mix and the direct fit, in 1/256 block.
    let maps = Maps::new(1000);
    let mut diffs = vec![];
    for p in places(&maps) {
        let (min, max) = (
            [p.0 as i32 - 1000, p.1 as i32 - 1000],
            [p.0 as i32 + 1000, p.1 as i32 + 1000],
        );
        let view = maps.view(3, min, max);
        for k in 0..33_000i64 {
            let x = min[0] + (hash(90, k, 0) % 2000) as i32;
            let z = min[1] + (hash(91, k, 0) % 2000) as i32;
            diffs.push((view.ground(x, z) - view.ground_fit(x, z)).abs());
        }
    }
    diffs.sort();
    let (med, p99, max) = (
        diffs[diffs.len() / 2],
        diffs[diffs.len() * 99 / 100],
        *diffs.last().unwrap(),
    );
    eprintln!(
        "lattice vs fit over {} columns: median {} p99 {} max {} (1/256 block)",
        diffs.len(),
        med,
        p99,
        max
    );
    assert!(
        p99 <= 256 / 4 && max <= 256,
        "median {med} p99 {p99} max {max}"
    );
}

/// The smallest `REACH` for which the climb above the nodes of a cell covers the
/// ground of the finest map level in it, over the steepest cells (largest
/// spread of their four corners) of the regions of map level `level` that hold
/// the places `ps`: for each column `g`, the least `r` with `g <= max over
/// corners (h + r * unit)`, the unit being the climb at `REACH` 1. `maps` must be
/// made with a reach of 1 (`Maps::with_reach(seed, 1.0)`, or the rock's or the
/// lakes' constructor). Returns the worst `r`, how many columns were taken, and
/// where the worst was.
fn reach_needed(
    maps: &Maps,
    ps: &[(f64, f64)],
    level: usize,
    cells: usize,
    step: i32,
) -> (f64, usize, String) {
    let sp = SPACING[level];
    let side = REGION_NODES as f64 * sp;
    let node = |i: i64, j: i64| {
        let r = REGION_NODES as i64;
        let made = maps.made(RegionKey::new(level, i.div_euclid(r), j.div_euclid(r)));
        let (h, top) = made
            .ground
            .node_top(i.rem_euclid(r) as usize, j.rem_euclid(r) as usize);
        (h as f64 / 256.0, (top - h) as f64 / 256.0)
    };
    let (mut worst, mut columns, mut at) = (0.0f64, 0, String::new());
    for &p in ps {
        let (i0, j0) = (
            (p.0 / side).floor() as i64 * REGION_NODES as i64,
            (p.1 / side).floor() as i64 * REGION_NODES as i64,
        );
        // The steepest cells of the region that holds the place.
        let mut all = vec![];
        for j in j0..j0 + REGION_NODES as i64 - 1 {
            for i in i0..i0 + REGION_NODES as i64 - 1 {
                let hs = [
                    node(i, j).0,
                    node(i + 1, j).0,
                    node(i, j + 1).0,
                    node(i + 1, j + 1).0,
                ];
                let spread = hs.iter().cloned().fold(f64::MIN, f64::max)
                    - hs.iter().cloned().fold(f64::MAX, f64::min);
                all.push(((spread * 16.0) as i64, i, j));
            }
        }
        all.sort_by(|a, b| b.cmp(a));
        for &(_, i, j) in all.iter().take(cells) {
            let corners =
                [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)].map(|(a, b)| (node(a, b), a, b));
            let (x0, z0) = ((i as f64 * sp) as i32, (j as f64 * sp) as i32);
            let mut dz = 0;
            while dz < sp as i32 {
                let mut dx = 0;
                while dx < sp as i32 {
                    let g = maps.ground(x0 + dx, z0 + dz) as f64 / 256.0;
                    let r = corners
                        .iter()
                        .map(|&((h, u), _, _)| {
                            if g <= h {
                                0.0
                            } else if u <= 0.0 {
                                f64::INFINITY
                            } else {
                                (g - h) / u
                            }
                        })
                        .fold(f64::INFINITY, f64::min);
                    if r > worst {
                        worst = r;
                        at = format!(
                            "column ({}, {}) at {g:.1}, corners (height, climb at reach 1) {:?}",
                            x0 + dx,
                            z0 + dz,
                            corners.map(|((h, u), _, _)| (h, u))
                        );
                    }
                    columns += 1;
                    dx += step;
                }
                dz += step;
            }
        }
    }
    (worst, columns, at)
}

#[test]
fn reach_covers_the_climb_of_the_finer_levels() {
    // The steepest cells of map levels 1 and 2 round the places of three seeds:
    // `REACH` is at least 1.25 times what they need.
    let mut worst = 0.0f64;
    for seed in [1000u64, 2000, 3000] {
        let maps = Maps::with_reach(seed, 1.0);
        for (level, step) in [(1usize, 256), (2, 16)] {
            let (r, columns, _) = reach_needed(&maps, &places(&maps), level, 24, step);
            eprintln!("seed {seed} map level {level}: REACH needed {r:.3} over {columns} columns");
            worst = worst.max(r);
        }
    }
    assert!(worst * 1.25 <= REACH, "REACH {REACH} < 1.25 * {worst}");
}

/// The largest height of land above land within 1,152 blocks of it, in blocks,
/// over the cell of map level 1 at node `(i, j)` and 1,152 blocks round it: the
/// ground is read every 64 blocks.
fn rise_within_1152(maps: &Maps, i: i64, j: i64) -> f64 {
    const STEP: i32 = 64;
    const R: i32 = 1152 / STEP;
    let sp = SPACING[1] as i32;
    let (x0, z0) = (i as i32 * sp - 1152, j as i32 * sp - 1152);
    let n = ((sp + 2 * 1152) / STEP) as usize + 1;
    let view = maps.view(3, [x0, z0], [x0 + n as i32 * STEP, z0 + n as i32 * STEP]);
    let g: Vec<f64> = (0..n * n)
        .map(|k| {
            let (x, z) = (x0 + (k % n) as i32 * STEP, z0 + (k / n) as i32 * STEP);
            view.ground(x, z) as f64 / 256.0
        })
        .collect();
    let mut worst = 0.0f64;
    for a in 0..n as i32 {
        for b in 0..n as i32 {
            let p = g[(b * n as i32 + a) as usize];
            if p <= 0.0 {
                continue;
            }
            for db in -R..=R {
                for da in -R..=R {
                    let (c, d) = (a + da, b + db);
                    if da * da + db * db > R * R || c < 0 || d < 0 || c >= n as i32 || d >= n as i32
                    {
                        continue;
                    }
                    let q = g[(d * n as i32 + c) as usize];
                    if q > 0.0 {
                        worst = worst.max(q - p);
                    }
                }
            }
        }
    }
    worst
}

#[test]
fn land_stands_at_most_1024_above_any_place_within_1152_blocks() {
    // The limit the far selection counts on (the prototype's worst with ranges:
    // 888). The twenty steepest cells of map level 1 round the places of two
    // seeds, steepest by the spread of their four corners.
    let mut worst = 0.0f64;
    for seed in [1000u64, 2000] {
        let maps = Maps::new(seed);
        let mut cells = vec![];
        for p in places(&maps) {
            let side = REGION_NODES as f64 * SPACING[1];
            let (i0, j0) = (
                (p.0 / side).floor() as i64 * REGION_NODES as i64,
                (p.1 / side).floor() as i64 * REGION_NODES as i64,
            );
            let r = REGION_NODES as i64;
            let h = |i: i64, j: i64| {
                maps.made(RegionKey::new(1, i.div_euclid(r), j.div_euclid(r)))
                    .ground
                    .node_top(i.rem_euclid(r) as usize, j.rem_euclid(r) as usize)
                    .0
            };
            for j in j0..j0 + r - 1 {
                for i in i0..i0 + r - 1 {
                    let hs = [h(i, j), h(i + 1, j), h(i, j + 1), h(i + 1, j + 1)];
                    let spread = hs.iter().max().unwrap() - hs.iter().min().unwrap();
                    cells.push((spread, i, j));
                }
            }
        }
        cells.sort_by(|a, b| b.cmp(a));
        for &(_, i, j) in cells.iter().take(20) {
            let rise = rise_within_1152(&maps, i, j);
            worst = worst.max(rise);
        }
        eprintln!("seed {seed}: worst rise within 1152 blocks so far {worst:.0}");
    }
    assert!(
        worst <= 1024.0,
        "land stands {worst:.0} blocks above a place within 1,152"
    );
}

/// **The land field on a lattice, for map levels 1 and 2** (#350, the cold
/// start): the drawn height (the ground, or the sea's surface) and the place of
/// the coast, against the exact field, in pixels at the nearest distance the
/// quads of that level are drawn from (quads of 16 pixels at most: a pixel is
/// `q / 32` blocks there). The lattice is a speed and may not be seen: under
/// a quarter pixel, the share of one pixel the selection allows a patch.
#[test]
fn the_land_lattice_stays_under_a_quarter_pixel() {
    let (report, worst) = lattice_against_exact(&Maps::new, &|_| vec![]);
    eprintln!("{report}");
    assert!(worst < 0.25, "{report}");
}

/// What [`the_land_lattice_stays_under_a_quarter_pixel`] measures, on the maps
/// `make` gives for a seed, at the test's places and at `more`: the report, and
/// the worst height error or coast shift in pixels.
pub(super) fn lattice_against_exact(
    make: &dyn Fn(u64) -> std::sync::Arc<Maps>,
    more: &dyn Fn(&Maps) -> Vec<(f64, f64)>,
) -> (String, f64) {
    use maps::LAND_CELL;
    assert!(LAND_CELL[1].is_some() && LAND_CELL[2].is_some());
    let (mut report, mut worst) = (String::new(), 0.0f64);
    for q in [512i32, 1024, 2048, 4096] {
        let pixel = f64::from(q) / 32.0;
        let (mut height, mut shift) = (vec![], vec![]);
        for seed in [1000u64, 2000, 3000] {
            let maps = make(seed);
            let mut spots = places(&maps);
            spots.extend(more(&maps));
            spots.extend(maps.land().find_place(-0.08, -0.01, 4096.0));
            spots.extend(maps.land().find_place(-0.01, 0.01, 2048.0));
            for (px, pz) in spots {
                let n = 24i32;
                let min = [px as i32 - n / 2 * q, pz as i32 - n / 2 * q];
                let max = [min[0] + n * q, min[1] + n * q];
                maps.prepare(min, max, q);
                let lattice = maps.view_lod(q, min, max);
                let exact = maps.view_lod(q, min, max).with_exact_land();
                let step = (q / 8).max(8);
                for j in 0..(n * q / step) {
                    let z = min[1] + j * step;
                    let mut last = None::<(f64, f64, f64)>;
                    for i in 0..(n * q / step) {
                        let x = min[0] + i * step;
                        let seen = |g: i32| f64::from(g.max(0)) / 256.0;
                        let (a, b) = (lattice.ground_lod(x, z), exact.ground_lod(x, z));
                        height.push((seen(a) - seen(b)).abs() / pixel);
                        let (ka, kb) = (
                            lattice.land_at(f64::from(x), f64::from(z)),
                            exact.land_at(f64::from(x), f64::from(z)),
                        );
                        if let Some((pa, pb, x0)) = last {
                            // A coast the exact field crosses between two samples:
                            // found to half a block by bisection in each field.
                            if (pb < 0.0) != (kb < 0.0) {
                                let zf = f64::from(z);
                                let bisect = |view: &View<'_>, p0: f64| {
                                    let (mut lo, mut hi) = (x0, x0 + f64::from(step));
                                    let side = p0 < 0.0;
                                    for _ in 0..16 {
                                        let mid = (lo + hi) / 2.0;
                                        if (view.land_at(mid, zf) < 0.0) == side {
                                            lo = mid;
                                        } else {
                                            hi = mid;
                                        }
                                    }
                                    (lo + hi) / 2.0
                                };
                                let e = bisect(&exact, pb);
                                // The lattice's field must cross there too, else the
                                // coast has moved by at least the step.
                                let d = if (pa < 0.0) != (ka < 0.0) {
                                    (bisect(&lattice, pa) - e).abs()
                                } else {
                                    f64::from(step)
                                };
                                shift.push(d / pixel);
                            }
                        }
                        last = Some((ka, kb, f64::from(x)));
                    }
                }
            }
        }
        height.sort_by(f64::total_cmp);
        shift.sort_by(f64::total_cmp);
        let p = |v: &[f64], f: f64| {
            v.get(((v.len() as f64 * f) as usize).min(v.len().saturating_sub(1)))
                .copied()
                .unwrap_or(0.0)
        };
        report += &format!(
            "q {q}: height p99 {:.3} max {:.3} px over {}; coast shift p99 {:.3} max {:.3} px over {} crossings\n",
            p(&height, 0.99), p(&height, 1.0), height.len(), p(&shift, 0.99), p(&shift, 1.0), shift.len()
        );
        assert!(!shift.is_empty(), "q {q}: no coast to measure on");
        worst = worst.max(p(&height, 1.0)).max(p(&shift, 1.0));
    }
    (report, worst)
}

/// How far from zero the lattice's land field can be and still be on the wrong
/// side of the coast, per map level: [`maps::LAND_ZONE`] keeps more than twice
/// of it, so outside the zone the lattice never moves a shore.
#[test]
fn the_land_lattice_is_out_by_less_than_its_zone() {
    let mut bad = false;
    for (level, q) in [(2usize, 512i32), (1, 2048)] {
        let mut worst = 0.0f64;
        for seed in [1000u64, 2000, 3000, 4000] {
            let maps = Maps::new(seed);
            let mut spots = places(&maps);
            spots.extend(maps.land().find_place(-0.08, -0.01, 4096.0));
            spots.extend(maps.land().find_place(-0.01, 0.01, 2048.0));
            for (px, pz) in spots {
                let min = [px as i32 - 12 * q, pz as i32 - 12 * q];
                let max = [min[0] + 24 * q, min[1] + 24 * q];
                maps.prepare(min, max, q);
                let view = maps.view_lod(q, min, max);
                for j in 0..96 {
                    for i in 0..96 {
                        let (x, z) = (f64::from(min[0] + i * q / 4), f64::from(min[1] + j * q / 4));
                        let lat = view.land_mix_only(x, z);
                        let exact = maps.land().sample(x, z).0;
                        // What the zone must cover: how far from zero the lattice
                        // can be and still say the wrong side of the coast.
                        if (lat < 0.0) != (exact < 0.0) {
                            worst = worst.max(lat.abs());
                        }
                    }
                }
            }
        }
        eprintln!(
            "level {level}: the lattice has the wrong side of the coast up to {worst:.5} from zero; the zone is {}",
            maps::LAND_ZONE[level]
        );
        bad |= worst * 2.0 >= maps::LAND_ZONE[level];
    }
    assert!(!bad, "the lattice is out by more than half a zone");
}

/// One definition: a column read through a view over a whole patch's area (the
/// corners made once) and through a view of its own (four corners) has the same
/// land field, bit for bit, at map levels 1 and 2.
#[test]
fn a_single_column_and_a_patch_read_the_same_land_field() {
    let maps = Maps::new(2000);
    let (px, pz) = maps
        .land()
        .find_place(-0.02, 0.05, 2048.0)
        .expect("a coast");
    for (level, q) in [(2usize, 512i32), (1, 2048)] {
        let min = [px as i32 - 6 * q, pz as i32 - 6 * q];
        let max = [min[0] + 12 * q, min[1] + 12 * q];
        maps.prepare(min, max, q);
        let patch = maps.view(level, min, max);
        for k in 0..200i32 {
            let h = hash(77, i64::from(k), i64::from(level as i32));
            let (x, z) = (
                f64::from(min[0]) + (lo01(h) * 12.0 * f64::from(q)).floor(),
                f64::from(min[1]) + (hi01(h) * 12.0 * f64::from(q)).floor(),
            );
            let own = maps.view(level, [x as i32, z as i32], [x as i32, z as i32]);
            // The mix alone, so that the coast zone's exact reads (all of
            // this area, near a coast) do not hide it.
            assert_eq!(
                patch.land_mix_only(x, z).to_bits(),
                own.land_mix_only(x, z).to_bits(),
                "level {level} at ({x}, {z})"
            );
            assert_eq!(patch.land_at(x, z).to_bits(), own.land_at(x, z).to_bits());
        }
    }
}

/// **The sea floor under the lattice**: outside the coast zone the lattice
/// answers for the sea floor too (`k * SEA_FLOOR_PER_FIELD`), and there its
/// error is not zero. Measured here against the exact field, with the depth it
/// occurs at, in blocks and in pixels at the nearest distance the level is
/// drawn from. The far terrain's water is opaque beyond the voxels' join
/// (#342, `water.wgsl`'s `toward_join`) and a level 1 or 2 quad is drawn from
/// 16 km, so the floor is never seen at these levels; the test asserts what
/// the numbers are, so that a lattice made coarser shows here.
#[test]
fn the_sea_floor_error_of_the_lattice_is_known() {
    // Where water is shallow enough to be seen through at all (the voxels' own
    // water is opaque after 48 blocks of way through it, `water_sight`).
    const SHALLOW: f64 = 64.0;
    for (level, q) in [(2usize, 512i32), (1, 2048)] {
        let pixel = f64::from(q) / 32.0;
        let (mut worst, mut deep_at, mut shallow, mut samples) = (0.0f64, 0.0f64, 0.0f64, 0usize);
        for seed in [1000u64, 2000, 3000, 4000] {
            let maps = Maps::new(seed);
            let mut spots = places(&maps);
            spots.extend(maps.land().find_place(-0.08, -0.01, 4096.0));
            spots.extend(maps.land().find_place(-0.01, 0.01, 2048.0));
            for (px, pz) in spots {
                let min = [px as i32 - 12 * q, pz as i32 - 12 * q];
                let max = [min[0] + 24 * q, min[1] + 24 * q];
                maps.prepare(min, max, q);
                let view = maps.view_lod(q, min, max);
                let exact = maps.view_lod(q, min, max).with_exact_land();
                for j in 0..96 {
                    for i in 0..96 {
                        let (x, z) = (min[0] + i * q / 4, min[1] + j * q / 4);
                        let (a, b) = (view.ground_lod(x, z), exact.ground_lod(x, z));
                        // Under water in the exact field: the floor below sea level.
                        if b < 0 {
                            samples += 1;
                            let err = (f64::from(a) - f64::from(b)).abs() / 256.0;
                            let depth = -f64::from(b) / 256.0;
                            if depth <= SHALLOW {
                                shallow = shallow.max(err);
                            }
                            if err > worst {
                                worst = err;
                                deep_at = depth;
                            }
                        }
                    }
                }
            }
        }
        eprintln!(
            "level {level}: sea floor out by {worst:.2} blocks at most ({:.3} px), at {deep_at:.0} blocks deep; at most {shallow:.3} blocks ({:.4} px) in water up to {SHALLOW} deep; {samples} columns",
            worst / pixel,
            shallow / pixel
        );
        assert!(samples > 1000);
        // What the floor can show through shallow water stays under the quarter pixel.
        assert!(
            shallow / pixel < 0.25,
            "level {level}: {shallow} blocks in shallow water"
        );
    }
}

#[test]
fn the_bound_holds_with_the_rock_too() {
    // The hard layers climb steeper than the table: the bound asks the rock.
    let (mut lowland, mut worst_small) = (0, 0);
    for seed in [1000u64, 2000, 3000] {
        let run = bound_run(&Maps::with_rock(seed), 3000);
        eprintln!("rock, seed {seed}: {run:?}");
        assert_eq!(run.outside, 0, "seed {seed}: a surface outside the bound");
        lowland += run.lowland;
        worst_small = worst_small.max(run.worst_small);
    }
    eprintln!(
        "rock: lowland areas {lowland}, worst bound over the sampled top {} blocks up to 16 km",
        worst_small / 256
    );
    assert!(lowland > 300);
    assert!(
        worst_small <= 128 * 256,
        "the bound reaches {} blocks over a lowland area",
        worst_small / 256
    );
}

#[test]
fn reach_covers_the_climb_of_the_finer_levels_with_the_rock() {
    let mut worst = 0.0f64;
    for seed in [1000u64, 2000, 3000] {
        let maps = Maps::with_rock_reach(seed, 1.0);
        for (level, step) in [(1usize, 256), (2, 16)] {
            let (r, columns, _) = reach_needed(&maps, &places(&maps), level, 24, step);
            eprintln!(
                "rock, seed {seed} map level {level}: REACH needed {r:.3} over {columns} columns"
            );
            worst = worst.max(r);
        }
    }
    assert!(worst * 1.25 <= REACH, "REACH {REACH} < 1.25 * {worst}");
}

/// The places of `maps` with the spread [`bound_run`] gives them, and the middles
/// of the largest lakes of map levels 0, 1 and 2 in the region of that level that
/// holds each place, with a spread of four radii (§12.18): where a lake moves the
/// land.
fn places_and_lakes(maps: &Maps) -> Vec<((f64, f64), f64)> {
    let mut out: Vec<_> = places(maps).into_iter().map(|p| (p, 8_000.0)).collect();
    let mut ids = vec![];
    for p in places(maps) {
        for (level, sp) in SPACING.iter().enumerate().take(3) {
            let size = REGION_NODES as f64 * sp;
            let made = maps.made(RegionKey::new(
                level,
                (p.0 / size).floor() as i64,
                (p.1 / size).floor() as i64,
            ));
            let largest = made
                .lakes
                .iter()
                .filter(|l| l.level as usize == level && !ids.contains(&l.id))
                .max_by(|a, b| a.r.total_cmp(&b.r));
            if let Some(l) = largest {
                ids.push(l.id);
                out.push(((l.x, l.z), 4.0 * l.r));
            }
        }
    }
    out
}

/// For each sample said in `seen`, the nearest lake listed by the map level 3
/// region that holds it: its level, radius, distance from the shore in radii.
fn maps_lakes_near(maps: &Maps, seen: &[String]) -> Vec<String> {
    let mut out = vec![];
    for s in seen {
        let inner = &s[1..s.find(')').unwrap()];
        let mut it = inner.split(", ").map(|v| v.parse::<i32>().unwrap());
        let (x, z) = (it.next().unwrap(), it.next().unwrap());
        let made = maps.made(RegionKey::new(
            3,
            (x as i64).div_euclid(2048),
            (z as i64).div_euclid(2048),
        ));
        let near = made
            .lakes
            .iter()
            .map(|l| {
                (
                    l.sdf(x as f64, z as f64) / l.r,
                    l.level,
                    l.r,
                    l.h as f64 / 256.0,
                    l.dry,
                )
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        out.push(format!(
            "{s}; nearest lake (shore distance in radii, level, radius, height, dry) {near:?}"
        ));
    }
    out
}

/// The seeds the lakes' variants run on: two of the tests' seeds, and the maps of
/// the world the game plays in (`maps_seed` of the default seed, since #537).
fn lake_seeds() -> [u64; 3] {
    [1000, 2000, crate::worldgen::maps_seed(crate::DEFAULT_SEED)]
}

/// Measured over lowland, the bound's top over the sampled top: 118 / 118 / 134
/// blocks with the lakes, 108 / 120 / 134 without them (seeds 1000, 2000, the
/// game's). The 134 of the game's seed round these places is the land's.
#[test]
fn the_bound_holds_with_the_lakes_too() {
    // A lake moves the land that drains through it (§12.18, item 5: down by up to
    // 190 blocks, and on map level 1 up by up to 153 where a parent's line took
    // another way): the bound the far selection reads must hold over that land
    // before the game can switch the lakes on. Random areas round the places and
    // round the largest lakes. It found the floor of a lake: nodes of one height,
    // and a ground one 256th under them (19 of 3,000 areas of seed 1000, inside
    // its largest lake), until `widen` took its low side one 256th lower.
    let (mut lowland, mut lakes) = (0, 0);
    for seed in lake_seeds() {
        let maps = Maps::with_lakes(seed);
        let ps = places_and_lakes(&maps);
        let found = ps.len() - places(&maps).len();
        let run = bound_run_at(&maps, &ps, 3000);
        // The same areas without the lakes.
        let plain = bound_run_at(&Maps::new(seed), &ps, 3000);
        eprintln!(
            "lakes, seed {seed}: {found} lakes, {run:?}\n  without the lakes: {} outside, the bound up to {} blocks over a lowland area",
            plain.outside,
            plain.worst_small / 256
        );
        if run.outside > 0 {
            for l in maps_lakes_near(&maps, &run.seen) {
                eprintln!("  {l}");
            }
        }
        assert_eq!(run.outside, 0, "seed {seed}: a surface outside the bound");
        // Over lowland up to 16 km wide the bound's top stays within the 128 blocks
        // over the sampled top that `surface_bound_holds` keeps, or no further than
        // the same land without the lakes reaches.
        assert!(
            run.worst_small <= plain.worst_small.max(128 * 256),
            "seed {seed}: the bound reaches {} blocks over a lowland area, {} without the lakes",
            run.worst_small / 256,
            plain.worst_small / 256
        );
        lakes += found;
        lowland += run.lowland;
    }
    assert!(lakes >= 6, "{lakes} lakes looked at");
    assert!(lowland > 300);
}

/// The lakes need no more `REACH` than the land without them: the steepest cells
/// of map levels 1 and 2 round the places and round the largest lakes, each
/// region looked at with the lakes and without. Measured: the same at five of the
/// six (seed, level) and lower with the lakes at the sixth (seed 1000, map level
/// 1: 0.536 against 0.544). The worst, 0.693 at map level 2 of seed 1000, is in
/// the region of its largest lake with or without it, and over the places alone
/// `reach_covers_the_climb_of_the_finer_levels` sees 0.68: that one is the land's,
/// not the lakes'.
#[test]
fn the_lakes_need_no_more_reach_than_the_land_without_them() {
    // Chosen, not derived: a hundredth of a cell's climb at `REACH` 1, so that
    // the float of an equal climb is not a failure.
    const SLACK: f64 = 0.01;
    let mut lakes = 0;
    for seed in lake_seeds() {
        let maps = Maps::with_lakes_reach(seed, 1.0);
        let ps: Vec<_> = places_and_lakes(&maps)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        // Without lakes the two would be the same maps, and agree.
        lakes += ps.len() - places(&maps).len();
        let plain = Maps::with_reach(seed, 1.0);
        for (level, step) in [(1usize, 256), (2, 16)] {
            let (r, columns, at) = reach_needed(&maps, &ps, level, 24, step);
            let (r0, _, at0) = reach_needed(&plain, &ps, level, 24, step);
            eprintln!(
                "seed {seed} map level {level}: REACH needed {r:.3} with the lakes, {r0:.3} without, over {columns} columns"
            );
            assert!(
                r <= r0 + SLACK,
                "seed {seed} map level {level}: the lakes need REACH {r:.3}, the land without them {r0:.3}\n  with: {at}\n  without: {at0}"
            );
        }
    }
    assert!(lakes >= 6, "{lakes} lakes looked at");
}

/// The longest and the shortest chord through a lake's middle, in blocks: 180
/// directions over half a turn, toward the points of two sides of a square (no
/// trigonometry in a simulation crate, rule 1), the shore walked out to both ways
/// in steps of `r / 64`.
fn lake_chords(l: &super::lakes::Lake) -> (f64, f64) {
    let ray = |dx: f64, dz: f64| {
        let mut t = 0.0;
        while t < 10.0 * l.r && l.sdf(l.x + dx * t, l.z + dz * t) < 0.0 {
            t += l.r / 64.0;
        }
        t
    };
    let n = 90;
    let chords: Vec<f64> = (0..2 * n)
        .map(|k| {
            let s = -1.0 + 2.0 * (k % n) as f64 / n as f64;
            let (dx, dz) = if k < n { (1.0, s) } else { (-s, 1.0) };
            let len = (dx * dx + dz * dz).sqrt();
            ray(dx / len, dz / len) + ray(-dx / len, -dz / len)
        })
        .collect();
    (
        chords.iter().cloned().fold(0.0, f64::max),
        chords.iter().cloned().fold(f64::MAX, f64::min),
    )
}

/// How large the lakes are, for the owner's question of how large they may be
/// (#353): the lakes of map level 0 in the nine regions of that level round the
/// origin (3,146 km square) of the lakes' seeds, their longest and shortest chord
/// through the middle, and how many are dry. A lake's outline is in units of its
/// radius on every level, so the finer levels' lakes are these, scaled by the
/// spacing (1/8 on map level 1, 1/64 on map level 2).
#[test]
#[ignore = "a measurement: prints how large the lakes are"]
fn the_lakes_sizes_measured() {
    for seed in lake_seeds() {
        let maps = Maps::with_lakes(seed);
        let mut seen = std::collections::HashSet::new();
        let mut all = vec![];
        for rz in -1..=1 {
            for rx in -1..=1 {
                for l in maps.made(RegionKey::new(0, rx, rz)).lakes.iter() {
                    if l.level == 0 && seen.insert(l.id) {
                        let (long, short) = lake_chords(l);
                        all.push((long, short, l.r, l.dry));
                    }
                }
            }
        }
        let n = all.len();
        let dry = all.iter().filter(|a| a.3).count();
        let mut long: Vec<f64> = all.iter().map(|a| a.0).collect();
        long.sort_by(f64::total_cmp);
        let mut short: Vec<f64> = all.iter().map(|a| a.1).collect();
        short.sort_by(f64::total_cmp);
        let per_r = all.iter().map(|a| a.0 / a.2).fold(0.0, f64::max);
        let km = |v: f64| v / 1000.0;
        eprintln!(
            "seed {seed}: {n} lakes of map level 0, {dry} dry; longest chord median {:.1} km, 90th {:.1}, largest {:.1}; shortest chord median {:.1} km, largest {:.1}; longer than 5 km: {}; longest chord at most {per_r:.2} radii",
            km(long[n / 2]),
            km(long[n * 9 / 10]),
            km(long[n - 1]),
            km(short[n / 2]),
            km(short[n - 1]),
            long.iter().filter(|&&v| v > 5000.0).count()
        );
    }
}

/// **A square's valley level is the height of its lowest node**, one by one as well
/// as from the pyramid (`docs/CAVES.md` §4.3). So it is the lowest ground there, give
/// or take a few blocks: the floor of the valley, that of a dry basin far under the
/// sea too, and the sea's own level at sea.
#[test]
fn a_valleys_level_is_the_lowest_node_of_its_square() {
    let (mut dry, mut wet, mut under) = (Vec::new(), 0, 0);
    for seed in [1000u64, 2000] {
        let maps = Maps::new(seed);
        let sea = maps.land().find_place(-0.3, -0.1, 4096.0);
        let basin = (0..4).find_map(|i| {
            let made = maps.made(RegionKey::new(0, -(i % 2), -(i / 2)));
            let side = REGION_NODES;
            let nodes = (0..side * side).map(|k| made.ground.node(k % side, k / side));
            let lowest = nodes
                .filter(|n| !n.bad)
                .min_by(|a, b| a.h.total_cmp(&b.h))?;
            (lowest.h < -60.0).then_some((lowest.x, lowest.z))
        });
        for p in places(&maps).into_iter().chain(sea).chain(basin) {
            let first = [p.0, p.1].map(|v| (v as i32).div_euclid(VALLEY_SQUARE) - 2);
            for square in (0..16).map(|i| [first[0] + i % 4, first[1] + i / 4]) {
                let nodes = (0..256).map(|i| [square[0] * 16 + i % 16, square[1] * 16 + i / 16]);
                let heights = nodes.filter_map(|at| {
                    let [rx, rz] = at.map(|v| i64::from(v).div_euclid(REGION_NODES as i64));
                    let [i, j] = at.map(|v| v.rem_euclid(REGION_NODES as i32) as usize);
                    let node = maps.made(RegionKey::new(3, rx, rz)).ground.node(i, j);
                    (!node.bad).then_some(node.h)
                });
                let lowest = heights.fold(f64::INFINITY, f64::min).floor() as i32;
                let level = maps.valley_level(square);
                assert_eq!(level, SEA_LEVEL + lowest, "seed {seed}, {square:?}");
                if level == SEA_LEVEL {
                    wet += 1;
                    continue;
                }
                under += usize::from(level < SEA_LEVEL);
                let [x, z] = square.map(|v| v * VALLEY_SQUARE + 8);
                let ground = (0..1024).map(|i| maps.ground(x + i % 32 * 16, z + i / 32 * 16));
                let ground = ground.min().unwrap().div_euclid(256);
                dry.push(SEA_LEVEL + ground - level);
            }
        }
    }
    dry.sort_unstable();
    println!(
        "the lowest ground over the valley's level: {dry:?}; {wet} at the sea, {under} under it"
    );
    let counts = [dry.len(), wet, under];
    assert!(dry.len() > 40 && wet > 5 && under > 10, "{counts:?}");
    assert!(dry[0] >= -6 && dry[dry.len() - 1] <= 12, "{dry:?}");
}

/// **Land that a canyon lifts carries its valley's level up with it**, so that its
/// caves lie as far under it as they would have; and where a canyon lifts nothing
/// the level stays. Made ready first, it is read without making anything, the
/// canyon's walls neither.
#[test]
fn a_canyon_lifts_the_valleys_level_with_its_land() {
    let (maps, plain) = (Maps::with_canyons(4000), Maps::new(4000));
    let plan = maps.canyon_cell(0, -2).expect("maps with canyons");
    let middle = |square: [i32; 2]| square.map(|v| v * VALLEY_SQUARE + VALLEY_SQUARE / 2);
    let (mut lifted, mut level) = (0, 0);
    for canyon in &plan.canyons {
        let (min, max) = canyon.lifted_area();
        let squares = (0..400).map(|i| {
            [0, 1].map(|a| {
                let wide = (max[a] - min[a]) as u64;
                let at = min[a] + (hash(3, i, a as i64) % wide) as i32;
                at.div_euclid(VALLEY_SQUARE)
            })
        });
        let is_lifted = |square: &[i32; 2]| {
            let [x, z] = middle(*square);
            canyon.lift_at(x, z) > 0
        };
        let first = squares.clone().find(is_lifted).expect("lifted land");
        maps.prepare_valleys(first, first.map(|v| v + 1));
        let before = maps.made_by_others();
        for k in 0..4 {
            maps.valley_level([first[0] + k % 2, first[1] + k / 2]);
        }
        assert_eq!(maps.made_by_others(), before, "from {first:?}");
        for square in squares {
            let [x, z] = middle(square);
            let ground = maps.ground(x, z);
            let lift = maps.canyon_ground(ground, x, z) - ground;
            let up = maps.valley_level(square) - plain.valley_level(square);
            let most = plan.canyons.iter().map(|c| c.lift_at(x, z)).max();
            if most == Some(0) {
                assert_eq!(up, 0, "{square:?}");
                level += 1;
            } else if most == Some(lift) && plain.valley_level(square) > SEA_LEVEL {
                // The square's middle lies outside the canyon's walls.
                assert!((up - lift / 256).abs() <= 1, "{square:?}: {up} of {lift}");
                lifted += 1;
            }
        }
    }
    assert!(lifted > 100 && level > 20, "{lifted} lifted, {level} level");
}
