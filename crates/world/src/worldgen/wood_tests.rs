//! The four tests of `docs/BIOMES.md` §15, step 1, but for the drawn one.

use super::climate::Climate;
use super::flats::FLAT;
use super::soak::WHOLE;
use super::wood::{Wood, SQUARE};
use super::*;
use crate::far::{generate_with, PatchKey, WithTrees, PATCH_QUADS, TOPS_SIDE};
use crate::World;
use cubara_voxel::{BiomeRegistry, BlockRegistry, ChunkCoord};

/// The giant forest the game ships, with its crowns.
pub(super) fn forest() -> Wood {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let registry = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let structures =
        StructureRegistry::load(&assets.join("structures")).expect("assets/structures");
    let biomes =
        BiomeRegistry::load(&assets.join("biomes"), &registry, &structures).expect("assets/biomes");
    Wood::giant_forest(&registry, &biomes, &structures.in_a_wood()).expect("a giant forest of oaks")
}

fn blocks() -> TerrainBlocks {
    let mut blocks = super::tests::tree_blocks();
    if let Some(oak) = blocks.oak.as_mut() {
        let crowns = forest().crowns;
        (oak.height, oak.canopy_radius, _) = crowns.bounds_of(0);
    }
    blocks
}

fn wood() -> World {
    World::new().with_wood(forest())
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
    let (gen, blocks) = (world.worldgen(), blocks());
    let oak = blocks.oak.expect("an oak");
    let all = trees(gen, 12);
    assert!(all.len() > 100, "{} trees: a forest", all.len());
    let mut chunks = std::collections::HashMap::new();
    let (mut over_an_edge, mut blocks_seen) = (0, 0);
    let crowns = forest().crowns;
    for t in &all {
        let (crown, topmost) = (crowns.get(t.look), t.height - 1);
        let r = crown.reach();
        for (dx, dz) in (-r..=r).flat_map(|dx| (-r..=r).map(move |dz| (dx, dz))) {
            for dy in 0..=topmost + crown.rows().1 {
                let log = dx == 0 && dz == 0 && dy <= topmost;
                let there = log || crown.is_leaf(t.look.turn, [dx, dy - topmost, dz]);
                let [x, y, z] = [t.x + dx, t.base + dy, t.z + dz];
                if !there || y <= gen.surface_height(x, z) {
                    continue;
                }
                let coord = ChunkCoord::from_block(x, y, z);
                let chunk = chunks
                    .entry(coord)
                    .or_insert_with(|| world.chunk_at(coord, blocks).expect("a tree is in it"));
                let l = [x, y, z].map(|v| v.rem_euclid(16) as usize);
                let there = chunk.get(l[0], l[1], l[2]);
                assert!(
                    there == oak.log || there == oak.leaves && !log,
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
    // The coarse levels: the same trunks, heights and looks, and of all the nodes of a
    // column one draws a tree, the one with the ground under it. From level 2 on as
    // fewer boxes.
    let snapshot = world.snapshot();
    for level in 1..=2 {
        let w = 16 << level;
        let ground = (0..w * w).map(|k| gen.surface_height(k % w, k / w));
        let (lo, hi) = ground.fold((i32::MAX, i32::MIN), |(lo, hi), y| (lo.min(y), hi.max(y)));
        let mut theirs = Vec::new();
        for y in lo.div_euclid(w)..=hi.div_euclid(w) {
            let node = crate::node::NodeKey::new(level, [0, y, 0]);
            for t in crate::mesh::node_trees(&snapshot, node, blocks, None, None) {
                assert_eq!(t.boxes, level == 2);
                theirs.push((t.site.x, t.site.z, t.site.height, t.site.look));
            }
        }
        let inside = |t: &&PlacedTree| (0..w).contains(&t.x) && (0..w).contains(&t.z);
        let mut ours: Vec<_> = all
            .iter()
            .filter(inside)
            .map(|t| (t.x, t.z, t.height, t.look))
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
    let (gen, blocks) = (world.worldgen(), blocks());
    let crowns = forest().crowns;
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
                let top = |t: &PlacedTree| super::wood::stand_of(t, &crowns).top;
                let sum: i32 = held.iter().map(top).sum();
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
    // Wider than two squares a cell goes by how thick the wood is, not by its draws:
    // none of its many trees is looked for.
    for w in [4, 8].map(|n| n * SQUARE) {
        let stand = world.worldgen().stand_over([0, 0], w, 100, || 0);
        assert_eq!(stand, None, "{w} wide, and no wood there");
    }
    for level in 5..=8 {
        let key = PatchKey::new(level, 0, 0);
        let with = Some(WithTrees {
            blocks,
            up_to_level: 6,
        });
        let ours = generate_with(world.worldgen(), key, with);
        let hill = generate_with(bare.worldgen(), key, with);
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

/// **A job works its trees out once**: asked for the blocks round a chunk one at a time, as
/// a mesh asks past its border, it gives the ones the world has, and has looked for the
/// trees of the eight chunk columns round it once. In a wood; and in the land, where a lone
/// tree seldom leans over a border, in the chunk as well, which is a ninth.
#[test]
fn a_job_works_its_trees_out_once() {
    let size = Chunk::SIZE as i32;
    for (name, world, blocks) in [
        ("a wood", wood(), blocks()),
        ("the land", World::new(), super::tests::tree_blocks()),
    ] {
        let oak = blocks.oak.expect("an oak");
        let mut in_trees = 0;
        // In a wood here and there; elsewhere where a tree stands.
        let gen = world.worldgen();
        let has_a_tree =
            |c: &[i32; 2]| gen.wood().is_some() || gen.tree_site(c[0], c[1], blocks).is_some();
        let apart = (0..240).map(|k| [k * 7 % 80 - 40, 30 - k * 5 % 60]);
        for chunk in apart.filter(has_a_tree).take(12) {
            let [x0, z0] = chunk.map(|c| c * size);
            let job = world.worldgen();
            let job = job.tiled([x0 - 22, z0 - 22], [x0 + size + 22, z0 + size + 22]);
            let job = job.remembering();
            let ring = (-1..=size).flat_map(|z| (-1..=size).map(move |x| [x, z]));
            let in_a_wood = gen.wood().is_some();
            let asked = |v: &i32| !in_a_wood || *v == -1 || *v == size;
            for [x, z] in ring.filter(|c| c.iter().any(asked)) {
                let (x, z) = (x0 + x, z0 + z);
                let surface = world.column(x, z).surface;
                for y in surface..surface + 26 {
                    let block = job.block_at(x, y, z, blocks);
                    let own = world.worldgen().block_at(x, y, z, blocks);
                    assert_eq!(block, own, "{name}: at {x} {y} {z}");
                    in_trees += usize::from([oak.log, oak.leaves].map(Some).contains(&own));
                }
            }
            let columns = if in_a_wood { 8 } else { 9 };
            let worked_out = job.trees_worked_out();
            assert_eq!(worked_out, Some(columns), "{name}: chunk {chunk:?}");
        }
        println!("{name}: {in_trees} blocks of trees");
        assert!(in_trees > 0, "{name}: no tree stands there");
    }
}

/// **The chunk of a wood holds what its blocks say one by one**, from the ground to over
/// the crowns: a chunk is made in one go, with its trees.
#[test]
fn a_chunk_of_a_wood_is_its_blocks_one_by_one() {
    let size = Chunk::SIZE as i32;
    let (world, blocks) = (wood(), blocks());
    let oak = blocks.oak.expect("an oak");
    let (mut in_land, mut in_trees) = (0, 0);
    for [cx, cz] in (0..6).map(|k| [k * 7 - 20, 17 - k * 5]) {
        let [x0, z0] = [cx, cz].map(|c| c * size);
        let job = world.worldgen();
        let job = job.tiled([x0, z0], [x0 + size - 1, z0 + size - 1]);
        let job = job.remembering();
        let ground = world.column(x0 + size / 2, z0 + size / 2).surface;
        let ground = ground.div_euclid(size);
        for cy in ground - 1..ground + 4 {
            let chunk = world.unedited_chunk(ChunkCoord::new(cx, cy, cz), blocks);
            for k in 0..size * size * size {
                let l = [k % size, k / size % size, k / size / size];
                let [x, y, z] = [x0 + l[0], cy * size + l[1], z0 + l[2]];
                let own = job.block_at(x, y, z, blocks);
                let [lx, ly, lz] = l.map(|v| v as usize);
                let made = chunk.get(lx, ly, lz);
                assert_eq!(made, own.unwrap_or(BlockId::AIR), "at {x} {y} {z}");
                let tree = [oak.log, oak.leaves].map(Some).contains(&own);
                in_trees += usize::from(tree);
                in_land += usize::from(own.is_some() && !tree);
            }
        }
    }
    println!("{in_land} blocks of the land, {in_trees} of trees");
    assert!(in_land > 1_000 && in_trees > 100, "{in_land}, {in_trees}");
}

/// How thickly the forest stands: 45% of the ground under leaves is what §8.1 asks; and
/// a wood of many heights, the large ones in its heart.
#[test]
fn a_forest_covers_about_half_of_the_ground() {
    let world = wood();
    let gen = world.worldgen();
    let crowns = forest().crowns;
    let (n, side) = (64, 2 * 64 * SQUARE);
    let mut under = vec![false; (side * side) as usize];
    let (mut kinds, mut heights) = (vec![[0; 2]; crowns.forms().count()], Vec::new());
    let all = trees(gen, n);
    for t in &all {
        let crown = crowns.get(t.look);
        let (r, (low, high)) = (crown.reach(), crown.rows());
        for (dx, dz) in (-r..=r).flat_map(|dx| (-r..=r).map(move |dz| (dx, dz))) {
            let (x, z) = (t.x + dx + n * SQUARE, t.z + dz + n * SQUARE);
            let leaves = (low..=high).any(|dy| crown.is_leaf(t.look.turn, [dx, dy, dz]));
            if leaves && (0..side).contains(&x) && (0..side).contains(&z) {
                under[(z * side + x) as usize] = true;
            }
        }
        let thick = gen.wooded_over([t.x, t.z], 1) >= 600;
        kinds[crowns.form_of(t.look)][usize::from(thick)] += 1;
        heights.push(t.height);
    }
    let share = under.iter().filter(|&&u| u).count() as f64 / under.len() as f64;
    println!("{} trees, {:.1}% under leaves", all.len(), share * 100.0);
    println!("per form, in thin wood and in thick: {kinds:?}");
    assert!(
        (0.35..0.6).contains(&share),
        "{share:.3} of the ground under leaves"
    );
    heights.sort_unstable();
    let [low, high] = [1, 9].map(|k| heights[heights.len() * k / 10]);
    assert!(high >= low + 4, "nine in ten stand {low} to {high} tall");
    // Of the giants fewer than a third as many among as many trees.
    let oaks = crowns.forms().filter(|crown| crown.kind() == 0).count();
    let giants = &kinds[oaks - 1];
    let of = [0, 1].map(|k| kinds.iter().map(|n| n[k]).sum::<i32>());
    assert!(
        giants[1] > 0 && 3 * giants[0] * of[1] < giants[1] * of[0],
        "giants: {giants:?} of {of:?}"
    );
}

/// **A block asks one bit** ([`Canopy`](super::wood::Canopy)): what the map of a chunk
/// column says of every block is what each tree that reaches it says, its top is the
/// highest of those, and where two crowns meet the leaf has the green of one of them.
#[test]
fn a_canopy_is_its_trees() {
    let world = wood();
    let (gen, blocks) = (world.worldgen(), blocks());
    let crowns = forest().crowns;
    let all = trees(gen, 12);
    let (mut leaves, mut shared) = (0, 0);
    for (cx, cz) in (-3..3).flat_map(|cx| (-3..3).map(move |cz| (cx, cz))) {
        let set = gen.trees_near(cx, cz, blocks);
        let (x0, z0) = (cx * 16, cz * 16);
        for (x, z) in (0..256).map(|k| (x0 + k % 16, z0 + k / 16)) {
            let near: Vec<_> = all
                .iter()
                .filter(|t| (t.x - x).abs() <= 7 && (t.z - z).abs() <= 7)
                .collect();
            let is_log = |t: &PlacedTree, y: i32| {
                (t.x, t.z) == (x, z) && (t.base..t.base + t.height).contains(&y)
            };
            let is_leaf = |t: &PlacedTree, y: i32| {
                let cell = [x - t.x, y - (t.base + t.height - 1), z - t.z];
                crowns.get(t.look).is_leaf(t.look.turn, cell)
            };
            let ground = gen.surface_height(x, z);
            let mut top = None;
            for y in ground - 8..ground + 40 {
                let log = near.iter().any(|t| is_log(t, y));
                let of: Vec<_> = near.iter().filter(|t| is_leaf(t, y)).collect();
                if log || !of.is_empty() {
                    top = Some(y);
                }
                let want = match (log, of.is_empty()) {
                    (true, _) => Some(cubara_voxel::TreePart::Trunk),
                    (false, false) => Some(cubara_voxel::TreePart::Canopy),
                    _ => None,
                };
                let canopy = set.canopy();
                let there = canopy
                    .and_then(|canopy| canopy.part([x, y, z]))
                    .map(|p| p.0);
                assert_eq!(there, want, "at {x} {y} {z}");
                let shade = canopy.and_then(|canopy| canopy.shade([x, y, z]));
                assert_eq!(shade.is_some(), !of.is_empty(), "at {x} {y} {z}");
                let is_one = |shade| of.iter().any(|t| t.look.shade == shade);
                assert!(
                    shade.is_none_or(is_one),
                    "a green of no tree at {x} {y} {z}"
                );
                leaves += of.len().min(1);
                shared += usize::from(of.len() > 1);
            }
            assert_eq!(set.top_at(x, z), top, "the top at {x} {z}");
            let is_leaf = |y: &i32| near.iter().any(|t| is_leaf(t, *y));
            let roof = (ground - 8..ground + 40).rev().filter(is_leaf).nth(2);
            let k = ((z - z0) * 16 + x - x0) as usize;
            let there = set.canopy().map_or(i32::MIN, |canopy| canopy.roofs()[k]);
            assert_eq!(there, roof.unwrap_or(i32::MIN), "the roof at {x} {z}");
        }
    }
    assert!(
        leaves > 20_000 && shared > 200,
        "{leaves} leaves, {shared} shared"
    );
}

/// **A coarse cell knows how much of it lies in the shade**: what is counted from the
/// crowns' bits is what the leaves over each column say, of one tree or of several, and a
/// leaf that two crowns share counts once.
#[test]
fn what_lies_under_crowns_is_counted() {
    let world = wood();
    let gen = world.worldgen();
    let crowns = forest().crowns;
    let mut leaves = std::collections::HashMap::new();
    let mut shared = 0;
    for t in &trees(gen, 20) {
        let crown = crowns.get(t.look);
        let (r, (low, high)) = (crown.reach(), crown.rows());
        for (dx, dz) in (-r..=r).flat_map(|dx| (-r..=r).map(move |dz| (dx, dz))) {
            let is_leaf = |dy: &i32| crown.is_leaf(t.look.turn, [dx, *dy, dz]);
            let over = leaves.entry([t.x + dx, t.z + dz]);
            let over = over.or_insert_with(std::collections::HashSet::new);
            for dy in (low..=high).filter(is_leaf) {
                shared += usize::from(!over.insert(t.base + t.height - 1 + dy));
            }
        }
    }
    assert!(shared > 100, "{shared} leaves of two crowns");
    let is_under = |column: &[i32; 2]| {
        let over = leaves.get(column).map_or(0, |over| over.len());
        over >= cubara_voxel::ROOF as usize
    };
    for (w, corner) in [(1, [-37, 22]), (2, [16, -80]), (4, [-71, -49])] {
        let n = 20;
        let counted = gen.crowned(corner, w, n).expect("trees");
        let mut full = 0;
        for (k, &count) in (0..).zip(&counted) {
            let at = [corner[0] + k % n * w, corner[1] + k / n * w];
            let columns = (0..w * w).map(|c| [at[0] + c % w, at[1] + c / w]);
            let want = columns.filter(is_under).count();
            assert_eq!(usize::from(count), want, "the cell {w} wide at {at:?}");
            full += usize::from(want > 0);
        }
        assert!(full > 100, "{full} cells of {} in the shade", counted.len());
    }
}

/// **The trees of a far patch one by one** are those of its squares, each on its quad's
/// top, but for the ones on a quad that stands up as a wood; nobody asks for those.
#[test]
fn a_far_patch_has_the_trees_of_its_open_quads() {
    let world = wood();
    let (gen, blocks) = (world.worldgen(), blocks());
    let mut seen = 0;
    for level in 2..=4 {
        let key = PatchKey::containing(level, 40, -200);
        let tops: Vec<i32> = (0..(TOPS_SIDE * TOPS_SIDE) as i32).collect();
        // Two quads in three stand up.
        let stands = |quad: usize| !quad.is_multiple_of(3);
        let mut got = crate::far_trees::patch_trees(gen, key, &tops, blocks, stands);
        let (q, [ox, oz]) = (key.quad(), key.origin());
        let first = [ox, oz].map(|v| v.div_euclid(i64::from(SQUARE)) as i32);
        let n = (key.size() / i64::from(SQUARE)) as i32;
        let mut want: Vec<_> = (0..n * n)
            .filter_map(|k| gen.tree_in_square([first[0] + k % n, first[1] + k / n]))
            .filter_map(|t| {
                let quad = |v: i32, o: i64| (i64::from(v) - o).div_euclid(q) as usize + 1;
                let quad = quad(t.z, oz) * TOPS_SIDE + quad(t.x, ox);
                (!stands(quad)).then_some(crate::far_trees::FarTree {
                    x: t.x,
                    z: t.z,
                    base: tops[quad],
                    height: t.height,
                    look: t.look,
                })
            })
            .collect();
        got.sort_unstable();
        want.sort_unstable();
        assert_eq!(got, want, "level {level}");
        seen += got.len();
    }
    assert!(seen > 200, "{seen} trees one by one");
}

/// The game's lands with the trees their files name.
fn lands() -> (WorldGen, TerrainBlocks) {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let registry = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let structures =
        StructureRegistry::load(&assets.join("structures")).expect("assets/structures");
    let biomes =
        BiomeRegistry::load(&assets.join("biomes"), &registry, &structures).expect("assets/biomes");
    let structures = structures.in_a_wood();
    let wood = Wood::of_the_lands(&registry, &biomes, &structures).expect("the lands' trees");
    let surfaces = biome::Surfaces::load(&assets, &registry).expect("grounds");
    let world = World::new().with_biomes(std::sync::Arc::new(surfaces));
    let blocks = TerrainBlocks::from_registry(&registry).with_oak(&structures, &registry);
    (world.with_wood(wood).worldgen().clone(), blocks)
}

/// **The trees a world keeps are the ones its squares hold**, when they are worked out and
/// when they are found again; and they are of its own woods: a land that is given others
/// begins with none.
#[test]
fn a_kept_tree_is_the_one_its_square_holds() {
    let (gen, _) = lands();
    let of = |gen: &WorldGen, chunk: [i32; 2]| {
        let squares = (0..4).map(|k| [chunk[0] * 2 + k % 2, chunk[1] * 2 + k / 2]);
        let alone = squares.map(|square| gen.tree_in_square(square));
        let alone: Vec<_> = alone.map(|tree| tree.map(|tree| tree.site())).collect();
        for asked in ["first", "again"] {
            let kept = gen.trees_in_chunk(chunk);
            let kept: Vec<_> = kept.iter().map(|t| t.map(|t| t.site())).collect();
            assert_eq!(kept, alone, "{asked} at {chunk:?}");
        }
        alone
    };
    let (mut trees, mut others) = (0, 0);
    // Another wood over the same lands: the giants in every one of them.
    let mut giants = forest();
    let everywhere = vec![giants.lands[0].clone(); gen.wood().expect("trees").lands.len()];
    giants.lands = everywhere.into();
    let of_giants = gen.clone().with_wood(giants);
    for [x, z] in DIFFERENT {
        let [cx, cz] = [x, z].map(|v| v.div_euclid(16));
        for chunk in (0..36).map(|k| [cx + k % 6, cz + k / 6]) {
            let there = of(&gen, chunk);
            trees += there.iter().flatten().count();
            others += usize::from(there != of(&of_giants, chunk));
        }
    }
    println!("{trees} trees, {others} chunk columns with others of the giants");
    assert!(trees > 0 && others > 0, "{trees} trees, {others} others");
}

/// The air of a land by the point of its file, moved so many hundredths of a degree
/// towards warmer.
fn air(t: i32, wet: i32, warmer: i32) -> biome::Air {
    let climate = Climate {
        t_sl: t + warmer,
        amp: 1_500,
        wet,
        wet_amp: 0,
        inland: 0,
        lapse: 150,
    };
    biome::Air::at_height(&climate, SEA_LEVEL)
}

/// **The kinds of trees change slowly across a border** (`docs/BIOMES.md` §6.3): of the
/// taiga and the giant forest beside it, half and half where they meet, and the other land's
/// trees gone only 240 hundredths of a degree on. The warmth changes by some 5 in 100
/// blocks, so that is over 4 km either side.
#[test]
fn species_change_gradually_across_a_border() {
    let (gen, _) = lands();
    let biomes = gen.surfaces().expect("grounds").biomes().clone();
    let at = |warmer: i32| biomes.among(&air(0, 700, warmer));
    let border = (0..2_000)
        .find(|&w| at(w).own != at(0).own)
        .expect("a border");
    assert!((480..=500).contains(&at(border).strays), "{:?}", at(border));
    assert!((480..=500).contains(&at(border - 1).strays));
    let mut last = 500;
    for further in (0..=400).step_by(20) {
        let strays = at(border + further).strays;
        assert!(
            strays <= last && last - strays <= 60,
            "{further}: {last} to {strays}"
        );
        last = strays;
    }
    // From half to a tenth takes four fifths of the belt, and then they are gone.
    assert!(at(border + 150).strays > 100, "{:?}", at(border + 150));
    assert_eq!(at(border + 400).strays, 0);
}

/// **A meadow has small woods, and lone trees between them**; a savanna has groups of
/// acacias, and never a wood (`docs/BIOMES.md` §8.1).
#[test]
fn open_land_has_groves_and_lone_trees() {
    let (gen, _) = lands();
    let at = |square: [i32; 2]| gen.among(square, SQUARE).expect("lands");
    // Of the squares round a place in its land, out of the belts to others: how many there
    // are, the most trees 1,000 of them would have, how many of 1,000 stand in a wood, and
    // how many of 1,000 where no grove is have a tree.
    let round = |[x0, z0]: [i32; 2]| {
        let land = at([x0, z0]).own;
        let (mut squares, mut thickest, mut woods, mut open, mut alone) = (0, 0, 0, 0, 0);
        for k in 0..200 * 200 {
            let [i, j] = [
                x0.div_euclid(SQUARE) + (k % 200 - 100) * 3,
                z0.div_euclid(SQUARE) + (k / 200 - 100) * 3,
            ];
            let of = at([i * SQUARE, j * SQUARE]);
            if of.own != land || of.strays > 0 {
                continue;
            }
            let thick = gen.wooded_over([i * SQUARE, j * SQUARE], SQUARE);
            squares += 1;
            thickest = thickest.max(thick);
            woods += i32::from(thick >= 200);
            if thick < 60 {
                open += 1;
                alone += i32::from(gen.drawn_in([i, j]).is_some());
            }
        }
        println!(
            "{squares} squares, at most {thickest}, {woods} in a wood, {alone} of {open} alone"
        );
        assert!(squares > 4_000, "a large land: {squares}");
        [thickest, woods * 1000 / squares, alone * 1000 / open]
    };
    let [grove, woods, alone] = round([16710, 4282]);
    assert!((300..=450).contains(&grove), "a meadow's groves: {grove}");
    assert!((30..=200).contains(&woods), "{woods} of 1,000 in one");
    assert!((8..=50).contains(&alone), "{alone} of 1,000 alone");
    let [group, woods, alone] = round([41286, 24390]);
    assert!((130..200).contains(&group), "a savanna's groups: {group}");
    assert_eq!(woods, 0, "a wood of acacias");
    assert!((15..=70).contains(&alone), "{alone} of 1,000 alone");
}

/// **Where trees end they thin out**: below the line fewer and fewer, over it a few low
/// ones, and 80 blocks on none.
#[test]
fn no_tree_stands_high_above_the_tree_line() {
    let (gen, _) = lands();
    let biomes = gen.surfaces().expect("grounds").biomes().clone();
    let at = |over: i32| {
        let climate = Climate {
            t_sl: 700,
            amp: 800,
            wet: 550,
            wet_amp: 0,
            inland: 0,
            lapse: 150,
        };
        // (500 hundredths over what trees need, 150 less every 100 blocks.)
        biomes.among(&biome::Air::at_height(&climate, SEA_LEVEL + 333 + over))
    };
    assert_eq!(
        at(-200).thin,
        1000,
        "a whole wood 200 blocks under the line"
    );
    assert!((100..=200).contains(&at(-1).thin), "{:?}", at(-1));
    assert!(!at(-1).stunted && at(2).stunted);
    let thin: Vec<i32> = (-160..100).step_by(10).map(|over| at(over).thin).collect();
    let falls = |part: &[i32]| part.windows(2).all(|w| w[0] >= w[1]);
    assert!(falls(&thin[..16]) && falls(&thin[17..]), "{thin:?}");
    assert_eq!(at(82).thin, 0, "no tree so high");
}

/// **Every tree of the lands is there whole**, whoever asks: in the chunk it stands in and
/// in those beside it every block of it is what one block asked by itself is, its foot is
/// in the ground on every side, and every kind grows somewhere.
#[test]
fn the_trees_of_every_land_stand() {
    let (gen, blocks) = lands();
    let wood = gen.wood().expect("trees").clone();
    let oak = blocks.oak.expect("an oak");
    // A rainforest, two forests of giants, a savanna, a grassland and a taiga.
    let places = [
        [-11007, 38586],
        [5888, 28858],
        [-34629, 27392],
        [41286, 24390],
        [16710, 4282],
        [-42681, 1210],
    ];
    let mut seen = [0u32; 8];
    for (place, [x0, z0]) in places.into_iter().enumerate() {
        let square = [x0, z0].map(|v: i32| v.div_euclid(SQUARE));
        for k in 0..900 {
            let at = [square[0] + k % 30, square[1] + k / 30];
            let Some(tree) = gen.tree_in_square(at) else {
                continue;
            };
            let crown = wood.crowns.get(tree.look);
            seen[crown.kind()] += 1;
            // A few of each kind whole, and every third in the rainforest, where the bough of
            // one tree lies across the trunk of another; and the foot of every wide trunk:
            // only on a slope does one of its four columns begin lower than the rest.
            let few = k % 9 == 0 && seen[crown.kind()] <= 12;
            let whole = few || (place == 0 && k % 3 == 0);
            if !whole && crown.width() == 1 {
                continue;
            }
            let trees = gen.trees_near(tree.x.div_euclid(16), tree.z.div_euclid(16), blocks);
            let wide = crown.width();
            for i in 0..wide * wide {
                let [x, z] = [tree.x + i % wide, tree.z + i / wide];
                let ground = gen.surface_height(x, z);
                let of = wood.blocks[crown.kind()];
                let one = gen.trees_over(x, z, blocks);
                let top = [ground + 4, tree.base + tree.height][usize::from(whole)];
                for y in ground + 1..top {
                    let ground = || gen.surface_height(x, z);
                    let there = gen.tree_block_at(&one, [x, y, z], ground, oak);
                    assert_eq!(there, Some(of.log), "{:?} at {x} {y} {z}", tree.look);
                    if [x, z].map(|v| v.div_euclid(16))
                        == [tree.x, tree.z].map(|v| v.div_euclid(16))
                    {
                        assert_eq!(gen.tree_block_at(&trees, [x, y, z], ground, oak), there);
                    }
                }
            }
        }
    }
    println!("trees by kind: {seen:?}");
    let grown = wood
        .crowns
        .all()
        .iter()
        .map(|c| c.kind())
        .max()
        .expect("kinds");
    assert!(
        (0..=grown).all(|k| seen[k] > 0),
        "a kind that grows nowhere: {seen:?}"
    );
}

/// **On a mountain no tree stands where the ground steps two blocks** (`docs/BIOMES.md`
/// §8.1): round the top of the summit nearest the middle of the map, where the land is
/// steepest. Where it is level enough there, a square that drew a tree has it.
#[test]
fn no_tree_stands_on_a_step() {
    let world = wood();
    let gen = world.worldgen();
    let steep = gen.maps().steepness();
    let away = |s: &super::map::summits::Summit| s.x * s.x + s.z * s.z;
    let summit = (-4..4)
        .flat_map(|j| (-4..4).filter_map(move |i| steep.summit(i, j)))
        .min_by(|a, b| away(a).total_cmp(&away(b)))
        .expect("a summit");
    let n = 48;
    let [i0, j0] = [summit.x, summit.z].map(|v| (v as i32).div_euclid(SQUARE) - n / 2);
    let tile = gen.tiled(
        [i0, j0].map(|v| v * SQUARE),
        [i0, j0].map(|v| (v + n) * SQUARE - 1),
    );
    let tile = tile.remembering();
    // Of the trees drawn on a step, and on level ground, how many stand.
    let mut trees = [[0; 2]; 2];
    for square in (0..n * n).map(|k| [i0 + k % n, j0 + k / n]) {
        let Some(tree) = tile.drawn_in(square) else {
            continue;
        };
        let ground = |[dx, dz]: [i32; 2]| tile.surface_height(tree.x + dx, tree.z + dz);
        let level = |beside: [i32; 2]| (ground(beside) - ground([0; 2])).abs() < 2;
        let on = &mut trees[usize::from(GROUND_DIRECTIONS.into_iter().all(level))];
        on[0] += 1;
        on[1] += i32::from(tile.tree_in_square(square).is_some());
    }
    let [on_a_step, level] = trees;
    println!("drawn and standing: on a step {on_a_step:?}, on level ground {level:?}");
    assert!(on_a_step[0] > 100, "a mountain: {on_a_step:?}");
    assert_eq!(on_a_step[1], 0, "on a step");
    // (A cave under it or a pit beside it takes a few.)
    assert!(level[1] * 20 >= level[0] * 19, "on level ground: {level:?}");
}

/// **Bounds name every land that has a tree within them**, and as many of its trees at
/// least: for boxes of air at any warmth, any wetness and any height, with their corners
/// and places inside them asked one by one.
#[test]
fn what_may_stand_is_all_that_does() {
    let (gen, _) = lands();
    let biomes = gen.surfaces().expect("grounds").biomes();
    let (mut across, mut alone) = (0, 0);
    for round in 0..4_000 {
        let draw = |k: i32, n: i32| (crate::noise::hash(0xB0C5, round, k, 0) % n as u64) as i32;
        let of = |k: i32, n: i32| draw(k, n) * biome::FINE;
        // Every other box over the line where trees end or just under it.
        let warm = if round % 2 == 0 { 3_500 } else { 800 };
        let swing = of(1, 1_500);
        let t = biome::TREES_NEED * biome::FINE - swing + of(2, warm) - of(3, 400);
        let lo = biome::Air {
            t,
            t_sl: t + of(4, 2) * draw(5, 2_000),
            swing,
            wet: of(6, 1_600),
            patch: 0,
        };
        let wide = [of(7, 500), of(8, 30), of(9, 80), of(10, 300)];
        let at = |part: [i32; 4]| {
            let of = |k: usize| (i64::from(wide[k]) * i64::from(part[k]) / 100) as i32;
            biome::Air {
                t: lo.t + of(0),
                t_sl: lo.t_sl + of(0) + of(3),
                swing: lo.swing + of(1),
                wet: lo.wet + of(2),
                patch: 0,
            }
        };
        let mut may = std::collections::BTreeMap::new();
        biomes.may_stand(&[at([0; 4]), at([100; 4])], |land, left| {
            assert_eq!(may.insert(land, left), None, "{land:?} twice");
        });
        alone += usize::from(may.len() == 1);
        for k in 0..40 {
            let part = match k {
                0..16 => [0, 1, 2, 3].map(|bit| k >> bit & 1).map(|bit| bit * 100),
                _ => [0, 1, 2, 3].map(|bit| draw(100 + 4 * k + bit, 101)),
            };
            let there = biomes.among(&at(part));
            let left = may.get(&there.own).copied();
            assert!(
                left.is_some_and(|left| left >= there.thin),
                "{there:?} in {may:?}"
            );
            if there.strays > 0 {
                across += 1;
                let left = may.get(&there.across).copied();
                assert!(
                    left.is_some_and(|left| left >= there.thin),
                    "{there:?} in {may:?}"
                );
            }
        }
    }
    assert!(across > 20_000, "{across} places near a border");
    assert!(alone > 1_000, "{alone} boxes with one land in them");
}

/// Ground of the lands that differs: a wood's edge, open land, a mountain over the line where
/// trees end, the sea's shore.
const DIFFERENT: [[i32; 2]; 6] = [
    [-42_681, 1_210],
    [16_710, 4_282],
    [41_286, 24_390],
    [5_888, 28_858],
    [-26_426, -8_785],
    [-19_025, 37_588],
];

/// **The air over a column lies within the bounds of its square**, of 64 blocks to 2,048.
#[test]
fn the_bounds_of_the_air_hold() {
    let (gen, _) = lands();
    // How far apart they are, in hundredths of a degree.
    let mut apart = Vec::new();
    for ([x, z], w) in DIFFERENT
        .into_iter()
        .flat_map(|at| [64, 256, 2_048].map(|w| (at, w)))
    {
        let min = [x, z].map(|v| v.div_euclid(w) * w);
        gen.prepare(min, min.map(|v| v + w), 64);
        let [lo, hi] = gen.air_within(min, w).expect("land that is made");
        apart.push((w, (hi.t - lo.t) / biome::FINE));
        for k in 0..400 {
            let draw = crate::noise::hash(0xA1F, x, k, w);
            let column = [0, 1].map(|a| min[a] + (draw >> (20 * a) & 0xF_FFFF) as i32 % w);
            let at = gen.air_at(column[0], column[1]);
            let within = |of: fn(&biome::Air) -> i32| (of(&lo)..=of(&hi)).contains(&of(&at));
            let within = within(|a| a.t) && within(|a| a.t_sl) && within(|a| a.swing);
            let wet = (lo.wet..=hi.wet).contains(&at.wet);
            assert!(
                within && wet,
                "{at:?} at {column:?}, not in {lo:?} to {hi:?}"
            );
        }
    }
    println!("{apart:?}");
    let close = apart.iter().filter(|(_, t)| *t < 600).count();
    assert!(close >= 6, "{close} squares told to six degrees: {apart:?}");
}

/// **A far patch leaves no tree out for not asking**: where it knows of a whole quad how
/// many trees there is room for, its list is the one of a patch that asks of every square
/// in which land it stands. And it asks for no more than it has to: a quad that no water
/// reaches knows its lands by the air alone, and one that some water reaches asks for no
/// more than its lands and the trees by their water have room for.
#[test]
fn a_far_patch_asks_no_square_for_nothing() {
    let (gen, blocks) = lands();
    let most = gen.wood().expect("woods").room();
    let (mut trees, mut dry, mut wet, mut widened) = (0, 0, 0, 0);
    for ([x, z], level) in DIFFERENT.into_iter().zip([6, 6, 5, 4, 6, 5]) {
        let key = PatchKey::containing(level, x.into(), z.into());
        let (q, min) = (key.quad() as i32, key.origin().map(|v| v as i32));
        let max = min.map(|v| v + PATCH_QUADS as i32 * q);
        gen.prepare(min, max, q);
        let gen = gen.lod(q, min.map(|v| v - 200), max.map(|v| v + 200));
        let tops = vec![0; TOPS_SIDE * TOPS_SIDE];
        let quick = crate::far_trees::patch_trees(&gen, key, &tops, blocks, |_| false);
        let mut slow = Vec::new();
        for k in 0..(PATCH_QUADS * PATCH_QUADS) as i32 {
            let quad = [k % PATCH_QUADS as i32, k / PATCH_QUADS as i32];
            let first = [0, 1].map(|a| min[a] + quad[a] * q);
            let (room, lands) = gen.room_over(first, q);
            let air = gen.air_within(first, q).expect("air");
            let (dry_room, dry_lands) = gen.room_in(&air, false);
            if gen.soak_within(first, q) == 0 {
                dry += 1;
                assert_eq!(
                    (room, lands),
                    (dry_room, dry_lands),
                    "no water reaches the quad of {q} at {first:?}"
                );
            } else {
                wet += 1;
                widened += usize::from((room, lands) != (dry_room, dry_lands));
                // The most water can make of its air.
                let wettest = [air[0], air[1].soaked(WHOLE, || FLAT)];
                let (most_room, most_lands) = gen.room_in(&wettest, true);
                assert!(
                    room.or_more(most_room) == most_room && lands <= most_lands,
                    "{room:?} of {lands} lands in the quad of {q} at {first:?}"
                );
            }
            let squares = first.map(|v| v / SQUARE);
            gen.trees_of_squares(
                squares,
                q / SQUARE,
                most,
                |_, _| true,
                |tree| {
                    slow.push(crate::far_trees::FarTree {
                        x: tree.x,
                        z: tree.z,
                        base: 0,
                        height: tree.height,
                        look: tree.look,
                    });
                },
            );
        }
        assert_eq!(quick, slow, "quads of {q} at {min:?}");
        trees += slow.len();
    }
    println!("{trees} trees, {dry} dry quads, {wet} wet, {widened} of those widened");
    assert!(trees > 5_000, "{trees} trees");
    assert!(dry > 2_500, "{dry} quads that no water reaches");
    assert!(wet > 2_500, "{wet} quads that water reaches");
    assert!(
        widened > 2_500,
        "{widened} quads that ask more for their water"
    );
}
