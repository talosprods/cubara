//! What the lands' ground costs (`docs/BIOMES.md` §11), part by part: the world with
//! the lands on against the same world, on the same maps, with nothing worn
//! (`WorldGen::without_grounds`). For a release build.

use std::collections::BTreeSet;
use std::hint::black_box;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use cubara_voxel::{BlockRegistry, StructureRegistry};
use cubara_world::biome::Surfaces;
use cubara_world::climate::ClimateView;
use cubara_world::far::{self, PatchKey, WithTrees, PATCH_QUADS};
use cubara_world::node::NodeKey;
use cubara_world::places;
use cubara_world::{TerrainBlocks, WorldGen, SEA_LEVEL};

/// The median of seven passes of `f` after one to warm up, in microseconds.
fn time(f: impl Fn()) -> f64 {
    f();
    let mut took: Vec<f64> = (0..7)
        .map(|_| {
            let from = Instant::now();
            f();
            from.elapsed().as_nanos() as f64 / 1e3
        })
        .collect();
    took.sort_by(f64::total_cmp);
    took[3]
}

/// One part of a table: its name, and what it asks of a generator.
type Part<'a> = (&'a str, &'a dyn Fn(&WorldGen));

/// Prints `name | without | with | the grounds'` for each part, `per` a pass.
fn table(parts: &[Part], bare: &WorldGen, on: &WorldGen, per: f64) {
    println!("| part | without | with | the grounds' |\n|---|--:|--:|--:|");
    for (name, part) in parts {
        let [without, with] = [bare, on].map(|gen| time(|| part(gen)) / per);
        println!(
            "| {name} | {without:.1} | {with:.1} | {:.1} |",
            with - without
        );
    }
}

/// `climate_map -- cost`.
pub fn print(seed: u64) {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let registry = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let trees = StructureRegistry::load(&assets.join("structures")).expect("assets/structures");
    let blocks = TerrainBlocks::from_registry(&registry).with_oak(&trees, &registry);
    let surfaces = Surfaces::load(&assets, &registry).expect("surfaces");
    let on = WorldGen::new(seed).with_biomes(Arc::new(surfaces));
    let bare = on.without_grounds();
    let at = |eye: Option<places::Eye>| {
        let [x, _, z] = eye.expect("the place").at;
        [x as i32, z as i32]
    };
    let level = (0..)
        .map(|k| [k * 512, 20_000])
        .find(|&[x, z]| {
            let y = |a, b| on.surface_height(x + a, z + b);
            let corners = [y(0, 0), y(128, 0), y(0, 128), y(128, 128)];
            let (lo, hi) = (corners.iter().min(), corners.iter().max());
            lo.is_some_and(|&lo| lo > SEA_LEVEL + 12 && hi.is_some_and(|&hi| hi - lo < 24))
        })
        .expect("level land");
    let grounds = [
        ("level land", level),
        ("a border", at(places::biome_border(&on))),
        ("a beach", at(places::beach(&on).map(|(from, _)| from))),
        ("a bare flank", at(places::bare_flank(&on))),
    ];
    for (name, place) in grounds {
        chunks(name, place, &bare, &on, blocks);
    }
    let rivers = places::rivers_by_land(&on);
    for (land, place) in &rivers {
        let names = on.surfaces().expect("biomes").names();
        let name = format!("a river in {}", names[usize::from(*land)]);
        chunks(&name, *place, &bare, &on, blocks);
    }
    for (name, place) in [grounds[0], grounds[3]] {
        for level in [1, 3, 4, 5, 7, 9, 12] {
            patch(name, place, level, &bare, &on, blocks);
        }
    }
    let square = |gen: &WorldGen| {
        let square = 5 * 4_096;
        ClimateView::over(gen.maps(), [square; 2], [square + 4_095; 2])
    };
    let made = time(|| {
        black_box(square(&on));
    });
    println!("\na kept square of the climate: {:.2} ms", made / 1e3);
}

