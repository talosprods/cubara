//! What must hold of the clusters of ore (`docs/ROCK_LAYERS.md` §7, PR 2).

use cubara_voxel::rock::ROCKS;
use cubara_voxel::Chunk;

use super::cell::{Corners, MADE};
use super::clusters::{kept, place, radius, Cluster, REACH};
use super::open::{Open, Squares, FAR};
use super::tests::{columns, layers, EDGE_OF_THE_WORLD};
use super::{Bed, Layers};
use crate::worldgen::canyon::calm::Calms;
use crate::worldgen::canyon::tests_walls::fixture_with_layers;
use crate::worldgen::canyon::Kind;
use crate::worldgen::map::hashing::hash;
use crate::worldgen::map::maps::Maps;
use crate::worldgen::{maps_seed, WorldGen, SEA_LEVEL};

const SEEDS: [u64; 3] = [1000, 2000, 3000];

/// A chunk's beds and its ore.
type Filled = (Box<[Bed; Chunk::VOLUME]>, Box<[bool; Chunk::VOLUME]>);

fn fill<G: Fn(i32, i32) -> i32>(l: &Layers, origin: [i32; 3], open: &mut Open<G>) -> Filled {
    let mut beds = Box::new([Bed::default(); Chunk::VOLUME]);
    // What was in it is gone.
    let mut ore = Box::new([true; Chunk::VOLUME]);
    l.fill_with_ore(Calms::default(), origin, open, &mut beds, &mut ore);
    (beds, ore)
}

/// Block `i` of the chunk at `origin`.
fn block(origin: [i32; 3], i: usize) -> [i32; 3] {
    let step = [i % 16, i / 16 % 16, i / 256];
    std::array::from_fn(|a| origin[a] + step[a] as i32)
}

fn has_ore(bed: Bed) -> bool {
    ROCKS[usize::from(bed.rock)].ore.is_some()
}

/// The blocks of `cluster`, each asked for itself, in a box with room to spare.
fn blocks(l: &Layers, cluster: &Cluster) -> Vec<[i32; 3]> {
    let around = REACH + 2;
    let (lo, hi) = (
        cluster.middle.map(|v| v - around),
        cluster.middle.map(|v| v + around),
    );
    let mut corners = Corners::new(l, lo, hi);
    let side = 2 * around + 1;
    let all = (0..side * side * side).map(|i| {
        let step = [i % side, i / side % side, i / (side * side)];
        std::array::from_fn(|a| lo[a] + step[a])
    });
    all.filter(|&block: &[i32; 3]| {
        let (bed, height) = corners.bed_at(block);
        cluster.holds(l.seed, block, bed, height)
    })
    .collect()
}

/// The cluster of `cell`, if it has one.
fn cluster<G: Fn(i32, i32) -> i32>(
    l: &Layers,
    open: &mut Open<G>,
    cell: [i32; 3],
) -> Option<Cluster> {
    let place = place(l.seed, cell);
    Cluster::at(&mut Corners::new(l, place.0, place.0), open, place)
}

/// **An ore stays in its bed**: not in the bed of the same rock that touches it
/// where the beds between them are gone, but on past the end of a lens in its own.
#[test]
fn an_ore_never_leaves_its_layer() {
    let (mut other_bed, mut past_a_lens) = (0, 0);
    for seed in SEEDS {
        let l = layers(seed);
        let squares = Squares::default();
        let mut open = Open::new(&squares, |_, _| 1000);
        for i in 0..3000 {
            let (x, z) = columns(hash(seed, i, 91));
            let cell = [x >> 4, -((i % 40) as i32), z >> 4];
            let Some(cluster) = cluster(&l, &mut open, cell) else {
                continue;
            };
            let number = |bed: Bed| bed.boundary.div_euclid(super::NUMBERS);
            let own = l.bed_at(cluster.middle[0], cluster.middle[1], cluster.middle[2]);
            assert_eq!(own.0, cluster.bed);
            assert!(has_ore(own.0));
            for [x, y, z] in blocks(&l, &cluster) {
                let bed = l.bed_at(x, y, z).0;
                assert_eq!(
                    (number(bed), bed.rock),
                    (number(own.0), own.0.rock),
                    "seed {seed}, [{x}, {y}, {z}]"
                );
                past_a_lens += usize::from(bed.boundary != own.0.boundary);
            }
            // Right beside it: the same rock in another bed.
            other_bed += (-3..=3)
                .filter(|dy| {
                    let [x, y, z] = cluster.middle;
                    let bed = l.bed_at(x, y + dy, z).0;
                    bed.rock == own.0.rock && number(bed) != number(own.0)
                })
                .count();
        }
    }
    assert!(
        other_bed > 20,
        "{other_bed} blocks of the rock's other beds"
    );
    assert!(past_a_lens > 20, "{past_a_lens} blocks past a lens's end");
}

