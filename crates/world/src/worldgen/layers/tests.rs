//! What must hold of the rock layers (`docs/ROCK_LAYERS.md` §7, PR 1).
//!
//! The numbers in these tests are the design's, measured before this code with a
//! program of its own: where one comes out different, the rule was read
//! differently.

use std::collections::BTreeSet;

use cubara_voxel::rock::{DECK, ROCKS};
use cubara_voxel::Chunk;

use super::beds::Boundary;
use super::cell::Corners;
use super::winding::Corner;
use super::{Bed, Layers, NUMBERS};
use crate::worldgen::map::hashing::{hash, ASKED};
use crate::worldgen::map::rock::Stack;
use crate::worldgen::rock_height;

const SEEDS: [u64; 3] = [1000, 2000, 3000];

pub(super) fn layers(seed: u64) -> Layers {
    Layers::new(&Stack::new(seed, false), seed)
}

/// The boundaries between two heights in the stack, 1/256 block, from the bottom
/// up.
fn boundaries(layers: &Layers, from: i64, to: i64) -> Vec<Boundary> {
    let down = layers.beds.down_from(to);
    let mut all: Vec<Boundary> = down.take_while(|b| b.at >= from).collect();
    all.reverse();
    all
}

/// The first boundary of each bed: without the lenses'.
fn beds(boundaries: &[Boundary]) -> Vec<Boundary> {
    let bed = |b: &&Boundary| b.bed.boundary % NUMBERS == 0;
    boundaries.iter().filter(bed).copied().collect()
}

/// Two places within 32,768 blocks of the middle of the world.
pub(super) fn columns(h: u64) -> (i32, i32) {
    let at = |h: u64| (h & 0xffff) as i32 - 32_768;
    (at(h), at(h >> 32))
}

/// The table's own ends in the stack, 1/256 block, and a page's height.
fn table(seed: u64) -> (i64, i64) {
    let stack = Stack::new(seed, false);
    let edges = stack.band_edges();
    (edges[0], edges[edges.len() - 1])
}
const PAGE: i64 = 383_901;

#[test]
fn the_places_the_design_names_are_the_same_on_every_system() {
    let l = layers(1000);
    let corner = Corner::at(1000, [96, 64, -200]);
    assert_eq!((corner.drop, corner.shifts), (17_117, [-34, -551, 517]));
    for (block, rock) in [
        ([100, 64, -200], "cubara:rock_1"),
        ([-4096, -500, 12_345], "cubara:rock_4"),
        ([77_777, -3000, -1234], "cubara:rock_2"),
        ([5, -20_000, 5], "cubara:rock_6"),
    ] {
        let [x, y, z] = block;
        assert_eq!(ROCKS[l.rock_at(x, y, z)].block, rock, "{block:?}");
    }
}

