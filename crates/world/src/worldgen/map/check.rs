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
/// samples of the land field (#350 part 2, `the_world_is_continents_and_seas`).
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