/// **A cluster is whole, whichever chunk or block it is asked from**: every block
/// of it is ore in its own chunk and asked alone, and no other block is.
#[test]
fn a_cluster_is_whole_from_every_chunk() {
    // Hills whose slope runs through the chunks, and rock from the surface to far
    // below: clusters of every size, none two alike.
    let hills = |x: i32, z: i32| 40 + (x.rem_euclid(600) - 300).abs() / 2 + z.rem_euclid(97) / 8;
    let (mut ore_blocks, mut at_edge, mut across) = (0, 0, 0);
    for seed in [1000u64, 2000] {
        let l = layers(seed);
        // From above the hills to far under them, and in a row from the edge.
        let origins = (0..60).map(|i| {
            let (x, z) = columns(hash(seed, i, 92));
            [x & !15, 160 - 16 * i as i32, z & !15]
        });
        let [x, y, z] = EDGE_OF_THE_WORLD;
        let edge = (0..12).map(|i| [x - 16 * i, y, z]);
        for origin in origins.chain(edge) {
            let squares = Squares::default();
            let mut open = Open::new(&squares, hills);
            let (beds, ore) = fill(&l, origin, &mut open);
            // The clusters of the cells round the chunk, and a cell farther.
            let mut whole = vec![false; Chunk::VOLUME];
            for c in 0..125 {
                let step = [c % 5, c / 5 % 5, c / 25].map(|v| v - 2);
                let cell = std::array::from_fn(|a| origin[a] / 16 + step[a]);
                let Some(cluster) = cluster(&l, &mut open, cell) else {
                    continue;
                };
                let [x, y, z] = cluster.middle;
                assert!(y < hills(x, z), "a cluster above the ground");
                let mut inside = 0;
                let blocks = blocks(&l, &cluster);
                for block in &blocks {
                    let at: [i32; 3] = std::array::from_fn(|a| block[a] - origin[a]);
                    if at.iter().all(|v| (0..16).contains(v)) {
                        whole[(at[0] + 16 * (at[1] + 16 * at[2])) as usize] = true;
                        inside += 1;
                    }
                }
                across += usize::from(inside > 0 && inside < blocks.len());
            }
            assert!(whole[..] == ore[..], "seed {seed}, {origin:?}");
            if origin[2] == z {
                at_edge += ore.iter().filter(|&&o| o).count();
            }
            // Alone, each with a way to the open of its own.
            let squares = Squares::default();
            for i in (0..Chunk::VOLUME).rev() {
                let mut open = Open::new(&squares, hills);
                let alone = l.block_at(Calms::default(), block(origin, i), &mut open);
                assert_eq!(
                    alone,
                    (beds[i], ore[i]),
                    "seed {seed}, {:?}",
                    block(origin, i)
                );
                ore_blocks += usize::from(ore[i]);
            }
        }
    }
    assert!(ore_blocks > 2000, "{ore_blocks} blocks of ore");
    assert!(at_edge > 100, "{at_edge} of them at the edge");
    assert!(across > 50, "{across} clusters cut by a chunk's side");
}

/// The largest clusters hold a block 5 blocks from their middle, and rarely: it is
/// ore as well.
#[test]
fn the_farthest_block_of_a_cluster_is_ore() {
    let l = layers(1000);
    let squares = Squares::default();
    let mut open = Open::new(&squares, |_, _| 1000);
    let mut farthest = 0;
    for i in 0..12_000 {
        let cell = [i % 80, -(i / 80 % 20), i / 1600];
        let Some(cluster) = cluster(&l, &mut open, cell) else {
            continue;
        };
        if cluster.radius < 1190 {
            continue;
        }
        for block in blocks(&l, &cluster) {
            let away = (0..3).map(|a| (block[a] - cluster.middle[a]).abs()).max();
            if away >= Some(5) {
                assert!(
                    l.block_at(Calms::default(), block, &mut open).1,
                    "{block:?} of {cluster:?}"
                );
                assert_eq!(away, Some(5));
                farthest += 1;
            }
        }
    }
    assert!(farthest > 20, "{farthest} blocks 5 from the middle");
}

