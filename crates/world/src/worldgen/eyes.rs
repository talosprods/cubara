//! The gate's landscape eyes, as rules (issue #349, decision 1).
//!
//! The exit gate measures four views: a valley floor, a pass, a peak and a
//! flight eye above all of it. They are **found, not written down**: pure
//! functions of the seed that look over the square |x|, |z| <= [`HALF`]
//! around the origin, so they stand in a valley, a pass and on a peak
//! through every terrain block that reshapes the land, where coordinates
//! frozen today would stand in the air or inside rock. Which of rules and
//! coordinates the gate wants is the owner's open question on #349; rules
//! are used until he answers.
//!
//! Integer arithmetic only: nothing here adds a float to the world crate.
//! The one float a caller needs, the eye's height above the feet, is passed
//! in ([`ground_eye`]), because that constant lives in the simulation crate.

use super::WorldGen;

/// Half the side of the square that is looked over, in blocks.
pub const HALF: i32 = 16_384;
/// The distance between samples, in blocks. Chosen, not derived: fine enough
/// that a 2 km pass is 32 samples wide, coarse enough that 513 x 513
/// columns resolve in about a second.
pub const STEP: i32 = 64;
/// Samples along one side: `2 * HALF / STEP + 1`.
pub const SIDE: usize = (2 * HALF / STEP) as usize + 1;
/// The valley floor is looked for within this Chebyshev distance of the
/// peak, in blocks.
pub const VALLEY_REACH: i32 = 4_096;
/// The second peak is at least this far from the peak (Chebyshev, blocks).
pub const SECOND_PEAK_MIN: i32 = 2_048;
/// The flight eye is at least this high, and at least [`FLIGHT_CLEARANCE`]
/// over the highest sample.
pub const FLIGHT_MIN: i32 = 3_000;
/// How far over the highest sample the flight eye stands, in blocks.
pub const FLIGHT_CLEARANCE: i32 = 1_500;
/// The wood eye stands this far over the ground of the wood under it
/// (`docs/BIOMES.md` §11), in blocks...
pub const WOOD_CLEARANCE: i32 = 40;
/// ...within this Chebyshev distance of the origin, where the wood within
/// [`WOOD_SIGHT`] -- as far as its trees are drawn one by one -- is thickest.
pub const WOOD_REACH: i32 = 2_048;
pub const WOOD_SIGHT: i32 = 1_024;

/// A column and the `y` of its surface block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub x: i32,
    pub z: i32,
    pub surface: i32,
}

/// What the rules found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Landscape {
    /// The highest column of the highest sample's cell.
    pub peak: Spot,
    /// The second peak's grid sample (not refined): the far end of the pass.
    pub second_peak: Spot,
    /// The lowest dry column of the cell of the lowest dry sample within
    /// [`VALLEY_REACH`] of the peak.
    pub valley: Spot,
    /// The highest sample on the minimax path between the two peaks.
    pub pass: Spot,
    /// The `y` of the flight eye; it stands over `(0.5, 0.5)`.
    pub flight_y: i32,
}

/// The surface heights of the [`SIDE`] x [`SIDE`] samples, `x` outer, `z`
/// inner: sample `(i, j)` is the column `(-HALF + i * STEP, -HALF + j * STEP)`.
pub fn sample_grid(gen: &WorldGen) -> Vec<i32> {
    let mut grid = Vec::with_capacity(SIDE * SIDE);
    for i in 0..SIDE {
        for j in 0..SIDE {
            let (x, z) = column_of(i, j);
            grid.push(gen.surface_height(x, z));
        }
    }
    grid
}

/// The column of grid sample `(i, j)`.
pub const fn column_of(i: usize, j: usize) -> (i32, i32) {
    (-HALF + i as i32 * STEP, -HALF + j as i32 * STEP)
}

/// Resolves the four eyes of `gen`. A pure function of the seed.
pub fn resolve(gen: &WorldGen) -> Landscape {
    resolve_on(gen, &sample_grid(gen))
}

