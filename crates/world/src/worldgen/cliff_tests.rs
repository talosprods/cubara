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