/// **A chunk, a block alone and a block asked in a larger job give one answer**,
/// in the table, in the pages and across their edges.
#[test]
fn a_block_is_in_the_same_layer_from_every_question() {
    let (mut whole, mut chunks) = (0, 0);
    for seed in [1000u64, 2000] {
        let l = layers(seed);
        let mut origins: Vec<[i32; 3]> = (0..40)
            .map(|i| {
                let h = hash(seed, i, 78);
                let (x, z) = columns(h);
                let deep = (h >> 16 & 0x7ff) as i32;
                [x & !15, -deep & !15, z & !15]
            })
            .collect();
        // Where the stack passes from the table to a page, and from one page to
        // the next, in a column of chunks.
        let (bottom, top) = table(seed);
        for edge in [bottom - PAGE, bottom, top, top + PAGE] {
            let (x, z) = columns(hash(seed, edge, 79));
            let near = |y: i32| (l.bed_at(x, y, z).1 - edge).abs();
            let y = (-12_000..14_000).step_by(16).min_by_key(|&y| near(y));
            let y = y.expect("heights");
            assert!(near(y) < 32 * 256, "seed {seed}: no block near {edge}");
            origins.extend([y - 16, y, y + 16].map(|y| [x & !15, y & !15, z & !15]));
        }
        let mut beds = [Bed::default(); Chunk::VOLUME];
        for origin in origins {
            let highest = origin.map(|v| v + 15);
            let mut chunk = Corners::new(&l, origin, highest);
            chunk.fill_chunk(origin, &mut beds);
            whole += chunk.whole;
            chunks += 1;
            let mut asked = [Bed::default(); Chunk::VOLUME];
            l.fill(origin, &mut asked);
            assert!(asked == beds, "{origin:?}");
            let mut larger = Corners::new(&l, origin.map(|v| v - 9), highest.map(|v| v + 9));
            for (i, bed) in beds.iter().enumerate() {
                let step = [i % 16, i / 16 % 16, i / 256];
                let block = std::array::from_fn(|a| origin[a] + step[a] as i32);
                let alone = l.bed_at(block[0], block[1], block[2]);
                assert_eq!(alone.0, *bed, "seed {seed}, {block:?}");
                assert_eq!(larger.bed_at(block), alone, "seed {seed}, {block:?}");
            }
        }
    }
    // Both ways through a cell were taken: whole, and block by block.
    let rows = 8 * chunks - whole;
    assert!(whole > 100 && rows > 100, "{whole} whole, {rows} by rows");
}

/// Three cells in ten are one bed and taken whole, and a row of the others goes by
/// the few boundaries near its cell, not by all that could be: what a chunk costs.
#[test]
fn a_chunk_goes_by_few_boundaries() {
    const CHUNKS: usize = 600;
    for seed in SEEDS {
        let l = layers(seed);
        let (mut whole, mut looked_at) = (0, 0);
        let mut beds = [Bed::default(); Chunk::VOLUME];
        for i in 0..CHUNKS as i64 {
            let h = hash(seed, i, 77);
            let (x, z) = columns(h);
            let origin = [x & !15, -((h >> 16 & 0x7ff) as i32) & !15, z & !15];
            let mut chunk = Corners::new(&l, origin, origin.map(|v| v + 15));
            chunk.fill_chunk(origin, &mut beds);
            whole += chunk.whole;
            looked_at += chunk.looked_at;
        }
        let share = whole as f64 / (8 * CHUNKS) as f64;
        assert!((0.25..0.45).contains(&share), "{seed}: {share} whole");
        let each = looked_at as f64 / (64 * (8 * CHUNKS - whole)) as f64;
        assert!((1.0..3.0).contains(&each), "{seed}: {each} a row");
    }
}

/// The table is the stack it was given, to the bit: the edges of a canyon's
/// bands are the edges of its beds. The stack is of another seed than the rest,
/// so a table made again from the seed would differ.
#[test]
fn the_beds_keep_the_canyons_band_edges_on_every_system() {
    for (seed, count, pinned) in [
        (1000u64, 723, 0x1ef6_6c03_6b09_3720u64),
        (2000, 716, 0x4e57_665b_5236_35f1),
    ] {
        let stack = Stack::new(seed, false);
        let l = Layers::new(&stack, seed + 1);
        let edges = stack.band_edges();
        let (bottom, top) = (edges[0], edges[edges.len() - 1]);
        assert_eq!(edges.len() - 1, count, "seed {seed}");
        // Pinned to the bit: the beds go by them, and so do the canyons.
        let all = edges.iter().fold(0, |sum, &edge| hash(sum, edge, 0));
        assert_eq!(all, pinned, "seed {seed}: {all:#x}");
        let laid = beds(&boundaries(&l, bottom, top - 1));
        assert_eq!(laid.len(), count);
        for (k, bed) in laid.iter().enumerate() {
            assert_eq!(bed.bed.boundary, NUMBERS * k as i32);
            let (from, to, _) = stack.band_at(bed.at);
            assert_eq!((from, to), (edges[k], edges[k + 1]));
            assert_eq!(bed.at, from, "seed {seed}, bed {k}");
            assert_eq!(
                bed.edge(&[0; 3]),
                from,
                "a bed's own boundary is not opened"
            );
        }
        // The first page lies right on it, and one right under it.
        let on = beds(&boundaries(&l, top, top));
        assert_eq!(on.len(), 1);
        assert_eq!(on[0].bed.boundary, NUMBERS * count as i32);
        let under = beds(&boundaries(&l, bottom - 45 * 256, bottom - 1));
        assert_eq!(under[under.len() - 1].bed.boundary, -NUMBERS);
    }
}