/// [`resolve`] over a grid already sampled by [`sample_grid`].
pub fn resolve_on(gen: &WorldGen, grid: &[i32]) -> Landscape {
    assert_eq!(grid.len(), SIDE * SIDE, "the grid is SIDE x SIDE");
    let at = |k: usize| spot_of(grid, k);
    let dry = |k: usize| {
        let (x, z) = column_of(k / SIDE, k % SIDE);
        gen.column(x, z).water_top.is_none()
    };

    // The peak: the highest sample (the first of equals, `x` then `z`),
    // refined to the highest column of its cell.
    let top = (0..grid.len()).fold(0, |best, k| if grid[k] > grid[best] { k } else { best });
    let peak = refine(gen, at(top), Pick::Highest, |_, _| true);

    // The valley: the lowest dry sample within reach of the peak.
    let near = |k: usize| {
        let s = at(k);
        (s.x - peak.x).abs().max((s.z - peak.z).abs()) <= VALLEY_REACH
    };
    let low = lowest(grid, |k| near(k) && dry(k))
        .or_else(|| lowest(grid, dry))
        .map_or(at(top), at);
    let valley = refine(gen, low, Pick::Lowest, |x, z| {
        gen.column(x, z).water_top.is_none()
    });

    // The second peak, and the pass between the two.
    let far = |k: usize| {
        let s = at(k);
        (s.x - peak.x).abs().max((s.z - peak.z).abs()) >= SECOND_PEAK_MIN
    };
    let second = local_maxima(grid)
        .into_iter()
        .filter(|&k| far(k))
        .fold(None, |best: Option<usize>, k| match best {
            Some(b) if grid[b] >= grid[k] => Some(b),
            _ => Some(k),
        })
        .or_else(|| {
            (0..grid.len())
                .filter(|&k| far(k))
                .fold(None, |best: Option<usize>, k| match best {
                    Some(b) if grid[b] >= grid[k] => Some(b),
                    _ => Some(k),
                })
        })
        .unwrap_or(top);
    let pass = at(minimax_pass(grid, SIDE, top, second));

    let highest = grid.iter().copied().max().unwrap_or(0);
    Landscape {
        peak,
        second_peak: at(second),
        valley,
        pass,
        flight_y: FLIGHT_MIN.max(highest + FLIGHT_CLEARANCE),
    }
}

/// Where a ground eye stands: over the middle of the column, `eye_height`
/// over the block above its surface (`EYE_HEIGHT` of `cubara_sim::physics`).
pub fn ground_eye(spot: Spot, eye_height: f32) -> [f32; 3] {
    [
        spot.x as f32 + 0.5,
        (spot.surface + 1) as f32 + eye_height,
        spot.z as f32 + 0.5,
    ]
}

/// **The wood eye** (`docs/BIOMES.md` §11): over a forest that fills the view, and so
/// where a wood costs a frame the most. The first of equals, `x` then `z`; `None` in a
/// world without woods.
pub fn wood_eye(gen: &WorldGen) -> Option<[f32; 3]> {
    gen.wood()?;
    let side = (2 * (WOOD_REACH + WOOD_SIGHT) / STEP) as usize + 1;
    let at = |i: usize| i as i32 * STEP - WOOD_REACH - WOOD_SIGHT;
    let wooded: Vec<bool> = (0..side * side)
        .map(|k| gen.is_wooded(at(k / side), at(k % side)))
        .collect();
    let sight = (WOOD_SIGHT / STEP) as usize;
    let mut best: Option<(usize, i32, i32)> = None;
    for i in sight..side - sight {
        for j in sight..side - sight {
            let row = |a: usize| &wooded[a * side + j - sight..=a * side + j + sight];
            let count = (i - sight..=i + sight)
                .map(|a| row(a).iter().filter(|&&w| w).count())
                .sum();
            if wooded[i * side + j] && best.is_none_or(|(most, ..)| count > most) {
                best = Some((count, at(i), at(j)));
            }
        }
    }
    let (_, x, z) = best?;
    let y = gen.surface_height(x, z) + 1 + WOOD_CLEARANCE;
    Some([x as f32 + 0.5, y as f32, z as f32 + 0.5])
}

/// The flight eye of a resolved landscape.
pub fn flight_eye(l: &Landscape) -> [f32; 3] {
    [0.5, l.flight_y as f32, 0.5]
}

