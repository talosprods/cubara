//! The water of the maps (`docs/PHASE3_ARCHITECTURE.md` §12.17, issue #353), each
//! property over three seeds.
//!
//! Every property here has been seen to fail with the code it guards broken on
//! purpose; the pull request lists what was injected and what caught it.

use super::check::sites;
use super::node::{flag, wet_state, NodeGrid, DX, DZ, NO_KEY};
use super::water::{downstream, KAPPA, QEND, QSTART};
use super::*;

const SEEDS: [u64; 3] = [1000, 2000, 3000];

fn ranges(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::ranges_only(seed))
}

fn rocky(seed: u64) -> RegionBuilder<RangeSteepness> {
    RegionBuilder::new(seed, RangeSteepness::ranges_only(seed).with_rock())
}

/// The three kinds of land the properties run on: plain ranges, and ranges with
/// rock layers.
type Make = fn(u64) -> RegionBuilder<RangeSteepness>;

fn lands() -> [(&'static str, Make); 2] {
    [("ranges", ranges), ("rock", rocky)]
}

/// The nodes of region `(rx, rz)` and the ring of nodes round it, with their water.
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

/// FNV-1a over the water of a region: for every node its water (zero unless wet)
/// as eight bytes and its state as one. What a pin below was taken from the
/// prototype's own dump with.
fn water_hash(region: &Region) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for j in 0..REGION_NODES as i16 {
        for i in 0..REGION_NODES as i16 {
            let (q, s) = region.water.get(i, j).map_or((0, 0), |n| (n.q, n.state));
            for b in q.to_le_bytes().into_iter().chain([s]) {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    h
}

/// `(seed, map level, rx, rz, hash)`: the prototype's water, region by region, on
/// its own climate (`worldmap dumpw`, `ENGINE=ranges FIXES=1`; hashed as
/// [`water_hash`] does). The same three places per seed as the pins of the maps
/// themselves, every map level.
const PROTOTYPE_PINS: [(u64, usize, i64, i64, u64); 23] = [
    (1000, 0, 0, 0, 0x33eabbff4eef6744),
    (1000, 1, 0, 0, 0xa56cb44eefc9fb3a),
    (1000, 2, 0, 0, 0x9f18e6eac8c5b715),
    (1000, 3, 0, 0, 0xc1931beaa10438dc),
    (1000, 0, -1, 0, 0xaa7729cc89f870e8),
    (1000, 1, -1, 0, 0x09f0180f97051fd0),
    (1000, 2, -1, 1, 0xca470d28a0bd34a5),
    (1000, 3, -8, 15, 0x0364f684defca485),
    (1000, 1, 7, 1, 0xf913a07c534b72ce),
    (1000, 2, 59, 9, 0x2857514b489b8a30),
    (1000, 3, 473, 77, 0x56f5de791bb6360e),
    (2000, 2, 0, 0, 0xc2f57d38ba895cce),
    (2000, 3, 7, 0, 0xb42c159d338e7734),
    (2000, 2, -2, 2, 0x55bdce6ac6358764),
    (2000, 3, -16, 23, 0x9f224c02745c0e8d),
    (2000, 2, 30, 3, 0x3be8f2e63c85021c),
    (2000, 3, 244, 28, 0x07136123eb8483af),
    (3000, 2, 0, 0, 0x3c04724aa876b99d),
    (3000, 3, 0, 0, 0x3d2584367d0c6fe3),
    (3000, 2, -3, -1, 0xf80695286c7b50db),
    (3000, 3, -24, -8, 0xe3c7bb37d35b7eff),
    (3000, 2, 7, 0, 0x2edb3621ffccdcba),
    (3000, 3, 61, 3, 0xe53479fbcf68f836),
];

#[test]
fn the_water_is_the_prototypes_on_the_prototypes_climate() {
    // The same numbers as the prototype's, node for node, in 23 regions of three
    // seeds and all four map levels (levels 0 and 1 of seed 1000 only, for the time), wet or dried up: the accumulation, the dry
    // land's loss, the hysteresis, the parent's water along its lines, the
    // order of the arms. (The climate is the prototype's own here, so that a
    // difference could only be the water's.)
    for (seed, level, rx, rz, want) in PROTOTYPE_PINS {
        let mut b = ranges(seed).with_prototype_climate();
        let got = water_hash(&b.region(level, rx, rz));
        assert_eq!(
            got, want,
            "seed {seed}, map level {level}, region {rx} {rz}: {got:#018x}"
        );
    }
}

use std::sync::{Mutex, OnceLock};

/// One builder per land and seed, shared by every test of this file: the regions
/// are made once (the tests take turns), not once per test.
fn shared(land: usize, seed: usize) -> &'static Mutex<RegionBuilder<RangeSteepness>> {
    static B: OnceLock<Vec<Mutex<RegionBuilder<RangeSteepness>>>> = OnceLock::new();
    let all = B.get_or_init(|| {
        let mut v = Vec::new();
        for (_, make) in lands() {
            for s in SEEDS {
                v.push(Mutex::new(make(s)));
            }
        }
        v
    });
    &all[land * SEEDS.len() + seed]
}

/// Run `f` over every land and seed with that builder.
fn each(mut f: impl FnMut(&str, u64, &mut RegionBuilder<RangeSteepness>)) {
    // The first caller makes the regions of every site, one thread to a builder.
    static WARM: std::sync::Once = std::sync::Once::new();
    WARM.call_once(|| {
        std::thread::scope(|s| {
            for li in 0..lands().len() {
                for si in 0..SEEDS.len() {
                    s.spawn(move || {
                        let mut b = shared(li, si).lock().unwrap_or_else(|e| e.into_inner());
                        for (level, rx, rz) in sites(&mut b) {
                            let _ = ring(&mut b, level, rx, rz);
                        }
                    });
                }
            }
        });
    });
    for (li, (name, _)) in lands().into_iter().enumerate() {
        for (si, seed) in SEEDS.into_iter().enumerate() {
            f(
                name,
                seed,
                &mut shared(li, si).lock().unwrap_or_else(|e| e.into_inner()),
            );
        }
    }
}

fn is_river(g: &NodeGrid, v: usize) -> bool {
    g.water[v].state != wet_state::NEVER && g.nodes[v].flags & (flag::SEA | flag::BAD) == 0
}

/// Whether node `v` has an arm of state `s` running into it.
fn has_arm(g: &NodeGrid, v: usize, s: u8) -> bool {
    (0..8u8).any(|d| {
        let u = g.step(v, d);
        let q = &g.nodes[u];
        q.down == (d + 4) & 7
            && q.flags & (flag::END | flag::SEA | flag::BAD) == 0
            && g.water[u].state == s
    })
}

/// The land and sea sites of one seed with their grids, every land: `(land name,
/// seed, level, rx, rz, grid with a ring of nodes round the region)`.
fn for_every_site(mut f: impl FnMut(&str, u64, usize, i64, i64, &NodeGrid)) {
    each(|name, seed, b| {
        for (level, rx, rz) in sites(b) {
            let g = ring(b, level, rx, rz);
            f(name, seed, level, rx, rz, &g);
        }
    });
}

#[test]
fn every_river_runs_down() {
    // The climb's order strictly decreases along every river (so there is no
    // uphill step and no loop), and a river node's receiver is never higher.
    // A node on a line of the map above has the height that line gave it, and two
    // neighbours on a level stretch of the line (a pool before a step) can have the
    // same key: there the order is "not up". Every other node of a river is
    // strictly higher than its receiver.
    let (mut checked, mut equal_keys, mut level_seeds, mut up_seeds) =
        (0usize, 0usize, 0usize, 0usize);
    for_every_site(|name, seed, level, rx, rz, g| {
        for j in 1..g.h - 1 {
            for i in 1..g.w - 1 {
                let v = j * g.w + i;
                let n = &g.nodes[v];
                if !is_river(g, v) || n.flags & (flag::END | flag::SINK) != 0 || n.down >= 8 {
                    continue;
                }
                let r = &g.nodes[g.step(v, n.down)];
                checked += 1;
                assert!(
                    r.height_256() <= n.height_256(),
                    "{name} seed {seed}, map level {level}, region {rx} {rz}: a river runs uphill at ({i}, {j})"
                );
                if n.flags & flag::SEED == 0 {
                    equal_keys += (r.key >= n.key) as usize;
                } else {
                    level_seeds += (r.key == n.key) as usize;
                    up_seeds += (r.key > n.key) as usize;
                }
            }
        }
    });
    assert!(checked > 5_000, "{checked} river steps checked");
    eprintln!("{checked} river steps, {level_seeds} level steps along a parent's line");
    assert_eq!(
        equal_keys, 0,
        "steps of the climb's own nodes that do not go strictly down in the key"
    );
    // On a parent's line the key's low bits (the path length, interpolated along
    // the line) can tie or invert by a unit at the same height; the height itself
    // never rises (asserted above), so this is not a step up.
    eprintln!("{up_seeds} of them with a path length one unit longer at the same height");
}

#[test]
fn every_river_ends_in_the_sea_or_a_basin() {
    // Walk down from every river node of a region: the way ends at the sea (a node
    // that runs into it, `END`) or at the floor of a basin (`SINK`), never stuck
    // and never in a loop. A walk that leaves the ring of nodes is not counted
    // (the next region's), but most walks must end inside it.
    let (mut sea, mut basin, mut left) = (0usize, 0usize, 0usize);
    for_every_site(|name, seed, level, rx, rz, g| {
        for j in 1..g.h - 1 {
            for i in 1..g.w - 1 {
                let start = j * g.w + i;
                if !is_river(g, start) {
                    continue;
                }
                let (mut v, mut steps) = (start, 0usize);
                let end = loop {
                    let n = &g.nodes[v];
                    if n.flags & flag::SINK != 0 {
                        break Some(true);
                    }
                    assert!(
                        n.flags & flag::BAD == 0 && n.down < 8,
                        "{name} seed {seed}, map level {level}, region {rx} {rz}: a river is stuck at ({i}, {j})"
                    );
                    if n.flags & flag::END != 0 {
                        break Some(false);
                    }
                    let (x, z) = (v % g.w, v / g.w);
                    let (nx, nz) = (
                        x as i64 + DX[n.down as usize],
                        z as i64 + DZ[n.down as usize],
                    );
                    if nx < 0 || nz < 0 || nx >= g.w as i64 || nz >= g.h as i64 {
                        break None;
                    }
                    v = g.step(v, n.down);
                    steps += 1;
                    assert!(
                        steps <= g.w * g.h,
                        "{name} seed {seed}, map level {level}, region {rx} {rz}: a river loops from ({i}, {j})"
                    );
                };
                match end {
                    Some(true) => basin += 1,
                    Some(false) => sea += 1,
                    None => left += 1,
                }
            }
        }
    });
    eprintln!("river nodes walked: {sea} to the sea, {basin} to a basin, {left} left the ring");
    assert!(sea > 5_000, "{sea} walks ended at the sea");
    assert!(left < sea + basin, "most walks must end inside the ring");
}

#[test]
fn a_dried_up_river_does_not_start_again() {
    // Where a river is wet and a dried-up arm runs into it, a wet arm runs into
    // it as well (a tributary joined): the water of a dry bed does not come back
    // by itself. Nodes on a line of the map above take that map's water, and are
    // counted apart.
    let (mut dried, mut joined, mut seeded) = (0usize, 0usize, 0usize);
    let mut restarts = Vec::new();
    for_every_site(|name, seed, level, rx, rz, g| {
        for j in 1..g.h - 1 {
            for i in 1..g.w - 1 {
                let v = j * g.w + i;
                if !is_river(g, v) {
                    continue;
                }
                if g.water[v].state == wet_state::DRY {
                    dried += 1;
                    continue;
                }
                if has_arm(g, v, wet_state::DRY) {
                    if has_arm(g, v, wet_state::WET) {
                        joined += 1;
                    } else if g.nodes[v].flags & flag::SEED != 0 {
                        seeded += 1;
                    } else {
                        restarts.push(format!(
                            "{name} seed {seed}, map level {level}, region {rx} {rz}: ({i}, {j})"
                        ));
                    }
                }
            }
        }
    });
    eprintln!("dried up {dried}, joined by a wet arm {joined}, on the parent's line {seeded}");
    assert!(
        dried > 50,
        "{dried} dry bed nodes: the sites must hold some"
    );
    assert!(
        joined > 0,
        "no dry arm met a wet one: the test does not look"
    );
    assert!(restarts.is_empty(), "restarts: {restarts:?}");
}

#[test]
fn a_finer_level_never_undercuts_its_parent() {
    // A node on a line of the map above keeps the height that line gave it. If
    // the land beside it (a node of the finer map that is not on a line) lies
    // lower, the finer map undercuts its parent's river. The neighbours are the
    // four orthogonal ones, the receiver and the arms: the grid has no
    // diagonals of its own to ask.
    let (mut seeds, mut under) = (0usize, Vec::new());
    for_every_site(|name, seed, level, rx, rz, g| {
        if level == 0 {
            return;
        }
        for j in 1..g.h - 1 {
            for i in 1..g.w - 1 {
                let v = j * g.w + i;
                let n = &g.nodes[v];
                if n.flags & flag::SEED == 0 || n.flags & (flag::SEA | flag::BAD) != 0 {
                    continue;
                }
                seeds += 1;
                let mut around: Vec<usize> = [0u8, 2, 4, 6].iter().map(|&d| g.step(v, d)).collect();
                if n.down < 8 {
                    around.push(g.step(v, n.down));
                }
                for d in 0..8u8 {
                    let u = g.step(v, d);
                    if g.nodes[u].down == (d + 4) & 7 {
                        around.push(u);
                    }
                }
                for u in around {
                    let m = &g.nodes[u];
                    if m.flags & (flag::SEED | flag::SEA | flag::BAD) == 0
                        && m.key != NO_KEY
                        && m.height_256() < n.height_256()
                    {
                        under.push(format!(
                            "{name} seed {seed}, map level {level}, region {rx} {rz}, ({i}, {j}): {} below",
                            (n.height_256() - m.height_256()) as f64 / 256.0
                        ));
                    }
                }
            }
        }
    });
    assert!(seeds > 2_000, "{seeds} nodes on a parent's line");
    assert!(
        under.is_empty(),
        "{} undercut: {:?}",
        under.len(),
        &under[..under.len().min(8)]
    );
}

/// The water of every node of a region, as `(state, water)`, sea and BAD nodes
/// as never wet.
fn waters(r: &Region) -> Vec<(u8, i64)> {
    let mut o = Vec::new();
    for j in 0..REGION_NODES as i16 {
        for i in 0..REGION_NODES as i16 {
            o.push(r.water.get(i, j).map_or((0, 0), |n| (n.state, n.q)));
        }
    }
    o
}

#[test]
fn rain_makes_rivers() {
    // The same land with the humidity raised by 300 per mille: every node that
    // carries a river keeps it, with at least as much water, and no river is
    // lost. The climb does not depend on the climate, so the land is the same.
    //
    // The water of a node on a line of the map above is the line's (the prototype's
    // rule: the wettest arm into a node grows to the node's water along its line,
    // every other arm keeps its own to the confluence). More rain can change which
    // arm is the wettest, and the other arm then carries less at the nodes near the
    // confluence than the wettest one did. So the water is compared at every node
    // the climb made itself, strictly, and at the nodes of a line by state only,
    // with the count of those that carry less printed (0.3% of them at the time
    // of writing; the pull request says it).
    let (mut more, mut new_wet, mut base_wet) = (0usize, 0usize, 0usize);
    let (mut seeds, mut less_on_a_line) = (0usize, 0usize);
    for seed in SEEDS {
        let mut dry = ranges(seed);
        let mut wet = ranges(seed).with_wet_shift(300);
        for (level, rx, rz) in sites(&mut dry) {
            let (a, b) = (dry.region(level, rx, rz), wet.region(level, rx, rz));
            assert!(a.to_bytes() == b.to_bytes(), "the rain moved the land");
            for (k, (p, q)) in waters(&a).into_iter().zip(waters(&b)).enumerate() {
                if p.0 == wet_state::WET {
                    base_wet += 1;
                    assert!(
                        q.0 == wet_state::WET,
                        "seed {seed}, map level {level}, region {rx} {rz}, node {k}: {p:?} lost its river in the rain {q:?}"
                    );
                    if a.grid.nodes[k].flags & flag::SEED != 0 {
                        seeds += 1;
                        less_on_a_line += (q.1 < p.1) as usize;
                    } else {
                        assert!(
                            q.1 >= p.1,
                            "seed {seed}, map level {level}, region {rx} {rz}, node {k}: {p:?} became {q:?} in the rain"
                        );
                    }
                    more += (q.1 > p.1) as usize;
                } else if q.0 == wet_state::WET {
                    new_wet += 1;
                }
            }
        }
    }
    eprintln!("rain: {less_on_a_line} of {seeds} wet nodes on a parent's line carry less");
    assert!(less_on_a_line * 100 < seeds, "{less_on_a_line} of {seeds}");
    assert!(base_wet > 5_000, "{base_wet} wet nodes");
    assert!(
        more > base_wet / 2,
        "only {more} of {base_wet} river nodes got more water"
    );
    assert!(
        new_wet > 1_000,
        "{new_wet} new river nodes: the rain starts rivers"
    );
}

#[test]
fn the_dry_land_takes_what_the_formula_says() {
    // The loss along a river (`(sqrt(q) - KAPPA x aridity x km)^2`, or nothing).
    // Exact values.
    assert_eq!(
        downstream(10_000, 1.0, 10_000.0),
        6_400,
        "100 - 2 x 10 = 80"
    );
    assert_eq!(downstream(10_000, 0.5, 10_000.0), 8_100, "100 - 10 = 90");
    assert_eq!(downstream(10_000, 1.0, 50_000.0), 0, "100 - 100 = nothing");
    assert_eq!(downstream(10_000, 1.0, 80_000.0), 0, "never negative water");
    // Wet land takes nothing, to the one unit the square root loses.
    for q in [1, 40, 75, 1_000, 123_456, 9_999_999] {
        let d = downstream(q, 0.0, 12_345.0);
        assert!(d <= q && d >= q - 1, "{q} -> {d}");
    }
    // Monotone: more water gives more, more length, more aridity less.
    let mut last = 0;
    for q in (0..2_000_000).step_by(997) {
        let d = downstream(q, 0.7, 20_000.0);
        assert!(d >= last && d <= q);
        last = d;
    }
    for (arid, len) in [(0.3, 5_000.0), (0.8, 15_000.0), (1.0, 40_000.0)] {
        let mut last = i64::MAX;
        for k in 0..60 {
            let d = downstream(4_000_000, arid, len * k as f64 / 20.0);
            assert!(d <= last, "aridity {arid}: more length gave more water");
            last = d;
        }
        let mut last = i64::MAX;
        for k in 0..=20 {
            let d = downstream(4_000_000, k as f64 / 20.0, len);
            assert!(d <= last, "more aridity gave more water");
            last = d;
        }
    }
    // The loss is by the kilometre, so two steps are one: to a unit of rounding
    // a step each.
    for (q, a, l1, l2) in [
        (1_000_000, 0.9, 7_000.0, 11_000.0),
        (250_000, 0.4, 3_000.0, 21_000.0),
    ] {
        let two = downstream(downstream(q, a, l1), a, l2);
        let one = downstream(q, a, l1 + l2);
        assert!(
            (two - one).abs() <= 2 * (q as f64).sqrt() as i64,
            "{two} against {one}"
        );
    }
}

#[test]
fn a_large_river_crosses_a_desert_and_a_brook_does_not() {
    // The Nile (§12.6): in full desert (aridity 1) a river keeps its water until
    // `(sqrt(q) - sqrt(QEND)) / KAPPA` km, a trunk river of 4 million water for
    // about 1,000 km, a brook of 100 for under 2. Chosen examples, not measured.
    let lasts = |q: i64| {
        let mut km = 0.0;
        while downstream(q, 1.0, (km + 0.5) * 1_000.0) >= QEND && km < 5_000.0 {
            km += 0.5;
        }
        km
    };
    let (trunk, brook) = (lasts(4_000_000), lasts(100));
    assert!(trunk > 900.0, "a trunk river lasts {trunk} km");
    assert!(brook < 2.5, "a brook lasts {brook} km");
    let formula = ((4_000_000f64).sqrt() - (QEND as f64).sqrt()) / KAPPA;
    assert!((trunk - formula).abs() < 1.0, "{trunk} against {formula}");
    // The start is higher than the end: a brook is a river from QSTART, and dries
    // up only below QEND.
    const _: () = assert!(QSTART > QEND);
}

#[test]
fn the_same_water_from_two_windows() {
    // A region made from a window of the used margin and one of 8 nodes more has
    // the same rivers, node for node, wet or dried up, with the same water (the
    // margin of `MARGIN` is enough for the water too).
    // One thread to a builder (they are independent).
    let listed = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for (li, (name, _)) in lands().into_iter().enumerate() {
            for (si, seed) in SEEDS.into_iter().enumerate() {
                let listed = &listed;
                sc.spawn(move || {
                    let mut b = shared(li, si).lock().unwrap_or_else(|e| e.into_inner());
                    for (level, rx, rz) in sites(&mut b) {
                        if level < 2 && name == "rock" {
                            continue; // no rock on map levels 0 and 1: the plain land's
                        }
                        let a = b.region(level, rx, rz);
                        let c = b.build(level, rx, rz, MARGIN[level] + 8);
                        assert!(
                            a.water.nodes == c.water.nodes,
                            "{name} seed {seed}, map level {level}, region {rx} {rz}: a larger window gave other water"
                        );
                        listed.fetch_add(a.water.count(), std::sync::atomic::Ordering::Relaxed);
                    }
                });
            }
        }
    });
    let listed = listed.into_inner();
    assert!(listed > 5_000, "{listed} river nodes compared");
}