/// Any three beds in a row differ, within a deck, across two, and across the
/// edges of the table and the pages; and every deck still holds the cards of the
/// table of rocks. A lens is never of its bed's rock.
#[test]
fn three_beds_in_a_row_differ() {
    for seed in (0..40).map(|k| 1000 * k) {
        let l = layers(seed);
        let (bottom, top) = table(seed);
        let all = boundaries(&l, bottom - 6 * PAGE, top + 6 * PAGE);
        let laid = beds(&all);
        assert!(laid.len() > 12 * 78 + 600, "{}", laid.len());
        for three in laid.windows(3) {
            let [a, b, c] = [three[0].bed, three[1].bed, three[2].bed];
            assert!(
                a.rock != b.rock && b.rock != c.rock && a.rock != c.rock,
                "seed {seed}: {a:?} {b:?} {c:?}"
            );
        }
        let deck = NUMBERS * DECK as i32;
        let whole = laid
            .iter()
            .position(|b| b.bed.boundary % deck == 0)
            .expect("the first of a deck");
        for cards in laid[whole..].as_chunks::<DECK>().0 {
            for (k, rock) in ROCKS.iter().enumerate() {
                let n = cards.iter().filter(|b| usize::from(b.bed.rock) == k);
                assert_eq!(n.count(), rock.cards, "seed {seed}: {}", rock.block);
            }
        }
        // A bed, its lenses and what lies between them.
        let mut lenses = 0;
        for bed in all.chunk_by(|a, b| {
            a.bed.boundary.div_euclid(NUMBERS) == b.bed.boundary.div_euclid(NUMBERS)
        }) {
            assert_eq!(bed.len() % 2, 1, "a lens has two boundaries");
            for (k, b) in bed.iter().enumerate().skip(1) {
                let own = b.bed.rock == bed[0].bed.rock;
                assert_eq!(own, k % 2 == 0, "seed {seed}: {:?}", b.bed);
            }
            lenses += bed.len() / 2;
        }
        assert!(lenses > laid.len() / 5, "seed {seed}: {lenses} lenses");
    }
}

/// **A bed goes on where a lens in it ends.** There the part above the lens lies
/// straight on the part under it: another boundary, and no edge. The lens is
/// another bed, and so are the beds above and below, whatever their rock.
#[test]
fn a_bed_is_one_bed_above_and_below_a_lens_that_ends() {
    let l = layers(1000);
    let mut closed = 0;
    for i in 0..400 {
        let (x, z) = columns(hash(1000, i, 79));
        let mut column = Corners::new(&l, [x, -900, z], [x, 59, z]);
        let beds: Vec<Bed> = (-900..60).map(|y| column.bed_at([x, y, z]).0).collect();
        for two in beds.windows(2) {
            let [under, over] = [two[0], two[1]];
            let bed = |b: Bed| b.boundary.div_euclid(NUMBERS);
            let one = bed(under) == bed(over) && under.rock == over.rock;
            assert_eq!(under.is_same_bed(over), one, "{under:?} {over:?}");
            closed += usize::from(one && under.boundary != over.boundary);
        }
    }
    assert!(closed > 50, "{closed} lenses that end");
    let bed = |boundary: i32, rock: u8| Bed { boundary, rock };
    assert!(bed(-16, 3).is_same_bed(bed(-14, 3)), "round a lens");
    assert!(!bed(-16, 3).is_same_bed(bed(-15, 4)), "a lens");
    assert!(!bed(-16, 3).is_same_bed(bed(-17, 3)), "the bed below");
    assert!(!bed(0, 3).is_same_bed(bed(-2, 3)), "across bed 0");
}

