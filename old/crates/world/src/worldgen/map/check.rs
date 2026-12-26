//! Checks of what a map must be, written as functions over built regions: the
//! tests assert them, the `map_regions` example prints them for the report.
//!
//! The two properties of `docs/PHASE3_ARCHITECTURE.md` §12.11 that belong to the
//! climb: *every node is lower than the one above it*, and *no basin floor is
//! connected to the sea below its rim*.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use super::node::{flag, MapNode, DX, DZ};
use super::region::RegionBuilder;
use super::steepness::Steepness;
use super::{REGION_NODES, SPACING};

/// Where a walk down from a land node ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Sea,
    Basin,
    /// A node with no way down that is not the end of a river.
    Stuck,
    /// More steps than any real path has.
    Loop,
}

/// What walking down from every land node of an area found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DownhillReport {
    /// Land nodes walked from.
    pub land: usize,
    /// Steps that went to a node whose height is higher.
    pub uphill: usize,
    pub sea: usize,
    pub basin: usize,
    pub stuck: usize,
    pub looped: usize,
}

/// Walk down from every land node in the rectangle of node indices `[x0, x1) x
/// [z0, z1)` of `level`, following the receivers across region borders to the
/// sea or a basin.
pub fn downhill<S: Steepness>(
    b: &mut RegionBuilder<S>,
    level: usize,
    (x0, z0, x1, z1): (i64, i64, i64, i64),
) -> DownhillReport {
    let mut memo: BTreeMap<(i64, i64), End> = BTreeMap::new();
    let mut r = DownhillReport::default();
    for z in z0..z1 {
        for x in x0..x1 {
            if b.node(level, x, z).is_sea() {
                continue;
            }
            r.land += 1;
            let (mut p, mut path) = ((x, z), Vec::new());
            let end = loop {
                if let Some(e) = memo.get(&p) {
                    break *e;
                }
                if path.len() > 60_000 {
                    break End::Loop;
                }
                let q = b.node(level, p.0, p.1);
                path.push(p);
                if q.flags & flag::SINK != 0 {
                    break End::Basin;
                }
                if q.down >= 8 || q.flags & flag::BAD != 0 {
                    break End::Stuck;
                }
                if q.flags & flag::END != 0 {
                    break End::Sea;
                }
                let t = (p.0 + DX[q.down as usize], p.1 + DZ[q.down as usize]);
                if b.node(level, t.0, t.1).height_256() > q.height_256() {
                    r.uphill += 1;
                }
                p = t;
            };
            for p in path {
                memo.insert(p, end);
            }
            match end {
                End::Sea => r.sea += 1,
                End::Basin => r.basin += 1,
                End::Stuck => r.stuck += 1,
                End::Loop => r.looped += 1,
            }
        }
    }
    r
}

/// What the way from the sea to a basin's floor looks like on the deepened
/// surface of one map level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BasinWay {
    /// The basin, and the level-0 region it was found in.
    pub id: u64,
    pub region: (i64, i64),
    /// The lowest way in from outside the basin to its lowest node: the highest
    /// point on the lowest such way, in blocks.
    pub spill: f64,
    /// The basin's rim, in blocks.
    pub rim: f64,
    /// Its lowest node after deepening, in blocks.
    pub floor: f64,
    /// How far its rim is over its base, in blocks.
    pub span: f64,
}

impl BasinWay {
    /// How far under its rim the lowest way in runs: positive means the sea (or
    /// the land outside) can get in below the rim, which a basin must not allow.
    pub fn below_rim(&self) -> f64 {
        self.rim - self.spill
    }
}