/// **Clusters grow with the distance to the open, faster at first, and level off
/// without a corner.** The sizes and shares are the design's (§5), measured with a
/// program of its own.
#[test]
fn clusters_grow_with_the_distance_from_the_surface_and_level_off() {
    // Blocks of a cluster of a common ore, and such ore in 10,000 blocks of its own
    // rock; and any ore in 10,000 blocks of all.
    let common = |bed: Bed| ROCKS[usize::from(bed.rock)].size == 256;
    let mut before = 0.0;
    for (deep, mean, own, all) in [
        (4, 6.0, 11.0, 5.9),
        (30, 10.0, 24.0, 12.3),
        (60, 16.0, 35.0, 18.0),
        (128, 34.0, 71.0, 36.8),
        (256, 82.0, 125.0, 65.0),
        (500, 146.0, 222.0, 114.0),
        (1000, 146.0, 215.0, 109.0),
    ] {
        let (mut rock, mut ore, mut any) = (0, 0, 0);
        let mut sizes = Vec::new();
        for seed in SEEDS {
            let l = layers(seed);
            let y = (100i32 - deep).div_euclid(16) * 16;
            let squares = Squares::default();
            let mut open = Open::new(&squares, |_, _| y + 8 + deep);
            for i in 0..700 {
                let (x, z) = columns(hash(seed, i, 81));
                let origin = [x & !15, y, z & !15];
                let filled = fill(&l, origin, &mut open);
                rock += filled.0.iter().filter(|&&bed| common(bed)).count();
                for (&bed, _) in filled.0.iter().zip(&*filled.1).filter(|(_, ore)| **ore) {
                    ore += i32::from(common(bed));
                    any += 1;
                }
                let cluster = cluster(&l, &mut open, origin.map(|v| v / 16));
                let cluster = cluster.filter(|c| common(c.bed));
                sizes.extend(cluster.map(|c| blocks(&l, &c).len()));
            }
        }
        let size = sizes.iter().sum::<usize>() as f64 / sizes.len() as f64;
        let part = |ore: i32, of: usize| 10_000.0 * f64::from(ore) / of as f64;
        let (in_own, in_all) = (part(ore, rock), part(any, 3 * 700 * Chunk::VOLUME));
        eprintln!("{deep}: {size:.1} blocks, {in_own:.1} and {in_all:.1} in 10,000");
        for (got, want) in [(size, mean), (in_own, own), (in_all, all)] {
            assert!((got / want - 1.0).abs() < 0.2, "{deep}: {got}, not {want}");
        }
        assert!(
            size > 0.97 * before,
            "{size} blocks at {deep}, {before} nearer"
        );
        before = size;
    }
    // Block by block it only grows, and never at another pace all at once.
    let pace: Vec<i64> = (0..700 - 32).map(|d| radius(d + 32) - radius(d)).collect();
    for two in pace.windows(33) {
        assert!((0..=8).contains(&(two[0] - two[32])), "{two:?}");
    }
    assert!((0..700).all(|d| (0..=3).contains(&(radius(d + 1) - radius(d)))));
    assert_eq!([0, 512, 700, 5000].map(radius), [330, 1000, 1000, 1000]);
}

/// **A gem lies in small clusters**, gold and the power ore in middling ones: a
/// player has no use for the 120 diamonds a full one would hold.
#[test]
fn a_gem_lies_in_small_clusters() {
    for (ore, mean) in [("iron", 146.0), ("gold", 62.0), ("diamond", 18.0)] {
        let rock = ROCKS
            .iter()
            .position(|rock| rock.ore == Some(&format!("cubara:{ore}_ore")))
            .expect("an ore of the table");
        let (mut clusters, mut held, mut i) = (0, 0, 0);
        let layers = SEEDS.map(layers);
        while clusters < 2000 {
            i += 1;
            let l = &layers[i as usize % SEEDS.len()];
            let (x, z) = columns(hash(l.seed, i, 99));
            let place = place(l.seed, [x >> 4, -((i % 300) as i32), z >> 4]);
            let [x, y, z] = place.0;
            if usize::from(l.bed_at(x, y, z).0.rock) != rock {
                continue;
            }
            let squares = Squares::default();
            let mut open = Open::new(&squares, |_, _| y + 500);
            let mut corners = Corners::new(l, place.0, place.0);
            if let Some(cluster) = Cluster::at(&mut corners, &mut open, place) {
                held += blocks(l, &cluster).len();
                clusters += 1;
            }
        }
        let got = held as f64 / f64::from(clusters);
        eprintln!("{ore}: {got:.1} blocks");
        assert!((got / mean - 1.0).abs() < 0.2, "{ore}: {got}, not {mean}");
    }
}

