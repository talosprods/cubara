//! The four tests of `docs/BIOMES.md` §15, step 1, but for the drawn one.

use super::wood::{Wood, SQUARE};
use super::*;
use crate::far::{generate_with, PatchKey, WithTrees, PATCH_QUADS, TOPS_SIDE};
use crate::World;
use cubara_voxel::{ChunkCoord, Crown};

fn forest() -> Wood {
    Wood {
        share: 650,
        height: (5, 7),
        crown: Crown {
            radius: 3,
            bare: Some(50),
        },
    }
}

fn blocks() -> TerrainBlocks {
    let mut blocks = super::tests::tree_blocks();
    if let Some(oak) = blocks.oak.as_mut() {
        (oak.height, oak.canopy_radius) = ((5, 7), 3);
    }
    blocks
}

fn wood() -> World {
    World::new().in_a_wood(forest())
}

/// The trees of a stretch of land round the start, as the squares say.
fn trees(gen: &WorldGen, squares: i32) -> Vec<PlacedTree> {
    (-squares..squares)
        .flat_map(|j| (-squares..squares).map(move |i| [i, j]))
        .filter_map(|square| gen.tree_in_square(square))
        .collect()
}

/// **One tree, whoever asks**: the chunk it stands in and those beside it, one block
/// alone, the levels 1 to 3 and a far patch. No crown ends at a chunk's edge.
#[test]
fn one_tree_from_every_question() {
    let world = wood();
    let (gen, blocks) = (world.generator(), blocks());
    let oak = blocks.oak.expect("an oak");
    let all = trees(gen, 12);
    assert!(all.len() > 100, "{} trees: a forest", all.len());
    let mut chunks = std::collections::HashMap::new();
    let (mut over_an_edge, mut blocks_seen) = (0, 0);
    for t in &all {
        let (_, [r, high, _]) = cubara_voxel::tree_bounds(t.height, t.crown);
        for (dx, dz) in (-r..=r).flat_map(|dx| (-r..=r).map(move |dz| (dx, dz))) {
            for dy in 0..=high {
                let part = cubara_voxel::tree_part_at(dx.abs(), dz.abs(), dy, t.height, t.crown);
                let [x, y, z] = [t.x + dx, t.base + dy, t.z + dz];
                if part.is_none() || y <= gen.surface_height(x, z) {
                    continue;
                }
                let coord = ChunkCoord::from_block(x, y, z);
                let chunk = chunks
                    .entry(coord)
                    .or_insert_with(|| world.chunk_at(coord, blocks).expect("a tree is in it"));
                let l = [x, y, z].map(|v| v.rem_euclid(16) as usize);
                let there = chunk.get(l[0], l[1], l[2]);
                assert!(
                    there == oak.log || there == oak.leaves,
                    "{t:?} at {x} {y} {z}"
                );
                over_an_edge += i32::from(coord.x != t.x.div_euclid(16));
                blocks_seen += 1;
                // (Alone it costs a hundred times as much: some of them.)
                if blocks_seen % 101 == 0 {
                    assert_eq!(gen.block_at(x, y, z, blocks), Some(there), "alone");
                }
            }
        }
    }
    assert!(
        over_an_edge > 500,
        "{over_an_edge} blocks over a chunk's edge"
    );
    // The coarse levels: the same trunks and heights, and of all the nodes of a column
    // one draws a tree, the one with the ground under it. From level 2 on as boxes.
    let snapshot = world.snapshot();
    for level in 1..=2 {
        let w = 16 << level;
        let ground = (0..w * w).map(|k| gen.surface_height(k % w, k / w));
        let (lo, hi) = ground.fold((i32::MAX, i32::MIN), |(lo, hi), y| (lo.min(y), hi.max(y)));
        let mut theirs = Vec::new();
        for y in lo.div_euclid(w)..=hi.div_euclid(w) {
            let node = crate::node::NodeKey::new(level, [0, y, 0]);
            for t in crate::mesh::node_trees(&snapshot, node, blocks, None, None) {
                let trunk = [t.site.x, t.site.z];
                assert_eq!(t.boxes, level == 2 && gen.stands_in_a_wood(trunk));
                theirs.push((t.site.x, t.site.z, t.site.height));
            }
        }
        let inside = |t: &&PlacedTree| (0..w).contains(&t.x) && (0..w).contains(&t.z);
        let mut ours: Vec<_> = all
            .iter()
            .filter(inside)
            .map(|t| (t.x, t.z, t.height))
            .collect();
        theirs.sort_unstable();
        ours.sort_unstable();
        assert_eq!(theirs, ours, "level {level}");
        assert!(!ours.is_empty());
    }
}