fn spot_of(grid: &[i32], k: usize) -> Spot {
    let (x, z) = column_of(k / SIDE, k % SIDE);
    Spot {
        x,
        z,
        surface: grid[k],
    }
}

/// The lowest sample `ok` allows, the first of equals.
fn lowest(grid: &[i32], ok: impl Fn(usize) -> bool) -> Option<usize> {
    (0..grid.len())
        .filter(|&k| ok(k))
        .fold(None, |best: Option<usize>, k| match best {
            Some(b) if grid[b] <= grid[k] => Some(b),
            _ => Some(k),
        })
}

#[derive(Clone, Copy)]
enum Pick {
    Highest,
    Lowest,
}

/// The highest or lowest column that `ok` allows in the [`STEP`] x [`STEP`]
/// cell whose corner is `from`; the first of equals (`x`, then `z`). The
/// sample itself is in its cell, so the result is never worse than `from`
/// when `ok` allows it.
fn refine(gen: &WorldGen, from: Spot, pick: Pick, ok: impl Fn(i32, i32) -> bool) -> Spot {
    let mut best = from;
    let mut found = ok(from.x, from.z);
    for x in from.x..from.x + STEP {
        for z in from.z..from.z + STEP {
            if !ok(x, z) {
                continue;
            }
            let surface = gen.surface_height(x, z);
            let better = !found
                || match pick {
                    Pick::Highest => surface > best.surface,
                    Pick::Lowest => surface < best.surface,
                };
            if better {
                best = Spot { x, z, surface };
                found = true;
            }
        }
    }
    best
}

/// The samples no 8-neighbour beats. Equal heights are ordered by index, so a
/// plateau has one maximum: its first sample.
pub fn local_maxima(grid: &[i32]) -> Vec<usize> {
    let mut out = Vec::new();
    for k in 0..grid.len() {
        if neighbours(k, SIDE).all(|n| grid[k] > grid[n] || (grid[k] == grid[n] && k < n)) {
            out.push(k);
        }
    }
    out
}

/// The 8-neighbours of sample `k` in a grid `side` wide, in index order.
fn neighbours(k: usize, side: usize) -> impl Iterator<Item = usize> {
    let (i, j) = ((k / side) as i32, (k % side) as i32);
    let side = side as i32;
    (-1..=1)
        .flat_map(move |di| (-1..=1).map(move |dj| (di, dj)))
        .filter(|&d| d != (0, 0))
        .filter_map(move |(di, dj)| {
            let (a, b) = (i + di, j + dj);
            (a >= 0 && b >= 0 && a < side && b < side).then_some((a * side + b) as usize)
        })
}

