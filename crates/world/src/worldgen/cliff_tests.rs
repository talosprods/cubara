//! A cliff's edge keeps its rock from afar: a riser of coarse cells that is deeper
//! than the cell's own columns wears what level 0 shows at those rows, not the
//! turf of the meadow behind it.

use super::{Column, NodeGround, WorldGen};
use crate::node::NodeKey;
use cubara_voxel::BlockId;

/// The rows up to `cut`, under the cells that hold their column's top, that are a
/// side face towards `x + toward` in the node over `height`, and how many of them
/// are turf.
fn riser_rows(
    level: u32,
    height: &dyn Fn(i32, i32) -> i32,
    toward: i32,
    cut: i32,
    only: Option<i32>,
) -> (usize, usize) {
    let blocks = super::tests::test_blocks();
    let gen = WorldGen::new(super::tests::DEFAULT_TEST_SEED);
    let node = NodeKey::new(level, [0, 0, 0]);
    let (w, v) = (node.extent_chunks(), node.cell_height_blocks());
    let ground = NodeGround::over(
        [0, 0],
        w,
        |i, k| Column::whole(height(i, k)),
        |_, _, _| None,
    );
    let chunk = gen.generate_aniso_over([0, 0, 0], w, v, blocks, &ground);
    let (mut rows, mut turf) = (0, 0);
    for k in 1..15 {
        for i in (0..16i32).filter(|&i| only.is_none_or(|only| i == only)) {
            let top = ground.cell_top(i * w, k * w, w);
            let beside = ground.cell_top((i + toward) * w, k * w, w);
            for j in 0..16 * w / v {
                let y = j * v;
                // Not the cell that holds the top, and part of it shows.
                if y + v > top || y + v - 1 <= beside || y + v - 1 > cut {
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
/// riser of a meadow's lip is turf further down than half a cell's width, wherever
/// in a cell the cliff stands: every place within one inside the node, and at both
/// of the node's edges. The meadow has steps of a block, which is what its own
/// columns show: turf.
fn a_cliff_at(level: u32) {
    const LOW: i32 = 3;
    let w = NodeKey::new(level, [0, 0, 0]).extent_chunks();
    // High enough for rows under the top cell, low enough to be quick to make.
    let high = 3 * w + 8;
    let mut failures = Vec::new();
    let mut held = 0;
    for edge in (6 * w..7 * w).chain([w / 2, 15 * w + 1, 16 * w, 16 * w + w / 2]) {
        for toward in [1, -1] {
            let height = |i: i32, k: i32| {
                if (i < edge) == (toward == 1) {
                    high - i32::from((i + k).rem_euclid(3) == 0)
                } else {
                    LOW
                }
            };
            let (rows, turf) = riser_rows(level, &height, toward, high - 1 - w / 2, None);
            held += rows;
            if turf > 0 {
                failures.push(format!("edge {edge}, facing {toward}: {turf} of {rows}"));
            }
        }
    }
    assert!(held > 100, "only {held} rows of riser");
    assert!(
        failures.is_empty(),
        "turf down a cliff at level {level}:\n  {}",
        failures.join("\n  ")
    );
}

#[test]
fn a_cliffs_edge_keeps_its_rock_at_level_1() {
    a_cliff_at(1);
}

#[test]
fn a_cliffs_edge_keeps_its_rock_at_level_2() {
    a_cliff_at(2);
}

#[test]
fn a_cliffs_edge_keeps_its_rock_at_level_3() {
    a_cliff_at(3);
}

/// On an even slope of one block a column, level 0's every side is turf, and so is
/// every riser from afar: no brown bands (issue #423).
#[test]
fn an_even_slope_stays_green_from_afar() {
    for level in [1, 2, 3] {
        let w = NodeKey::new(level, [0, 0, 0]).extent_chunks();
        for toward in [1, -1] {
            let height = |i: i32, _| 9 * w - toward * (i - 8 * w);
            let (rows, turf) = riser_rows(level, &height, toward, i32::MAX, None);
            assert!(rows > 0, "no riser at level {level}");
            assert_eq!(turf, rows, "level {level}, facing {toward}");
        }
    }
}

/// A meadow that breaks into a slope of three blocks a column shows turf far under
/// its lip at level 0, a row in three: the meadow's own cell, the one before the
/// slope's, keeps some of it too, far under its own columns' sides.
#[test]
fn a_meadow_breaking_into_a_slope_keeps_some_green() {
    for level in [2, 3] {
        let w = NodeKey::new(level, [0, 0, 0]).extent_chunks();
        let high = 3 * w + 8;
        let (mut rows, mut turf) = (0, 0);
        for edge in 6 * w..7 * w {
            let height = |i: i32, k: i32| {
                let step = i32::from((i + k).rem_euclid(3) == 0);
                (high - 3 * (i - edge).max(0) - step).max(3)
            };
            let (more, green) = riser_rows(level, &height, 1, high - 1 - w / 2, Some(5));
            rows += more;
            turf += green;
        }
        assert!(
            turf > 0 && turf < rows,
            "level {level}: {turf} of {rows} rows are turf"
        );
    }
}