/// The 64 chunks round a place, each at the surface of its middle.
fn chunks(name: &str, [x, z]: [i32; 2], bare: &WorldGen, on: &WorldGen, blocks: TerrainBlocks) {
    let origins: Vec<[i32; 3]> = (0..64)
        .map(|k| [x + (k % 8 - 4) * 16, z + (k / 8 - 4) * 16].map(|v| v.div_euclid(16) * 16))
        .map(|[x, z]| [x, on.surface_height(x + 8, z + 8).div_euclid(16) * 16, z])
        .collect();
    let each = |f: &dyn Fn([i32; 3])| origins.iter().for_each(|&o| f(o));
    let one = origins
        .iter()
        .filter(|&&o| on.chunk_wears(o).into_iter().collect::<BTreeSet<_>>().len() == 1);
    println!(
        "\n{name} ({x}, {z}), microseconds a chunk; one ground in {} of 64\n",
        one.count()
    );
    let tile = |gen: &WorldGen, [x, _, z]: [i32; 3]| gen.tiled([x - 1, z - 1], [x + 16, z + 16]);
    let columns = |gen: &WorldGen, from: i32, side: i32| {
        each(&|o| {
            let tile = tile(gen, o);
            for i in 0..side * side {
                let (x, z) = (o[0] + from + i % side, o[2] + from + i / side);
                black_box(tile.surface_height(x, z));
            }
        })
    };
    let node = |gen: &WorldGen, level: u32| {
        // Four a pass: the nodes of a level over the place, and one beside it each way.
        for k in 0..4 {
            let side = 16 << level;
            let (x, z) = (x + k % 2 * side, z + k / 2 * side);
            let at = [x, on.surface_height(x, z), z].map(|v| v.div_euclid(side));
            let node = NodeKey { level, pos: at };
            black_box(gen.generate_aniso(
                node.world_origin(),
                node.extent_chunks(),
                node.cell_height_blocks(),
                blocks,
            ));
        }
    };
    let parts: [Part; 6] = [
        ("its tile", &|gen| {
            each(&|o| {
                black_box(tile(gen, o));
            })
        }),
        ("the tile and 256 grounds", &|gen| columns(gen, 0, 16)),
        ("the tile and 324 grounds", &|gen| columns(gen, -1, 18)),
        ("its columns and what they wear", &|gen| {
            each(&|o| {
                black_box(gen.chunk_wears(o));
            })
        }),
        ("the chunk", &|gen| {
            each(&|o| {
                black_box(gen.generate(o, 1, blocks));
            })
        }),
        ("the trees of the nine chunks round it", &|gen| {
            each(&|o| {
                let [cx, _, cz] = o.map(|v| v.div_euclid(16));
                for k in 0..9 {
                    black_box(gen.tree_site(cx + k % 3 - 1, cz + k / 3 - 1, blocks));
                }
            })
        }),
    ];
    table(&parts, bare, on, 64.0);
    println!();
    let nodes: [Part; 3] = [
        ("a node of level 1", &|gen| node(gen, 1)),
        ("a node of level 2", &|gen| node(gen, 2)),
        ("a node of level 3", &|gen| node(gen, 3)),
    ];
    table(&nodes, bare, on, 4.0);
}

/// One far patch of `level` over a place.
fn patch(
    name: &str,
    [x, z]: [i32; 2],
    level: u32,
    bare: &WorldGen,
    on: &WorldGen,
    blocks: TerrainBlocks,
) {
    let quads = PATCH_QUADS as i32;
    let side = quads << level;
    let key = PatchKey::new(level, x.div_euclid(side), z.div_euclid(side));
    let q = key.quad() as i32;
    let [ox, oz] = key.origin().map(|v| v as i32);
    let m = (q / 2 + 200).max(q);
    let area = |gen: &WorldGen| {
        let (lo, hi) = (-q - m, (quads + 2) * q + m);
        gen.lod(q, [ox + lo, oz + lo], [ox + hi, oz + hi])
    };
    let each = |f: &dyn Fn(i32, i32)| {
        for k in 0..quads * quads {
            f(k % quads, k / quads);
        }
    };
    let samples = if q <= 8 { q } else { 4 };
    let faces = if q <= 16 { 4 } else { 2 };
    let views = [bare, on].map(area);
    let made = |gen: &WorldGen| &views[usize::from(gen.surfaces().is_some())];
    println!("\n{name}, a far patch of level {level}, microseconds\n");
    let parts: [Part; 6] = [
        ("its generator", &|gen| {
            black_box(area(gen));
        }),
        ("its tops", &|gen| {
            each(&|i, j| {
                black_box(far::quad_water(made(gen), key, i, j));
            })
        }),
        ("what they wear", &|gen| {
            each(&|i, j| {
                let (x, z) = (ox + i * q, oz + j * q);
                black_box(made(gen).top_wears(x, z, q, samples, 100, None));
            })
        }),
        ("its faces' mix", &|gen| {
            each(&|i, j| {
                let (x, z) = (ox + i * q, oz + j * q);
                black_box(made(gen).ground_faces(x, z, q, faces));
            })
        }),
        ("the patch", &|gen| {
            black_box(far::generate(gen, key));
        }),
        ("the patch with its trees", &|gen| {
            let with = WithTrees {
                blocks,
                up_to_level: 5,
            };
            black_box(far::generate_with(gen, key, Some(with)));
        }),
    ];
    table(&parts, bare, on, 1.0);
}