/// The bedding runs level, slanting and upright, each at least a fifth of it, and
/// some is overturned: weighed by how much rock crosses a place.
#[test]
fn layers_run_every_way() {
    for seed in SEEDS {
        let (mut level, mut slanting, mut upright, mut over) = (0.0, 0.0, 0.0, 0.0);
        for i in 0..20_000 {
            let h = hash(seed, i, 80);
            let (x, z) = ((h & 0xffff) as i64, (h >> 32 & 0xffff) as i64);
            let y = -((h >> 16 & 0x7ff) as i64);
            let height = |x, y, z| y as f64 - f64::from(Corner::at(seed, [x, y, z]).drop) / 256.0;
            let slope = [
                (height(x + 4, y, z) - height(x - 4, y, z)) / 8.0,
                (height(x, y + 4, z) - height(x, y - 4, z)) / 8.0,
                (height(x, y, z + 4) - height(x, y, z - 4)) / 8.0,
            ];
            let steep = slope.iter().map(|v| v * v).sum::<f64>().sqrt();
            // The cosine of the angle between the bed and the level: 30 and 60
            // degrees.
            let cosine = slope[1].abs() / steep;
            if cosine > 0.8660 {
                level += steep;
            } else if cosine > 0.5 {
                slanting += steep;
            } else {
                upright += steep;
            }
            if slope[1] < 0.0 {
                over += steep;
            }
        }
        let all = level + slanting + upright;
        let share = [level, slanting, upright, over].map(|v| 100.0 * v / all);
        assert!(share[..3].iter().all(|&v| v >= 20.0), "{seed}: {share:?}");
        assert!((3.0..12.0).contains(&share[3]), "{seed}: {share:?}");
        // As the design measured it.
        let want = [27.5, 45.0, 27.5, 7.0];
        assert!(
            share.iter().zip(want).all(|(a, b)| (a - b).abs() < 1.1),
            "{seed}: {share:?}"
        );
    }
}

/// Straight down through 400 columns of 960 blocks: a third of the beds is gone
/// where a column passes, and the rocks met are as many and as thick as in the
/// design's table (§1.1).
#[test]
fn layers_thin_out_and_end() {
    for (seed, per_100, median, p90, gone) in [
        (1000u64, 5.0, 11, 39, 35.0),
        (2000, 5.4, 11, 36, 37.0),
        (3000, 5.3, 11, 37, 32.0),
    ] {
        let l = layers(seed);
        let all = boundaries(&l, -8000 * 256, 8000 * 256);
        let place = |b: i32| {
            all.binary_search_by_key(&b, |b| b.bed.boundary)
                .expect("a boundary of the list")
        };
        let (mut runs, mut passed, mut met) = (Vec::new(), 0, 0);
        for i in 0..400 {
            let (x, z) = columns(hash(seed, i, 79));
            let mut column = Corners::new(&l, [x, -900, z], [x, 59, z]);
            let mut seen = BTreeSet::new();
            let (mut rock, mut from) = (None, -900);
            for y in -900..60 {
                let bed = column.bed_at([x, y, z]).0;
                seen.insert(bed.boundary);
                if rock != Some(bed.rock) {
                    // The run the column begins in is cut off, so not counted.
                    if from > -900 {
                        runs.push(y - from);
                    }
                    (rock, from) = (Some(bed.rock), y);
                }
            }
            let ends = [seen.first(), seen.last()].map(|b| place(*b.expect("a bed")));
            passed += ends[1] - ends[0] + 1;
            met += seen.len();
        }
        runs.sort_unstable();
        let at = |q: usize| runs[(runs.len() - 1) * q / 10];
        let gone_here = 100.0 * (1.0 - met as f64 / passed as f64);
        assert!((25.0..42.0).contains(&gone_here), "{seed}: {gone_here}%");
        assert!((gone_here - gone).abs() <= 0.5, "{seed}: {gone_here}%");
        let met_per_100 = runs.len() as f64 / (4.0 * 960.0);
        assert!((met_per_100 - per_100).abs() <= 0.05, "{met_per_100}");
        assert_eq!((at(1), at(5), at(9)), (3, median, p90), "seed {seed}");
    }
}