/// Of 20,000 places at each distance from the open the design's share has a
/// cluster: all at the surface, 5 of 8 from 256 blocks in.
#[test]
fn the_start_holds_more_clusters_than_the_deep() {
    let l = layers(1000);
    for (deep, share) in [(4, 255), (128, 208), (256, 160), (600, 160)] {
        assert_eq!(kept(deep), share);
        // The ground of a column always as far above its place as asked.
        let (mut places, mut clusters, mut i) = (0, 0, 0);
        while places < 20_000 {
            i += 1;
            let (x, z) = columns(hash(1000, i, 93));
            let place = place(1000, [x >> 4, -((i % 300) as i32), z >> 4]);
            let [x, y, z] = place.0;
            if !has_ore(l.bed_at(x, y, z).0) {
                continue;
            }
            let squares = Squares::default();
            let mut open = Open::new(&squares, |_, _| y + deep as i32);
            let mut corners = Corners::new(&l, place.0, place.0);
            places += 1;
            clusters += usize::from(Cluster::at(&mut corners, &mut open, place).is_some());
        }
        let of_256 = 256.0 * clusters as f64 / places as f64;
        assert!(
            (of_256 / share as f64 - 1.0).abs() < 0.02,
            "{deep}: {of_256}"
        );
    }
}

/// **Rock beside a cliff is near the open, however deep under the top it lies.**
#[test]
fn a_cliff_shows_only_small_clusters() {
    let (top, foot) = (900, -900);
    // Sixteen ways a cliff can face, and none of the lattice's own.
    for way in 0..16 {
        let turned = [(100, 7), (92, 38), (71, 71), (38, 92)][way % 4];
        let (nx, nz) = match way / 4 {
            0 => turned,
            1 => (-turned.1, turned.0),
            2 => (-turned.0, -turned.1),
            _ => (turned.1, -turned.0),
        };
        // The length of `(nx, nz)` is 100. Rock where this is over 0.
        let into = move |x: i32, z: i32| (x * nx + z * nz) / 100;
        let squares = Squares::default();
        let mut open = Open::new(&squares, |x, z| if into(x, z) > 0 { top } else { foot });
        for i in 0..400 {
            let h = hash(1000, i, 94);
            let [x, y, z] = [0, 20, 40]
                .map(|by| (h >> by & 0x7ff) as i32)
                .map(|v| v - 1024);
            let y = y.clamp(-300, 300);
            let deep = into(x, z);
            if deep <= 0 {
                continue;
            }
            let found = open.distance([x, y, z], top);
            // Never nearer than it is; and no farther than the first circle that
            // comes out of the rock in one of its directions, the two next to the
            // shortest way out being at worst 22 and 11 degrees off it.
            let real = i64::from(deep).min(FAR);
            assert!(found + 2 >= real, "way {way}: {found} of {real}");
            let out = [
                (32, 92),
                (64, 92),
                (112, 92),
                (192, 98),
                (320, 98),
                (512, 98),
            ];
            let circle = out.into_iter().find(|(r, part)| r * part / 100 - 24 > deep);
            let most = circle.map_or(FAR, |(r, _)| i64::from(r + 24).min(FAR));
            assert!(found <= most, "way {way}: {found} of {real}, not {most}");
        }
    }
    // So no cluster that shows in a face is a large one: 600 blocks under the top,
    // where one is up to 5 blocks across to each side.
    let l = layers(1000);
    let squares = Squares::default();
    let mut open = Open::new(&squares, |x, _| if x > 5 { top } else { foot });
    let (mut clusters, mut largest) = (0, 0);
    for i in 0..4000 {
        let cell = [0, 10 - (i % 20), i];
        if let Some(cluster) = cluster(&l, &mut open, cell) {
            clusters += 1;
            largest = largest.max(cluster.radius);
        }
    }
    assert!(clusters > 1000, "{clusters} clusters");
    assert!(largest < 256 * 5 / 2, "a radius of {largest} of 256");
}