/// For every closed basin of the level-0 regions `regions` (region indices, as
/// `(rx, rz)`) whose floor is below sea level, the lowest way in on the deepened
/// surface of `level`. At most `limit` basins.
pub fn basin_ways<S: Steepness>(
    b: &mut RegionBuilder<S>,
    level: usize,
    regions: &[(i64, i64)],
    limit: usize,
) -> Vec<BasinWay> {
    let mut found = Vec::new();
    let mut seen = Vec::new();
    for &(rx, rz) in regions {
        let r0 = b.region(0, rx, rz);
        for basin in &r0.grid.basins {
            if found.len() >= limit {
                return found;
            }
            if seen.contains(&basin.id) || basin.floor >= 0 {
                continue;
            }
            seen.push(basin.id);
            // The basin's box on level 0, from the nodes that drain to it, over
            // every region around the one it was found in.
            let mut bb = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
            let patch0 = b.patch(0, rx * 64 - 64, rz * 64 - 64, 192, 192);
            for (i, n) in patch0.nodes.iter().enumerate() {
                if n.basin > 0 && patch0.basins[n.basin as usize - 1].id == basin.id {
                    let (gx, gz) = (
                        patch0.x0 + (i % patch0.w) as i64,
                        patch0.z0 + (i / patch0.w) as i64,
                    );
                    bb = [bb[0].min(gx), bb[1].min(gz), bb[2].max(gx), bb[3].max(gz)];
                }
            }
            if bb[0] == i64::MAX {
                continue;
            }
            let k = 8i64.pow(level as u32);
            let (w, h) = (
                ((bb[2] - bb[0] + 7) * k) as usize,
                ((bb[3] - bb[1] + 7) * k) as usize,
            );
            let g = b.patch(level, (bb[0] - 3) * k, (bb[1] - 3) * k, w, h);
            let id = g
                .basins
                .iter()
                .position(|q| q.id == basin.id)
                .map(|k| k as u16 + 1);
            let Some(id) = id else { continue };
            let height: Vec<i64> = (0..g.nodes.len()).map(|v| g.height_256(v)).collect();
            // The lowest path from outside the basin to each node, where a path
            // costs its highest node: a flood from the border and the sea.
            let mut spill = vec![i64::MAX; height.len()];
            let mut heap = BinaryHeap::new();
            for (v, n) in g.nodes.iter().enumerate() {
                let (i, j) = (v % w, v / w);
                if n.basin != id && (n.is_sea() || i == 0 || j == 0 || i == w - 1 || j == h - 1) {
                    spill[v] = height[v];
                    heap.push(Reverse((height[v], v)));
                }
            }
            while let Some(Reverse((k, v))) = heap.pop() {
                if k > spill[v] {
                    continue;
                }
                let (i, j) = ((v % w) as i64, (v / w) as i64);
                for d in 0..8 {
                    let (a, c) = (i + DX[d], j + DZ[d]);
                    if a < 0 || c < 0 || a >= w as i64 || c >= h as i64 {
                        continue;
                    }
                    let u = c as usize * w + a as usize;
                    let z = k.max(height[u]);
                    if z < spill[u] {
                        spill[u] = z;
                        heap.push(Reverse((z, u)));
                    }
                }
            }
            let (mut low, mut at) = (i64::MAX, i64::MAX);
            for (v, n) in g.nodes.iter().enumerate() {
                if n.basin == id && height[v] < low {
                    low = height[v];
                    at = spill[v];
                }
            }
            found.push(BasinWay {
                id: basin.id,
                region: (rx, rz),
                spill: at as f64 / 256.0,
                rim: basin.rim as f64 / 256.0,
                floor: low as f64 / 256.0,
                span: (basin.rim - basin.base) as f64 / 256.0,
            });
        }
    }
    found
}

/// The nodes of a region's flags, counted: land, sea, seeded, in a basin.
pub fn census(nodes: &[MapNode]) -> [usize; 4] {
    let mut c = [0; 4];
    for n in nodes {
        c[0] += !n.is_sea() as usize;
        c[1] += n.is_sea() as usize;
        c[2] += (n.flags & flag::SEED != 0) as usize;
        c[3] += (n.basin > 0) as usize;
    }
    c
}

/// The regions the tests and the comparison with the prototype stand on, every
/// map level for each of three places: one near a coast, one well inland, and the
/// first closed basin among the four level-0 regions around the origin. As
/// `(map level, rx, rz)`, in that order, four levels per place.
pub fn sites<S: Steepness>(b: &mut RegionBuilder<S>) -> Vec<(usize, i64, i64)> {
    let mut places = vec![];
    for (lo, hi) in [(0.03, 0.08), (0.25, 0.40)] {
        places.push(
            b.land()
                .find_place(lo, hi, 16_000.0)
                .expect("a place of that kind"),
        );
    }
    'basin: for (rx, rz) in [(0, 0), (-1, 0), (0, -1), (-1, -1)] {
        for n in &b.region(0, rx, rz).grid.nodes {
            if n.flags & flag::SINK != 0 {
                places.push((n.x, n.z));
                break 'basin;
            }
        }
    }
    let mut out = vec![];
    for (x, z) in places {
        for (level, spacing) in SPACING.iter().enumerate() {
            let r = REGION_NODES as f64 * spacing;
            out.push((level, (x / r).floor() as i64, (z / r).floor() as i64));
        }
    }
    out
}