/// **No bed is under 3 blocks where the lattice says how thick it is**, and none
/// that has the room is left out: at a cell's corner the rule is asked again of
/// every boundary far above and below, without the shortcuts.
#[test]
fn a_bed_has_three_blocks_of_room_under_every_boundary_above_it() {
    let far = 120 * 256;
    let (mut thin, mut crossed) = (0, 0);
    for seed in SEEDS {
        let l = layers(seed);
        for i in 0..20_000 {
            let h = hash(seed, i, 82);
            let (x, z) = columns(h);
            let y = -((h >> 16 & 0x3fff) as i32);
            let block = [x & !7, y & !7, z & !7];
            let corner = Corner::at(seed, block.map(i64::from));
            let height = rock_height(block[1]) - i64::from(corner.drop);
            let (bed, asked) = l.bed_at(block[0], block[1], block[2]);
            assert_eq!(asked, height, "{block:?}");
            // How far the place lies above each boundary, the highest first.
            let near = boundaries(&l, height - far, height + far);
            let over: Vec<(i32, i64)> = near
                .iter()
                .rev()
                .map(|b| (b.bed.boundary, height - b.edge(&corner.shifts)))
                .collect();
            let mut first = None;
            for (k, &(boundary, own)) in over.iter().enumerate() {
                let room = |above: &&(i32, i64)| own - above.1 >= 3 * 256;
                let above = || over[..k].iter().filter(|a| a.1 < 0);
                if own >= 0 && above().all(|a| room(&a)) {
                    first = Some(boundary);
                    break;
                }
                thin += usize::from(own >= 0);
                // The boundary next above is not the lowest above: beds cross.
                let lowest = above().map(|a| a.1).max();
                crossed += usize::from(own >= 0 && above().next_back().map(|a| a.1) != lowest);
            }
            assert_eq!(first, Some(bed.boundary), "seed {seed}, {block:?}");
        }
    }
    // The places are there that the rule is about.
    assert!(thin > 100 && crossed > 20, "{thin} thin, {crossed} crossed");
}

/// Over 500 blocks of height every rock has 0.5 to 1.8 times its mean share,
/// from 3,000 down to -20,000: digging deeper finds no rock of its own.
#[test]
fn no_rock_prefers_a_height() {
    const PLACES: i64 = 4000;
    for seed in SEEDS {
        let l = layers(seed);
        let shares: Vec<[f64; ROCKS.len()]> = (-40..6)
            .map(|step| {
                let from = 500 * step;
                let mut n = [0.0; ROCKS.len()];
                for i in 0..PLACES {
                    let h = hash(seed, i, i64::from(from));
                    let place = |h: u64| (h & 0xf_ffff) as i32 - 524_288;
                    let y = from + ((h >> 20) % 500) as i32;
                    n[l.rock_at(place(h), y, place(h >> 32))] += 1.0 / PLACES as f64;
                }
                n
            })
            .collect();
        for (k, rock) in ROCKS.iter().enumerate() {
            let mean = shares.iter().map(|s| s[k]).sum::<f64>() / shares.len() as f64;
            for (step, share) in (-40..).zip(&shares) {
                let times = share[k] / mean;
                assert!(
                    (0.5..1.8).contains(&times),
                    "seed {seed}: {} has {times:.2} of its share from {}",
                    rock.block,
                    500 * step
                );
            }
            // As its cards say.
            let cards = mean * DECK as f64 / rock.cards as f64;
            assert!((0.8..1.25).contains(&cards), "{}: {cards}", rock.block);
        }
    }
}