/// **The distance is the least of 73**: to the ground straight up, and at each of
/// the 72 places round it, all of them asked here. The ground is as rough as can
/// be, so that any of them may be the least.
#[test]
fn the_open_is_looked_for_at_72_places_and_straight_up() {
    let mut nearest = [0; 7];
    for way in 0..3000 {
        let h = hash(1000, way, 97);
        let place = [0, 20, 40].map(|by| (h >> by & 0xffff) as i32 - 32_768);
        let [x, y, z] = [place[0], place[1] / 64, place[2]];
        // Most of the ground lies far above the place. The rarer a column is that
        // does not, the farther off the nearest.
        let rare = 2 << (way % 8);
        let ground = |x: i32, z: i32| {
            let h = hash(2000 + way as u64, i64::from(x), i64::from(z));
            if h.is_multiple_of(rare) {
                y + (h >> 40) as i32 % 40 - 20
            } else {
                y + 2000
            }
        };
        let own = ground(x, z).max(y + 1);
        let square = |v: i32| i64::from(v) * i64::from(v);
        let mut least = (square(own - y).min(FAR * FAR), 0);
        let circles = [(32, 8), (64, 8), (112, 8), (192, 16), (320, 16), (512, 16)];
        for (c, (radius, directions)) in circles.into_iter().enumerate() {
            for k in 0..directions {
                let k = k * 16 / directions;
                let (a, b) = [(256, 0), (237, 98), (181, 181), (98, 237)][k % 4];
                let (dx, dz) = [(a, b), (-b, a), (-a, -b), (b, -a)][k / 4];
                let near = |v: i32, d: i32| (v + radius * d / 256 + 16).div_euclid(32) * 32;
                let (i, j) = (near(x, dx), near(z, dz));
                let up = (ground(i, j) - y).max(0);
                let away = square(i - x) + square(j - z) + square(up);
                least = least.min((away, c + 1));
            }
        }
        let squares = Squares::default();
        let found = Open::new(&squares, ground).distance([x, y, z], own);
        assert_eq!(found, least.0.isqrt(), "{place:?}");
        nearest[least.1] += 1;
    }
    assert!(nearest.iter().all(|&n| n > 30), "{nearest:?}");
}

/// The land a job prepares for its ore holds every column its ore asks.
#[test]
fn a_job_asks_no_ground_beyond_what_it_prepares() {
    let l = layers(1000);
    let asked = std::cell::Cell::new([i32::MAX, i32::MIN, i32::MAX, i32::MIN]);
    let read = |x: i32, z: i32| {
        let [x0, x1, z0, z1] = asked.get();
        asked.set([x0.min(x), x1.max(x), z0.min(z), z1.max(z)]);
        5000
    };
    for i in 0..400 {
        let (x, z) = columns(hash(1000, i, 98));
        let origin = [x & !15, 0, z & !15];
        asked.set([i32::MAX, i32::MIN, i32::MAX, i32::MIN]);
        let squares = Squares::default();
        fill(&l, origin, &mut Open::new(&squares, read));
        let [x0, x1, z0, z1] = asked.get();
        let (min, max) = Squares::area([origin[0], origin[2]], [origin[0] + 15, origin[2] + 15]);
        assert!(
            min[0] <= x0 && x1 <= max[0] && min[1] <= z0 && z1 <= max[1],
            "{origin:?}: {:?} beyond {min:?} to {max:?}",
            asked.get()
        );
    }
}

/// **The layers are the only thing `with_layers` switches**: its maps have what the
/// game's own have, and the layers. A switch the game gets must come here as well.
#[test]
fn the_layers_come_with_all_that_the_game_has() {
    let game = WorldGen::new(1000).maps;
    let layered = Maps::with_layers(maps_seed(1000));
    let switches = |m: &Maps| (m.seed(), m.has_canyons(), m.has_lakes());
    assert_eq!(switches(&layered), switches(&game));
    assert!(layered.layers().is_some() && game.layers().is_none());
    // The same land: the seas and islands of version 9, the mountains of version 10.
    for i in 0..200 {
        let h = hash(1000, i, 96);
        let [x, z] = [h & 0x1_ffff, h >> 32 & 0x1_ffff].map(|v| v as i32 - 65_536);
        let ground = |m: &Maps| m.view_lod(1, [x, z], [x + 1, z + 1]).ground_lod(x, z);
        assert_eq!(ground(&layered), ground(&game), "at {x}, {z}");
    }
}