/// **A wood stands as high as its trees**: a cell of level 3 and a far quad of 8 to the
/// block, a quad of 16 at the mean of its trees; and no tree of it is listed there too.
#[test]
fn a_wood_stands_as_high_as_its_trees() {
    let world = wood();
    let (gen, blocks) = (world.generator(), blocks());
    let (mut standing, mut bare) = (0, 0);
    for level in [3, 4] {
        let key = PatchKey::new(level, 0, 0);
        let with = WithTrees {
            blocks,
            up_to_level: 6,
        };
        let patch = generate_with(gen, key, Some(with));
        let (q, [ox, oz]) = (key.quad() as i32, key.origin().map(|v| v as i32));
        for (i, j) in (0..PATCH_QUADS * PATCH_QUADS).map(|k| (k % PATCH_QUADS, k / PATCH_QUADS)) {
            let (x0, z0) = (ox + i as i32 * q, oz + j as i32 * q);
            let n = q / SQUARE;
            let held: Vec<_> = (0..n * n)
                .map(|k| [x0 / SQUARE + k % n, z0 / SQUARE + k / n])
                .filter(|&s| gen.in_a_wood(s))
                .filter_map(|s| gen.tree_in_square(s))
                .collect();
            let ground = gen.cell_top_sampled(x0, z0, q, if q == 8 { 8 } else { 4 });
            let want = if held.len() as i32 >= n {
                let sum: i32 = held.iter().map(|t| t.base + t.height).sum();
                let mean = (f64::from(sum) / held.len() as f64).round_ties_even() as i32;
                standing += 1;
                mean.max(ground + 1)
            } else {
                bare += 1;
                ground
            };
            let at = (j + 1) * TOPS_SIDE + i + 1;
            assert_eq!(patch.tops[at], want + 1, "quads of {q}: ({i}, {j})");
            if q == 8 {
                assert_eq!(
                    world.cell_ground(x0, z0, 8).top,
                    want,
                    "level 3 at {x0} {z0}"
                );
            }
            let listed = patch
                .trees
                .iter()
                .any(|t| (x0..x0 + q).contains(&t.x) && (z0..z0 + q).contains(&t.z));
            assert!(
                !(listed && held.len() as i32 >= n),
                "drawn twice at {x0} {z0}"
            );
        }
    }
    assert!(
        standing > 400 && bare > 100,
        "{standing} stand, {bare} do not"
    );
}

/// **Far away a wood costs what its hill costs**: quads of 32 and wider have no tree of
/// their own, and at most 1.1 times the faces.
#[test]
fn a_far_wood_costs_what_its_hill_costs() {
    let (world, blocks) = (wood(), blocks());
    let bare = World::new();
    for level in 5..=8 {
        let key = PatchKey::new(level, 0, 0);
        let with = Some(WithTrees {
            blocks,
            up_to_level: 6,
        });
        let ours = generate_with(world.generator(), key, with);
        let hill = generate_with(bare.generator(), key, with);
        let (n, was) = (ours.faces.len(), hill.faces.len());
        println!("quads of {}: {n} faces, {was} without", key.quad());
        assert!(
            n * 10 <= was * 11,
            "quads of {}: {n} against {was}",
            key.quad()
        );
        // The few trees outside the woods are listed, and none of those that a quad
        // already stands up for.
        let [ox, oz] = key.origin();
        let along = |v: i32, o: i64| (i64::from(v) - o).div_euclid(key.quad()) as usize + 1;
        for t in &ours.trees {
            let quad = along(t.z, oz) * TOPS_SIDE + along(t.x, ox);
            assert!(ours.stands[quad].is_none(), "{t:?} is drawn twice");
        }
        let squares = (key.size() / i64::from(SQUARE)).pow(2) as usize;
        assert!(
            ours.trees.len() * 20 < squares,
            "{} trees one by one on {squares} squares",
            ours.trees.len()
        );
    }
}

/// How thickly the forest stands: 45% of the ground under leaves is what §8.1 asks.
#[test]
fn a_forest_covers_about_half_of_the_ground() {
    let world = wood();
    let gen = world.generator();
    let n = 64;
    let mut under = vec![false; (2 * n * SQUARE * 2 * n * SQUARE) as usize];
    let count = trees(gen, n).iter().fold(0, |count, t| {
        for (dx, dz) in (-3i32..=3).flat_map(|dx| (-3i32..=3).map(move |dz| (dx, dz))) {
            let (x, z) = (t.x + dx + n * SQUARE, t.z + dz + n * SQUARE);
            let side = 2 * n * SQUARE;
            if dx.abs() + dz.abs() <= 4 && (0..side).contains(&x) && (0..side).contains(&z) {
                under[(z * side + x) as usize] = true;
            }
        }
        count + 1
    });
    let share = under.iter().filter(|&&u| u).count() as f64 / under.len() as f64;
    println!("{count} trees, {:.1}% under leaves", share * 100.0);
    assert!(
        (0.3..0.6).contains(&share),
        "{share:.3} of the ground under leaves"
    );
}