/// The beds go on under the table and over it, bed after bed, and a page is the
/// same whoever asks for it first.
#[test]
fn there_is_no_bottom() {
    for seed in SEEDS {
        let l = layers(seed);
        let (bottom, top) = table(seed);
        let laid = beds(&boundaries(&l, bottom - 14 * PAGE, top + 14 * PAGE));
        for two in laid.windows(2) {
            assert_eq!(two[1].bed.boundary - two[0].bed.boundary, NUMBERS);
            let thick = two[1].at - two[0].at;
            assert!((8 * 256..=52 * 256).contains(&thick), "{thick}: {two:?}");
        }
        let at = |bed: i32| {
            let first = laid[0].bed.boundary / NUMBERS;
            laid[(bed - first) as usize].at
        };
        assert_eq!(at(0) - at(-78), PAGE, "a page's height");
        assert_eq!(at(-78) - at(-156), PAGE, "a page's height");
        // Two pages are not one page twice: their beds lie in another order.
        let page = |n: i32| -> Vec<i64> {
            let beds = 78 * n..78 * (n + 1);
            beds.map(|k| at(k + 1) - at(k)).collect()
        };
        assert_ne!(page(-1), page(-2));

        // Asked from below, a page alone, and after the others.
        let other = layers(seed);
        for n in [-14i64, -3, 9, -14, 0] {
            let from = if n < 0 { bottom } else { top } + n * PAGE;
            assert_eq!(
                boundaries(&other, from, from + PAGE - 1),
                boundaries(&l, from, from + PAGE - 1),
                "seed {seed}, page {n}"
            );
        }

        // And in the world: a shaft far down meets bed after bed.
        for deep in [-20_000, -1_000_000] {
            let mut shaft = Corners::new(&l, [5, deep - 999, 5], [5, deep, 5]);
            let met: BTreeSet<i32> = (0..1000)
                .map(|d| shaft.bed_at([5, deep - d, 5]).0.boundary)
                .collect();
            assert!(met.len() > 25, "{} beds at {deep}", met.len());
            assert!(met.iter().all(|&b| b < 0), "the table at {deep}");
        }
    }
}

/// Pinned: a change here moves the rock of every world.
#[test]
fn a_table_of_1000_places_is_pinned() {
    let place = |seed: u64, i: i64| {
        let h = hash(seed, i, 85);
        let at = |h: u64| (h & 0x1f_ffff) as i32 - 1_048_576;
        [at(h), 3000 - (h >> 42) as i32 % 24_000, at(h >> 21)]
    };
    let mut table = Vec::new();
    for seed in [1000u64, 2000] {
        let l = layers(seed);
        let answers = (0..500).map(|i| {
            let [x, y, z] = place(seed, i);
            let (bed, height) = l.bed_at(x, y, z);
            (bed.boundary, bed.rock, height)
        });
        table.extend(answers);
    }
    assert_eq!(
        table[..5],
        [
            (-6495, 1, -5_293_169),
            (1113, 4, -593_083),
            (-1991, 10, -2_507_788),
            (904, 5, -733_518),
            (-1168, 8, -2_004_561),
        ]
    );
    let all = table.iter().fold(0, |sum, &(boundary, rock, height)| {
        hash(sum, i64::from(boundary) << 8 | i64::from(rock), height)
    });
    assert_eq!(all, 0x44b2_e38f_7ffe_c80f, "{all:#x}");
}

/// A chunk reads 27 corners and makes each once: never one a block, nor eight a
/// cell. (The design's budget is 64, with what the ore will ask round it.)
#[test]
fn a_chunk_makes_few_corners() {
    // Five noises of eight hashes: three folds, the roll and the shifts.
    const HASHES: u64 = 5 * 8;
    let l = layers(1000);
    let mut beds = [Bed::default(); Chunk::VOLUME];
    for i in 0..50 {
        let (x, z) = columns(hash(1000, i, 77));
        let origin = [x & !15, -16 * i as i32, z & !15];
        // Once over first: a page of beds not asked before is made of hashes too.
        l.fill(origin, &mut beds);
        let before = ASKED.get();
        l.fill(origin, &mut beds);
        assert_eq!(ASKED.get() - before, 27 * HASHES, "{origin:?}");
    }
}