/// The pass between samples `from` and `to` of a `side` x `side` grid: the
/// highest sample on the path whose highest sample is lowest (a minimax
/// path, 8-connected; the two ends are not counted, they are the peaks).
///
/// Dijkstra with the cost of a path being its highest sample so far; the
/// queue is ordered by `(cost, index)` and a sample keeps the first
/// predecessor that reached it at its lowest cost, so the answer is the same
/// on every machine. Between two neighbours with nothing between them the
/// pass is the lower of the two.
pub fn minimax_pass(grid: &[i32], side: usize, from: usize, to: usize) -> usize {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    if from == to {
        return from;
    }
    let mut cost = vec![i32::MAX; grid.len()];
    let mut before = vec![usize::MAX; grid.len()];
    let mut queue = BinaryHeap::new();
    cost[from] = i32::MIN;
    queue.push(Reverse((i32::MIN, from)));
    while let Some(Reverse((c, k))) = queue.pop() {
        if c > cost[k] {
            continue;
        }
        if k == to {
            break;
        }
        for n in neighbours(k, side) {
            // Reaching the far peak costs nothing more than getting beside it.
            let step = if n == to { c } else { c.max(grid[n]) };
            if step < cost[n] {
                cost[n] = step;
                before[n] = k;
                queue.push(Reverse((step, n)));
            }
        }
    }
    // Walk back; the pass is the highest interior sample, the first of equals
    // seen from the `from` end.
    let mut path = vec![];
    let mut k = before[to];
    while k != usize::MAX && k != from {
        path.push(k);
        k = before[k];
    }
    path.reverse();
    path.iter()
        .copied()
        .fold(None, |best: Option<usize>, k| match best {
            Some(b) if grid[b] >= grid[k] => Some(b),
            _ => Some(k),
        })
        .unwrap_or(if grid[from] <= grid[to] { from } else { to })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The world's default seed (`World::new`).
    const SEED: u64 = crate::DEFAULT_SEED;

    /// A grid from rows of heights.
    fn rows(r: &[&[i32]]) -> (Vec<i32>, usize) {
        (
            r.iter().flat_map(|row| row.iter().copied()).collect(),
            r.len(),
        )
    }

    /// A 5 x 5 grid with a wall of 7s down its middle column, a peak of 9 at
    /// each end of the diagonal, and gaps in the wall of the heights given
    /// for rows 1 and 3 (row 2's gap is 5).
    fn walled(gap1: i32, gap3: i32) -> (Vec<i32>, usize) {
        let wall = |gap: i32| [1, 1, gap, 1, 1];
        let r = [
            [9, 1, 7, 1, 1],
            wall(gap1),
            wall(5),
            wall(gap3),
            [1, 1, 7, 1, 8],
        ];
        let view: Vec<&[i32]> = r.iter().map(|x| &x[..]).collect();
        rows(&view)
    }

    #[test]
    fn the_pass_is_the_lowest_gap_in_the_wall_between_two_peaks() {
        // Gaps of 7 (no gap), 5 and 7: the one of 5, row 2, column 2.
        let (g, n) = walled(7, 7);
        assert_eq!(minimax_pass(&g, n, 0, 24), 12, "the 5");
        // A gap of 4 in row 1 beats it.
        let (g, n) = walled(4, 7);
        assert_eq!(minimax_pass(&g, n, 0, 24), 7, "the 4");
        // And one of 3 in row 3 beats that.
        let (g, n) = walled(4, 3);
        assert_eq!(minimax_pass(&g, n, 0, 24), 17, "the 3");
    }

    #[test]
    fn a_pass_between_neighbours_is_the_lower_of_the_two() {
        let (g, n) = rows(&[&[9, 8], &[1, 1]]);
        assert_eq!(minimax_pass(&g, n, 0, 1), 1);
    }

    #[test]
    fn equal_passes_are_broken_by_index() {
        // Gaps of 4 in rows 1 and 3, and 5 between: the first by index wins.
        let (g, n) = walled(4, 4);
        assert_eq!(minimax_pass(&g, n, 0, 24), 7);
    }

    #[test]
    fn a_path_may_run_diagonally() {
        // Ringed by 7s, the 3 in the middle joins the peaks only on the
        // diagonal; a path along the sides would have to cross a 7.
        let (g, n) = rows(&[&[9, 7, 7], &[7, 3, 7], &[7, 7, 8]]);
        assert_eq!(minimax_pass(&g, n, 0, 8), 4);
    }

    #[test]
    fn a_plateau_has_one_local_maximum() {
        // 3 x 3 grids are not SIDE wide, so ask the neighbour rule directly.
        let g = [5, 5, 1, 5, 5, 1, 1, 1, 1];
        let maxima: Vec<usize> = (0..g.len())
            .filter(|&k| neighbours(k, 3).all(|n| g[k] > g[n] || (g[k] == g[n] && k < n)))
            .collect();
        assert_eq!(maxima, vec![0]);
    }

    /// The tests below look at today's terrain, each over the same grid.
    fn world() -> (WorldGen, Vec<i32>, Landscape) {
        let gen = WorldGen::new(SEED);
        let grid = sample_grid(&gen);
        let l = resolve_on(&gen, &grid);
        (gen, grid, l)
    }

    #[test]
    fn the_peak_is_the_highest_column_of_the_highest_samples_cell() {
        let (gen, grid, l) = world();
        let highest = *grid.iter().max().unwrap();
        // Brute force over all 513 x 513 samples.
        assert!(l.peak.surface >= highest);
        assert!(grid.iter().all(|&h| h <= l.peak.surface));
        // And over the 64 x 64 columns of the cell it was found in: the
        // first highest sample's corner is in the cell.
        let k = grid.iter().position(|&h| h == highest).unwrap();
        let (x0, z0) = column_of(k / SIDE, k % SIDE);
        let mut best = i32::MIN;
        for x in x0..x0 + STEP {
            for z in z0..z0 + STEP {
                best = best.max(gen.surface_height(x, z));
            }
        }
        assert_eq!(l.peak.surface, best);
        assert_eq!(gen.surface_height(l.peak.x, l.peak.z), best);
    }

    #[test]
    fn the_valley_floor_is_dry_near_the_peak_and_lower_than_every_dry_sample_there() {
        let (gen, grid, l) = world();
        assert!(WorldGen::sea_water_top(l.valley.surface).is_none(), "dry");
        assert!((l.valley.x - l.peak.x).abs() <= VALLEY_REACH + STEP);
        assert!((l.valley.z - l.peak.z).abs() <= VALLEY_REACH + STEP);
        for (k, &h) in grid.iter().enumerate() {
            let (x, z) = column_of(k / SIDE, k % SIDE);
            let near = (x - l.peak.x).abs() <= VALLEY_REACH && (z - l.peak.z).abs() <= VALLEY_REACH;
            if near && WorldGen::sea_water_top(h).is_none() {
                assert!(l.valley.surface <= h, "{h} at ({x}, {z})");
            }
        }
        assert_eq!(gen.surface_height(l.valley.x, l.valley.z), l.valley.surface);
    }

    #[test]
    fn valley_floor_is_lower_than_the_pass_and_the_pass_than_the_peak() {
        let (_, _, l) = world();
        assert!(l.valley.surface < l.pass.surface, "{l:?}");
        assert!(l.pass.surface < l.peak.surface, "{l:?}");
    }

    #[test]
    fn the_pass_lies_on_a_path_between_the_two_peaks_and_none_goes_lower() {
        let (_, grid, l) = world();
        let index =
            |s: Spot| (((s.x + HALF) / STEP) as usize) * SIDE + ((s.z + HALF) / STEP) as usize;
        let top = grid
            .iter()
            .enumerate()
            .fold(0, |b, (k, &h)| if h > grid[b] { k } else { b });
        let (second, pass) = (index(l.second_peak), index(l.pass));
        assert_eq!(grid[pass], l.pass.surface);
        assert!(
            (l.second_peak.x - l.peak.x)
                .abs()
                .max((l.second_peak.z - l.peak.z).abs())
                >= SECOND_PEAK_MIN
        );
        // Flood from the peak over samples no higher than the pass: the
        // second peak is reached (a path exists whose highest sample is the
        // pass)...
        let reach = |limit: i32| {
            let mut seen = vec![false; grid.len()];
            let mut stack = vec![top];
            seen[top] = true;
            while let Some(k) = stack.pop() {
                for n in neighbours(k, SIDE) {
                    if !seen[n] && (n == second || grid[n] <= limit) {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
            seen[second]
        };
        assert!(reach(l.pass.surface), "a path through the pass exists");
        // ...and not over anything lower: the pass is the lowest bottleneck.
        assert!(!reach(l.pass.surface - 1), "no lower path");
    }

    #[test]
    fn the_flight_eye_clears_everything() {
        let (_, grid, l) = world();
        assert!(l.flight_y >= FLIGHT_MIN);
        assert!(l.flight_y >= *grid.iter().max().unwrap() + FLIGHT_CLEARANCE);
        assert_eq!(flight_eye(&l)[0], 0.5);
    }

    #[test]
    fn resolving_twice_gives_identical_points() {
        let gen = WorldGen::new(SEED);
        assert_eq!(resolve(&gen), resolve(&gen));
    }

    #[test]
    fn another_seed_finds_other_eyes() {
        let a = resolve(&WorldGen::new(SEED));
        let b = resolve(&WorldGen::new(SEED ^ 1));
        assert_ne!(a, b);
    }

    #[test]
    fn a_ground_eye_stands_over_the_middle_of_its_column() {
        let s = Spot {
            x: -3,
            z: 7,
            surface: 40,
        };
        assert_eq!(ground_eye(s, 1.5), [-2.5, 42.5, 7.5]);
    }
}