/// **The ore is the same from every question**: a generator with a tile, one of
/// far quads, one of neither, each in maps nobody asked before.
#[test]
fn the_open_is_the_same_from_every_question() {
    const SEED: u64 = 1000;
    let l = layers(SEED);
    let world = || WorldGen::with_maps(SEED, Maps::with_layers(maps_seed(SEED)));
    let area = ([-400, -400], [400, 400]);
    let place = |i: i64| {
        let h = hash(SEED, i, 95);
        [0, 20, 40].map(|by| (h >> by & 0x1ff) as i32 - 256)
    };
    type Ask = Box<dyn Fn(&WorldGen, i64) -> (i64, Vec<bool>)>;
    let ask: Ask = Box::new(move |gen, i| {
        let [x, under, z] = place(i);
        let mut open = gen.open().expect("a world with layers");
        let ground = open.ground(x, z);
        let y = ground - 200 - under * 3 / 4;
        let distance = open.distance([x, y, z], ground);
        let (_, ore) = fill(&l, [x & !15, y & !15, z & !15], &mut open);
        (distance, ore.to_vec())
    });
    let plain = world();
    let answers: Vec<_> = (0..60).map(|i| ask(&plain, i)).collect();
    // The far quads' own ground is another, or this would show nothing.
    let far = plain.lod(2048, area.0, area.1);
    let other = (-8..8)
        .filter(|&k| far.surface_height(k * 40, k * 40) != plain.surface_height(k * 40, k * 40));
    assert!(other.count() > 8);
    // What is kept for everybody is the world's own ground, whoever asked first.
    let kept = far.open().expect("a world with layers").heights([-320, 64]);
    for (k, &height) in kept.iter().enumerate() {
        let [i, j] = [k % 8, k / 8].map(|v| 32 * v as i32);
        let (x, z) = (i - 320, j + 64);
        let maps = plain.maps();
        let ground = maps.canyon_ground(maps.ground(x, z), x, z);
        assert_eq!(height, SEA_LEVEL + ground.div_euclid(256), "{x}, {z}");
    }
    let ways: [(&str, WorldGen); 3] = [
        ("a tile", world().tiled(area.0, area.1).remembering()),
        ("far quads of 2,048", world().lod(2048, area.0, area.1)),
        ("far quads of 16", world().lod(16, area.0, area.1)),
    ];
    for (name, gen) in ways {
        // The last first: other squares of heights are made first.
        for i in (0..60).rev() {
            assert!(ask(&gen, i) == answers[i as usize], "{name}, place {i}");
        }
    }
    let near = answers.iter().filter(|a| a.0 < 100).count();
    assert!((10..50).contains(&near), "{near} places near the open");
    assert!(answers.iter().any(|a| a.1.contains(&true)));
}

/// A worker that prepared a chunk's job makes nothing more for its ore, and a job
/// without ore prepares none of the land that ore would read.
#[test]
fn a_prepared_chunk_reads_its_ore_without_making_a_region() {
    const SEED: u64 = 1000;
    let l = layers(SEED);
    // Beside the edges of regions, 128 chunks across: the ore reads past them.
    for (cx, cz) in [
        (16, 16),
        (128 * 3 + 16, 16 - 128 * 5),
        (16 - 128 * 7, 256 + 16),
    ] {
        let (min, max) = ([cx * 16 - 64, cz * 16 - 64], [cx * 16 + 80, cz * 16 + 80]);
        let maps = Maps::with_layers(maps_seed(SEED));
        let gen = WorldGen::with_maps(SEED, maps.clone());
        assert!(!maps.ready(min, max, 1));
        // Wider cells show no ore.
        gen.prepare(min, max, 8);
        assert!(maps.ready(min, max, 8) && !maps.ready(min, max, 1));
        let (lo, hi) = Squares::area(min, max);
        assert!(!maps.land_ready(lo, hi, 8), "the land the ore reads");
        gen.prepare(min, max, 1);
        assert!(maps.ready(min, max, 1) && maps.land_ready(lo, hi, 8));
        let before = maps.made_by_others();
        for k in 0..12 {
            let mut open = gen.open().expect("a world with layers");
            fill(&l, [cx * 16, 48 - 16 * k, cz * 16], &mut open);
        }
        assert_eq!(maps.made_by_others(), before, "{cx}, {cz}");

        // The game's maps, until the layers are on: a chunk prepares its own land.
        let maps = Maps::with_canyons(maps_seed(SEED));
        let gen = WorldGen::with_maps(SEED, maps.clone());
        assert!(gen.open().is_none());
        gen.prepare(min, max, 1);
        assert!(maps.ready(min, max, 1), "nothing more is waited for");
        assert!(!maps.ready(lo, hi, 1), "the land the ore would read");
    }
}