/// What a square of the world looks like from above, measured on a grid of
/// samples of the land field (#350 part 2, `a_world_of_continents_and_seas`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldShape {
    /// Land samples as a fraction of all.
    pub land: f64,
    /// Median and 95th percentile of the distance from a land sample to the
    /// nearest sea sample, in km.
    pub shore_median_km: f64,
    pub shore_p95_km: f64,
    /// Across of the sea component (4-connected sea samples) that holds the
    /// median sea sample: the side of a square of its area, in km.
    pub sea_median_km: f64,
    /// The same, unweighted: the median over components, tiny ones included.
    pub sea_median_by_count_km: f64,
}

/// Sample `sea(x, z)` (true at sea) at `n x n` places `step` blocks apart from
/// `(x0, z0)` and measure the shape.
pub fn world_shape(
    sea: &mut dyn FnMut(f64, f64) -> bool,
    x0: f64,
    z0: f64,
    n: usize,
    step: f64,
) -> WorldShape {
    let mut s = vec![false; n * n];
    for j in 0..n {
        for i in 0..n {
            s[j * n + i] = sea(x0 + i as f64 * step, z0 + j as f64 * step);
        }
    }
    let km = step / 1000.0;
    let land = s.iter().filter(|&&b| !b).count();
    // Distance to the nearest sea sample by a two-pass chamfer (5 for a side,
    // 7 for a diagonal): within a few percent of the Euclidean one.
    let mut d = vec![i32::MAX / 2; n * n];
    for (q, &b) in s.iter().enumerate() {
        if b {
            d[q] = 0;
        }
    }
    let at = |d: &[i32], i: i64, j: i64| {
        if i < 0 || j < 0 || i >= n as i64 || j >= n as i64 {
            i32::MAX / 2
        } else {
            d[j as usize * n + i as usize]
        }
    };
    for j in 0..n as i64 {
        for i in 0..n as i64 {
            let m = d[j as usize * n + i as usize]
                .min(at(&d, i - 1, j) + 5)
                .min(at(&d, i, j - 1) + 5)
                .min(at(&d, i - 1, j - 1) + 7)
                .min(at(&d, i + 1, j - 1) + 7);
            d[j as usize * n + i as usize] = m;
        }
    }
    for j in (0..n as i64).rev() {
        for i in (0..n as i64).rev() {
            let m = d[j as usize * n + i as usize]
                .min(at(&d, i + 1, j) + 5)
                .min(at(&d, i, j + 1) + 5)
                .min(at(&d, i + 1, j + 1) + 7)
                .min(at(&d, i - 1, j + 1) + 7);
            d[j as usize * n + i as usize] = m;
        }
    }
    let mut dist: Vec<i32> = (0..n * n).filter(|&q| !s[q]).map(|q| d[q]).collect();
    dist.sort_unstable();
    let pick = |p: f64| -> f64 {
        if dist.is_empty() {
            return 0.0;
        }
        dist[((dist.len() - 1) as f64 * p) as usize] as f64 / 5.0 * km
    };
    // 4-connected sea components.
    let mut comp = vec![u32::MAX; n * n];
    let mut sizes: Vec<usize> = vec![];
    for q in 0..n * n {
        if !s[q] || comp[q] != u32::MAX {
            continue;
        }
        let id = sizes.len() as u32;
        let mut stack = vec![q];
        comp[q] = id;
        let mut size = 0;
        while let Some(v) = stack.pop() {
            size += 1;
            let (i, j) = (v % n, v / n);
            for (di, dj) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let (a, b) = (i as i64 + di, j as i64 + dj);
                if a < 0 || b < 0 || a >= n as i64 || b >= n as i64 {
                    continue;
                }
                let w = b as usize * n + a as usize;
                if s[w] && comp[w] == u32::MAX {
                    comp[w] = id;
                    stack.push(w);
                }
            }
        }
        sizes.push(size);
    }
    let across = |size: usize| (size as f64).sqrt() * km;
    let mut by_size = sizes.clone();
    by_size.sort_unstable();
    let total: usize = by_size.iter().sum();
    let (mut run, mut weighted) = (0usize, 0.0);
    for &z in &by_size {
        run += z;
        if run * 2 >= total {
            weighted = across(z);
            break;
        }
    }
    WorldShape {
        land: land as f64 / (n * n) as f64,
        shore_median_km: pick(0.5),
        shore_p95_km: pick(0.95),
        sea_median_km: weighted,
        sea_median_by_count_km: by_size.get(by_size.len() / 2).map_or(0.0, |&z| across(z)),
    }
}

