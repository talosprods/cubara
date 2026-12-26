//! A cliff's edge keeps its rock from afar: a riser of coarse cells that is deeper
//! than the cell's own columns wears what level 0 shows at those rows, not the
//! turf of the meadow behind it.

use super::{Column, NodeGround, TerrainBlocks, WorldGen};
use crate::node::NodeKey;
use cubara_voxel::BlockId;

/// The rows under the cells that hold their column's top that are a side face
/// towards `x + toward` in the node over `height`, and how many of them are turf.
fn riser_rows(level: u32, height: &dyn Fn(i32) -> i32, toward: i32) -> (usize, usize) {
    let blocks = super::tests::test_blocks();
    let gen = WorldGen::new(super::tests::DEFAULT_TEST_SEED);
    let node = NodeKey::new(level, [0, 0, 0]);
    let (w, v) = (node.extent_chunks(), node.cell_height_blocks());
    let ground = NodeGround::over([0, 0], w, |i, _| Column::whole(height(i)), |_, _, _| None);
    let chunk = gen.generate_aniso_over([0, 0, 0], w, v, blocks, &ground);
    let (mut rows, mut turf) = (0, 0);
    for k in 1..15 {
        for i in 0..16i32 {
            let top = ground.cell_top(i * w, k * w, w);
            let beside = ground.cell_top((i + toward) * w, k * w, w);
            for j in 0..16 * w / v {
                let y = j * v;
                // Not the cell that holds the top, and part of it shows.
                if y + v > top || y + v - 1 <= beside {
                    continue;
                }
                let block = chunk.get(i as usize, j as usize, k as usize);
                if block == BlockId::AIR {
                    continue;
                }
                rows += 1;
                turf += usize::from(block == blocks.grass);
            }
        }
    }
    (rows, turf)
}

/// Level 0 shows turf in the first row of a cliff and soil and rock under it. So no
/// riser under a coarse cell's top is turf, wherever in a cell the cliff stands.
#[test]
fn a_cliffs_edge_keeps_its_rock_from_afar() {
    const LOW: i32 = 3;
    let mut failures = Vec::new();
    let mut held = 0;
    for level in [1, 2, 3] {
        let w = NodeKey::new(level, [0, 0, 0]).extent_chunks();
        let high = 16 * w - 6;
        // At the node's near edge, inside it, and across its far edge.
        for edge in (-w..w).chain(6 * w..7 * w).chain(15 * w..17 * w) {
            for toward in [1, -1] {
                let height = |i: i32| {
                    if (i < edge) == (toward == 1) {
                        high
                    } else {
                        LOW
                    }
                };
                let (rows, turf) = riser_rows(level, &height, toward);
                held += rows;
                if turf > 0 {
                    failures.push(format!(
                        "level {level}, edge {edge}, facing {toward}: {turf} of {rows}"
                    ));
                }
            }
        }
    }
    assert!(held > 1000, "only {held} rows of riser");
    assert!(
        failures.is_empty(),
        "turf down a cliff:\n  {}",
        failures.join("\n  ")
    );
}

/// On an even slope of one block a column, level 0's every side is turf, and so is
/// every riser from afar: no brown bands (issue #423).
#[test]
fn an_even_slope_stays_green_from_afar() {
    for level in [1, 2, 3] {
        let w = NodeKey::new(level, [0, 0, 0]).extent_chunks();
        for toward in [1, -1] {
            let height = |i: i32| 8 * w - toward * (i - 8 * w);
            let (rows, turf) = riser_rows(level, &height, toward);
            assert!(rows > 0, "no riser at level {level}");
            assert_eq!(turf, rows, "level {level}, facing {toward}");
        }
    }
}

/// The share of turf in the walls the far quads of `q` blocks draw down the
/// ground `height`, taller than they are wide (`deep`) or not, with the drop.
fn far_walls(q: i32, height: &dyn Fn(i32) -> i32, deep: bool) -> Vec<(i32, f32)> {
    let gen = WorldGen::new(super::tests::DEFAULT_TEST_SEED);
    let source = |x: i32, _: i32| Column::whole(height(x));
    let faces = |i: i32| gen.ground_faces_over(&source, i * q, 0, q, 4);
    let top = |i: i32| {
        let sum: i32 = (i * q..(i + 1) * q).map(height).sum();
        (sum as f32 / q as f32).round() as i32
    };
    let mut walls = Vec::new();
    for i in -3..4 {
        // Towards +x, the first of the ground's directions.
        let drop = top(i) - top(i + 1);
        if drop <= 0 || (drop > q) != deep {
            continue;
        }
        let below = faces(i + 1);
        let risers = crate::far::wall_risers(&faces(i), deep.then_some(&below), 0, drop, q);
        let turf = match risers {
            Some(risers) => risers[0] / risers.iter().sum::<f32>(),
            None => 1.0,
        };
        walls.push((drop, turf));
    }
    walls
}

/// A far patch's wall down a cliff has no more turf in it than one column that
/// tall shows, wherever in its quads the cliff stands; on an even slope it is
/// all turf still.
#[test]
fn a_far_wall_down_a_cliff_is_rock() {
    let mut held = 0;
    for q in [2, 4, 8, 16] {
        for edge in -q..2 * q {
            let height = |x: i32| if x < edge { 60 } else { 12 };
            for (drop, turf) in far_walls(q, &height, true) {
                held += 1;
                // Where every column is sampled, the cliff itself is among
                // them: one row of turf in its 48.
                let rows = if q <= 4 { 48 } else { drop };
                assert!(
                    turf <= 1.0 / rows as f32 + 1e-6,
                    "q {q}, edge {edge}: {turf} of the {drop} rows are turf"
                );
            }
        }
        let slope = far_walls(q, &|x| 100 - x, false);
        assert!(!slope.is_empty(), "no wall on the slope at q {q}");
        for (drop, turf) in slope {
            assert_eq!(turf, 1.0, "q {q}: a wall of {drop} on the even slope");
        }
    }
    assert!(held > 30, "only {held} walls down the cliff");
}