/// With its ore a chunk makes some 40 corners, not all 125 it could reach, and
/// asks the ground of the few columns where a cluster near it can lie.
#[test]
fn a_chunk_with_ore_makes_few_corners() {
    let l = layers(1000);
    let columns_read = std::cell::Cell::new(0);
    let squares = Squares::default();
    let read = |x: i32, z: i32| {
        let of_the_lattice = x % 32 == 0 && z % 32 == 0;
        columns_read.set(columns_read.get() + u32::from(!of_the_lattice));
        100
    };
    let (mut all, mut most) = (0, 0);
    const CHUNKS: i64 = 400;
    for i in 0..CHUNKS {
        let (x, z) = columns(hash(1000, i, 77));
        let origin = [x & !15, -16 * (i as i32 % 60), z & !15];
        let before = MADE.get();
        fill(&l, origin, &mut Open::new(&squares, read));
        let corners = MADE.get() - before;
        all += corners;
        most = most.max(corners);
    }
    let each = [all, columns_read.get()].map(|n| f64::from(n) / CHUNKS as f64);
    eprintln!("{each:?}, at most {most} corners");
    assert!(
        (30.0..48.0).contains(&each[0]),
        "{} corners a chunk",
        each[0]
    );
    assert!((1.0..4.0).contains(&each[1]), "{} columns a chunk", each[1]);
    assert!(most <= 80, "{most} corners");
}

/// The most a river's bed or its banks lie under the ground without the rivers,
/// which the ore measures from (`docs/ROCK_LAYERS.md` §1.5), blocks: 14 was the most
/// that was found before the mountains of #357, 33 with them: a river
/// cuts a gorge through a hard layer in its way. For land without lakes, whose floors lie far deeper under it.
const RIVERS_CUT: i32 = 40;

/// **The ground lies nowhere more than [`RIVERS_CUT`] below the height the ore goes
/// by**: beside the deepest cut that was found, in rivers all over three worlds,
/// and in two canyons. None of these worlds has lakes.
#[test]
fn no_river_lies_far_under_the_height_the_ore_goes_by() {
    let (mut deepest, mut cut) = (0, 0);
    let mut look = |gen: &WorldGen, [x0, z0]: [i32; 2], step: i32| {
        let tile = gen.tiled([x0, z0], [x0 + 255, z0 + 255]);
        let side = 256 / step;
        for i in 0..side * side {
            let (x, z) = (x0 + i % side * step, z0 + i / side * step);
            let under = tile.height_without_rivers(x, z) - tile.surface_height(x, z);
            if under > deepest {
                eprintln!("{under} blocks at {x}, {z}");
            }
            deepest = deepest.max(under);
            cut += usize::from(under > 0);
        }
    };
    let world = |seed: u64| WorldGen::with_maps(seed, Maps::with_layers(maps_seed(seed)));
    let gen = world(42);
    for k in 0..9 {
        let square = [76_867 + 256 * (k % 3 - 1), 105_553 + 256 * (k / 3 - 1)];
        look(&gen, square.map(|v| v - 128), 1);
    }
    for seed in SEEDS {
        let gen = world(seed);
        for i in 0..60 {
            let h = hash(seed, i / 15, 3);
            let at = |h: u64| (h & 0x7_ffff) as i32 - 262_144;
            let [i, j] = [i % 15 % 4, i % 15 / 4].map(|v| 256 * v as i32);
            look(&gen, [at(h) + i, at(h >> 32) + j], 4);
        }
    }
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture_with_layers(kind);
        for [x, z] in f.wall_points(8) {
            look(&f.gen(), [x - 128, z - 128], 4);
        }
    }
    assert!(cut > 20_000, "{cut} columns cut by a river");
    assert!((14..=RIVERS_CUT).contains(&deepest), "{deepest} at most");
}