/// The chamfer distance (5 for a side, 7 for a diagonal, so samples x 5) from
/// every sample of an `n x n` grid to the nearest one where `t` holds.
fn chamfer(t: &[bool], n: usize) -> Vec<i32> {
    let big = i32::MAX / 2;
    let mut d: Vec<i32> = t.iter().map(|&b| if b { 0 } else { big }).collect();
    let at = |d: &[i32], i: i64, j: i64| {
        if i < 0 || j < 0 || i >= n as i64 || j >= n as i64 {
            big
        } else {
            d[j as usize * n + i as usize]
        }
    };
    for j in 0..n as i64 {
        for i in 0..n as i64 {
            let q = j as usize * n + i as usize;
            d[q] = d[q]
                .min(at(&d, i - 1, j) + 5)
                .min(at(&d, i, j - 1) + 5)
                .min(at(&d, i - 1, j - 1) + 7)
                .min(at(&d, i + 1, j - 1) + 7);
        }
    }
    for j in (0..n as i64).rev() {
        for i in (0..n as i64).rev() {
            let q = j as usize * n + i as usize;
            d[q] = d[q]
                .min(at(&d, i + 1, j) + 5)
                .min(at(&d, i, j + 1) + 5)
                .min(at(&d, i + 1, j + 1) + 7)
                .min(at(&d, i - 1, j + 1) + 7);
        }
    }
    d
}

/// How the sea lies against the land in a square (`docs/LAND.md` §3.1): what
/// "the sea winds deep into the land" is measured by.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeaShape {
    /// Sea samples as a fraction of all.
    pub sea: f64,
    /// Length of the coast in km for every 1,000 km² of land. A grid's staircase
    /// overstates a smooth line by 4 / pi on average, which is taken out.
    pub coast_km_per_1000: f64,
    /// From a land sample to the nearest sea: median and 95th percentile, km.
    pub land_to_sea_p50: f64,
    pub land_to_sea_p95: f64,
    /// From a sea sample to the nearest land: median, 99th percentile, worst, km.
    pub sea_to_land_p50: f64,
    pub sea_to_land_p99: f64,
    pub sea_to_land_max: f64,
    /// The share of the sea within 10 km of land.
    pub sea_within_10km: f64,
}