#[test]
fn the_lattice_is_close_to_the_exact_climate() {
    // What the lattice of `LATTICE_NODES` changes against the climate made at
    // every node: the share of land nodes whose state differs, and the relative
    // error of the water of the nodes wet in both. Bounds are chosen from the
    // measurement in section 12.17 with some room; the numbers are printed.
    let mut lat = ranges(1000);
    let mut exact = ranges(1000).with_exact_climate();
    // (differing, land, errors) per map level.
    let mut sum: [(usize, usize, Vec<f64>); 4] = Default::default();
    for (level, rx, rz) in sites(&mut lat).into_iter().take(8) {
        let (a, b) = (lat.region(level, rx, rz), exact.region(level, rx, rz));
        for j in 0..REGION_NODES as i16 {
            for i in 0..REGION_NODES as i16 {
                let n = &a.grid.nodes[j as usize * REGION_NODES + i as usize];
                if n.flags & (flag::SEA | flag::BAD) != 0 {
                    continue;
                }
                let (p, q) = (
                    a.water.get(i, j).map_or((0, 0), |w| (w.state, w.q)),
                    b.water.get(i, j).map_or((0, 0), |w| (w.state, w.q)),
                );
                let s = &mut sum[level];
                s.1 += 1;
                s.0 += (p.0 != q.0) as usize;
                if p.0 == wet_state::WET && q.0 == wet_state::WET {
                    s.2.push((p.1 - q.1).abs() as f64 / q.1.max(1) as f64);
                }
            }
        }
    }
    let share_bound = [0.02, 0.05, 0.05, 0.05];
    let mut failures = Vec::new();
    for (level, (differ, land, errs)) in sum.iter_mut().enumerate() {
        errs.sort_by(|a, b| a.total_cmp(b));
        let (med, p90) = (
            errs.get(errs.len() / 2).copied().unwrap_or(0.0),
            errs.get(errs.len() * 9 / 10).copied().unwrap_or(0.0),
        );
        let share = *differ as f64 / (*land).max(1) as f64;
        eprintln!(
            "lattice against exact, map level {level}: {:.2}% of {land} land nodes differ, q error median {:.3} p90 {:.3} over {} wet in both",
            share * 100.0, med, p90, errs.len()
        );
        failures.push((level, share, med, p90, *land));
    }
    for (level, share, med, p90, land) in failures {
        assert!(land > 1_000);
        assert!(share <= share_bound[level], "map level {level}: {share}");
        assert!(
            med <= 0.1 && p90 <= 0.5,
            "map level {level}: q error {med} {p90}"
        );
    }
}