/// **A canyon is open**: rock beside its walls is as near the open as the wall
/// is, hundreds of blocks under the land's top or not, so the clusters that show
/// in a wall are small ones.
#[test]
fn the_rock_beside_a_canyons_wall_is_near_the_open() {
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture_with_layers(kind);
        let gen = f.gen();
        let mut open = gen.open().expect("a world with layers");
        let (mut beside, mut far_down, mut most) = (0, 0, 0);
        for [px, pz] in f.wall_points(40) {
            // At the height of the wall here, in the rock round it.
            let y = gen.surface_height(px, pz);
            for k in 0..12 {
                let h = hash(4000, k, i64::from(px));
                let [x, z] = [px + (h & 63) as i32 - 32, pz + (h >> 32 & 63) as i32 - 32];
                let ground = open.ground(x, z);
                if ground <= y {
                    continue;
                }
                let found = open.distance([x, y, z], ground);
                // The nearest column this low, looked for block by block; the
                // lattice finds one a step farther at most.
                let away = |dx: i32, dz: i32| dx * dx + dz * dz;
                let nearest = (0..101 * 101)
                    .map(|i| [i % 101 - 50, i / 101 - 50])
                    .filter(|[dx, dz]| gen.height_without_rivers(x + dx, z + dz) <= y)
                    .map(|[dx, dz]| away(dx, dz))
                    .min()
                    .expect("the wall");
                let nearest = i64::from(nearest).isqrt();
                assert!(found <= nearest + 40, "{kind:?}: {found} of {nearest}");
                most = most.max(found - nearest);
                beside += 1;
                far_down += usize::from(i64::from(ground - y) > 2 * found);
            }
        }
        eprintln!("{kind:?}: {beside} places, {far_down} far under the top, {most} farther");
        assert!(beside > 150, "{kind:?}: {beside} places");
        assert!(far_down > 20, "{kind:?}: {far_down} far under the top");
    }
}

/// **Asking for the ore does not move the ground**: a job's own reading of the
/// canyons keeps the first ground a column is asked with, so the ground without
/// rivers may not go through it.
#[test]
fn a_job_that_asked_for_its_ore_has_the_same_ground() {
    let mut differ = 0;
    for kind in [Kind::Wide, Kind::Narrow] {
        let f = fixture_with_layers(kind);
        for [px, pz] in f.floor_points(12) {
            let (lo, hi) = ([px - 24, pz - 24], [px + 24, pz + 24]);
            let (job, untouched) = (f.gen().tiled(lo, hi), f.gen().tiled(lo, hi));
            let columns = || (lo[0]..=hi[0]).flat_map(|x| (lo[1]..=hi[1]).map(move |z| (x, z)));
            let without: Vec<i32> = columns()
                .map(|(x, z)| job.height_without_rivers(x, z))
                .collect();
            for ((x, z), without) in columns().zip(without) {
                let ground = job.surface_height(x, z);
                assert_eq!(ground, untouched.surface_height(x, z), "{x}, {z}");
                differ += usize::from(ground != without);
            }
        }
    }
    assert!(differ > 1000, "{differ} columns cut by a river");
}

/// Pinned: a change here moves the ore of every world with layers.
#[test]
fn the_ore_of_100_chunks_is_pinned() {
    let hills = |x: i32, z: i32| 40 + (x.rem_euclid(600) - 300).abs() / 2 + z.rem_euclid(97) / 8;
    let (mut sum, mut blocks) = (0, 0);
    for seed in [1000u64, 2000] {
        let l = layers(seed);
        let squares = Squares::default();
        let mut open = Open::new(&squares, hills);
        for i in 0..50 {
            let (x, z) = columns(hash(seed, i, 96));
            let origin = [x & !15, 32 - 16 * i as i32, z & !15];
            let (beds, ore) = fill(&l, origin, &mut open);
            for (at, _) in ore.iter().enumerate().filter(|(_, ore)| **ore) {
                sum = hash(sum, at as i64, i64::from(beds[at].rock));
                blocks += 1;
            }
        }
    }
    assert_eq!((blocks, sum), (3692, 0x83b7_2eff_dada_9d28), "{sum:#x}");
}