/// How smooth the shore is in each window of `window` samples of an `n x n`
/// grid of samples `step` blocks apart round the origin (`sea` true at sea),
/// one window every half window.
///
/// The shore is followed line by line, across and down: where a line of the
/// grid crosses it once inside the window, the crossing is found to a block.
/// A shore drawn as one arc moves from line to line by steps that hardly
/// change (an arc of 30 km radius: 2 blocks of change at lines 250 apart); an
/// inlet, a headland or a notch changes them by tens of blocks. The measure is
/// the middle one of those changes, in blocks, and only a window where at
/// least half the lines give one counts: a shore too broken to follow line by
/// line is not smooth. Returns `(blocks, x, z)`, the window's corner.
pub fn shore_smoothness(
    sea: &(impl Fn(f64, f64) -> bool + Sync),
    n: usize,
    step: f64,
    window: usize,
) -> Vec<(f64, f64, f64)> {
    let at = |v: usize| (v as f64 - n as f64 / 2.0) * step;
    let rows: Vec<Vec<bool>> = std::thread::scope(|s| {
        let hands: Vec<_> = (0..3)
            .map(|t| {
                s.spawn(move || {
                    (t..n)
                        .step_by(3)
                        .map(|j| (0..n).map(|i| sea(at(i), at(j))).collect::<Vec<_>>())
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let parts: Vec<Vec<Vec<bool>>> = hands.into_iter().map(|h| h.join().unwrap()).collect();
        (0..n).map(|j| parts[j % 3][j / 3].clone()).collect()
    });
    // The one crossing of line `l` between `a` and `a + window`, to a block:
    // along a row (`across`) or down a column.
    let crossing = |across: bool, l: usize, a: usize| -> Option<f64> {
        let wet = |k: usize| if across { rows[l][k] } else { rows[k][l] };
        let mut found = None;
        for k in a..a + window - 1 {
            if wet(k) != wet(k + 1) {
                if found.is_some() {
                    return None;
                }
                found = Some(k);
            }
        }
        let k = found?;
        let (mut lo, mut hi, first) = (at(k), at(k + 1), wet(k));
        for _ in 0..8 {
            let mid = 0.5 * (lo + hi);
            let here = if across {
                sea(mid, at(l))
            } else {
                sea(at(l), mid)
            };
            if here == first {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(0.5 * (lo + hi))
    };
    let mut out = Vec::new();
    let mut j0 = 0;
    while j0 + window <= n {
        let mut i0 = 0;
        while i0 + window <= n {
            let mut best: Option<f64> = None;
            for across in [true, false] {
                let (l0, a) = if across { (j0, i0) } else { (i0, j0) };
                let at_line: Vec<Option<f64>> =
                    (l0..l0 + window).map(|l| crossing(across, l, a)).collect();
                let mut changes: Vec<f64> = at_line
                    .windows(3)
                    .filter_map(|w| Some((w[0]? - 2.0 * w[1]? + w[2]?).abs()))
                    .collect();
                if changes.len() * 2 >= window {
                    changes.sort_by(f64::total_cmp);
                    let middle = changes[changes.len() / 2];
                    best = Some(best.map_or(middle, |b: f64| b.min(middle)));
                }
            }
            if let Some(b) = best {
                out.push((b, at(i0), at(j0)));
            }
            i0 += window / 2;
        }
        j0 += window / 2;
    }
    out
}

/// Measure [`SeaShape`] on an `n x n` grid of samples `km` apart, `sea` true at sea.
pub fn sea_shape(sea: &[bool], n: usize, km: f64) -> SeaShape {
    assert_eq!(sea.len(), n * n);
    let ns = sea.iter().filter(|&&b| b).count();
    let nl = n * n - ns;
    let mut edges = 0usize;
    for j in 0..n {
        for i in 0..n {
            let q = j * n + i;
            edges += (i + 1 < n && sea[q] != sea[q + 1]) as usize;
            edges += (j + 1 < n && sea[q] != sea[q + n]) as usize;
        }
    }
    let to_sea = chamfer(sea, n);
    let land: Vec<bool> = sea.iter().map(|b| !b).collect();
    let to_land = chamfer(&land, n);
    let sorted = |of_sea: bool, d: &[i32]| {
        let mut v: Vec<i32> = (0..n * n)
            .filter(|&q| sea[q] == of_sea)
            .map(|q| d[q])
            .collect();
        v.sort_unstable();
        v
    };
    let pick = |v: &[i32], p: f64| {
        if v.is_empty() {
            return 0.0;
        }
        v[((v.len() - 1) as f64 * p) as usize] as f64 / 5.0 * km
    };
    let (dl, ds) = (sorted(false, &to_sea), sorted(true, &to_land));
    let near = ds.iter().filter(|&&d| d as f64 / 5.0 * km <= 10.0).count();
    SeaShape {
        sea: ns as f64 / (n * n) as f64,
        coast_km_per_1000: edges as f64 * km * 0.785 / (nl.max(1) as f64 * km * km) * 1000.0,
        land_to_sea_p50: pick(&dl, 0.5),
        land_to_sea_p95: pick(&dl, 0.95),
        sea_to_land_p50: pick(&ds, 0.5),
        sea_to_land_p99: pick(&ds, 0.99),
        sea_to_land_max: pick(&ds, 1.0),
        sea_within_10km: near as f64 / ns.max(1) as f64,
    }
}

/// Whether land of `height` blocks over the water shows from `distance` blocks
/// away: the rule of `docs/LAND.md` §4.1. Within the sailing distance any land
/// counts.
pub fn shows(height: f64, distance: f64) -> bool {
    use super::provisional::{BOAT_BLOCKS, SIGHT_SLOPE};
    distance <= BOAT_BLOCKS || (height > 0.0 && height >= SIGHT_SLOPE * (distance - BOAT_BLOCKS))
}

/// How much of the sea has land in sight (`docs/LAND.md` §4.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sight {
    /// Sea samples asked.
    pub sea: usize,
    /// Of those, the ones with land in sight by [`shows`].
    pub seen: usize,
    /// The ones with any land within `near` blocks, whatever its height.
    pub near: usize,
}

/// For every sea sample of the middle of an `n x n` grid of samples `spacing`
/// blocks apart (those at least `reach` samples from the edge), whether some land
/// sample within `reach` shows. `height` is the land's height in blocks over the
/// water, and anything under zero is sea.
pub fn sight(height: &[f32], n: usize, spacing: f64, reach: usize, near: f64) -> Sight {
    assert_eq!(height.len(), n * n);
    let mut out = Sight::default();
    let r = reach as i64;
    for j in r..n as i64 - r {
        for i in r..n as i64 - r {
            if height[j as usize * n + i as usize] >= 0.0 {
                continue;
            }
            out.sea += 1;
            let (mut seen, mut close) = (false, false);
            'find: for b in j - r..=j + r {
                for a in i - r..=i + r {
                    let h = height[b as usize * n + a as usize];
                    if h < 0.0 {
                        continue;
                    }
                    let d = (((a - i) * (a - i) + (b - j) * (b - j)) as f64).sqrt() * spacing;
                    close |= d <= near;
                    seen |= shows(f64::from(h), d);
                    if seen && close {
                        break 'find;
                    }
                }
            }
            out.seen += seen as usize;
            out.near += close as usize;
        }
    }
    out
}

/// What it takes to climb a square of the game's columns from its foot to its
/// top (`docs/LAND.md` §6.1): a step to one of the four neighbours is free when
/// it rises a block or less, and costs `rise - 1` blocks otherwise, the blocks a
/// player takes away to make the step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WayUp {
    /// The heights that bound the foot (lowest twentieth) and the ridge (highest
    /// 0.5%), in blocks.
    pub foot: i32,
    pub ridge: i32,
    /// The fewest blocks to take away on a way from the foot to the ridge.
    pub cost: u32,
    /// The same to the highest 0.5% of each strip of `front` columns across x.
    pub fronts: Vec<u32>,
    /// The share of columns steeper than 45 and than 60 degrees.
    pub over_45: f64,
    pub over_60: f64,
}

/// Measure [`WayUp`] on `n x n` columns of whole-block heights, row by row.
pub fn way_up(h: &[i32], n: usize, front: usize) -> WayUp {
    assert_eq!(h.len(), n * n);
    let mut sorted = h.to_vec();
    sorted.sort_unstable();
    let p = |v: &[i32], q: f64| v[((v.len() - 1) as f64 * q) as usize];
    let (foot, ridge) = (p(&sorted, 0.05), p(&sorted, 0.995));
    let mut cost = vec![u32::MAX; n * n];
    let mut heap = BinaryHeap::new();
    for q in 0..n * n {
        if h[q] <= foot {
            cost[q] = 0;
            heap.push(Reverse((0u32, q)));
        }
    }
    while let Some(Reverse((c, q))) = heap.pop() {
        if c > cost[q] {
            continue;
        }
        let (i, j) = (q % n, q / n);
        let mut go = |u: usize| {
            let c2 = c + (h[u] - h[q] - 1).max(0) as u32;
            if c2 < cost[u] {
                cost[u] = c2;
                heap.push(Reverse((c2, u)));
            }
        };
        if i > 0 {
            go(q - 1);
        }
        if i + 1 < n {
            go(q + 1);
        }
        if j > 0 {
            go(q - n);
        }
        if j + 1 < n {
            go(q + n);
        }
    }
    let least = |cols: &mut dyn Iterator<Item = usize>, top: i32| {
        cols.filter(|&q| h[q] >= top)
            .map(|q| cost[q])
            .min()
            .unwrap_or(u32::MAX)
    };
    let mut fronts = vec![];
    let mut a = 0;
    while front > 0 && a + front <= n {
        let strip = || (0..n).flat_map(move |j| (a..a + front).map(move |i| j * n + i));
        let mut hs: Vec<i32> = strip().map(|q| h[q]).collect();
        hs.sort_unstable();
        fronts.push(least(&mut strip(), p(&hs, 0.995)));
        a += front;
    }
    let (mut s45, mut s60) = (0usize, 0usize);
    for j in 1..n - 1 {
        for i in 1..n - 1 {
            let q = j * n + i;
            let (dx, dz) = (
                f64::from(h[q + 1] - h[q - 1]) / 2.0,
                f64::from(h[q + n] - h[q - n]) / 2.0,
            );
            let s2 = dx * dx + dz * dz;
            s45 += (s2 > 1.0) as usize;
            s60 += (s2 > 3.0) as usize;
        }
    }
    let inner = ((n - 2) * (n - 2)).max(1) as f64;
    WayUp {
        foot,
        ridge,
        cost: least(&mut (0..n * n), ridge),
        fronts,
        over_45: s45 as f64 / inner,
        over_60: s60 as f64 / inner,
    }
}
