//! The rock layers are behind a switch (`docs/ROCK_LAYERS.md` §6), and until it is
//! turned the world is what it was, block for block.

use std::path::Path;

use cubara_voxel::{BlockId, BlockRegistry, OreRegistry, StructureRegistry};
use cubara_world::map::maps::Maps;
use cubara_world::{maps_seed, TerrainBlocks, WorldGen};

/// The FNV hash of bytes.
fn hash(mut sum: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        sum = (sum ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
    }
    sum
}

/// **Not one block changes**: chunks with their caves, their iron and their trees,
/// each block of them asked alone, and nodes of every coarse level, on plain land
/// and round a canyon's rivers, held to what was recorded before the layers were in
/// the world (at 64926875). Blocks go by their names, so a new one moves nothing.
///
/// **Two sums for each land**: the blocks themselves, which a saved world is made of
/// and which may only move with `WORLDGEN_VERSION`, and the cells of the coarse levels,
/// which are drawn from afar and kept nowhere.
#[test]
fn without_the_switch_not_one_block_changes_on_every_system() {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let registry = BlockRegistry::load(&assets.join("blocks")).expect("blocks");
    let ores = OreRegistry::load(&assets.join("ores")).expect("ores");
    let trees = StructureRegistry::load(&assets.join("structures")).expect("structures");
    let blocks = TerrainBlocks::from_registry(&registry)
        .with_ores(&ores, &registry)
        .with_oak(&trees, &registry);
    let name = |block: Option<BlockId>| {
        let name = block.and_then(|block| registry.name_of(block));
        name.unwrap_or("cubara:air").to_string()
    };
    let mut got = Vec::new();
    for (seed, cell) in [(maps_seed(4000), Some((0, -2))), (1000, None)] {
        let maps = Maps::with_canyons(maps_seed(seed));
        let gen = WorldGen::with_maps(seed, maps.clone());
        let mut columns = Vec::new();
        if let Some((ci, cj)) = cell {
            let plan = maps.canyon_cell(ci, cj).expect("maps with canyons");
            let walls = maps.canyon_walls(&plan, 0);
            let trunk: Vec<_> = walls.pieces().iter().filter(|p| p.trunk).collect();
            for k in 0..6 {
                let point = walls.points_of(trunk[k * trunk.len() / 6])[0];
                // On its floor, on a wall or behind it, and far out on the land.
                for aside in [0, 60, 400] {
                    columns.push([point.x as i32 + aside, point.z as i32]);
                }
            }
        } else {
            columns.extend((0..12).map(|k| [k * 1789, k * -2741]));
        }
        let (mut sum, mut coarse) = (0xcbf2_9ce4_8422_2325, 0xcbf2_9ce4_8422_2325);
        let (mut rock, mut iron) = (0, 0);
        for (k, [x, z]) in columns.into_iter().enumerate() {
            let top = gen.surface_height(x, z);
            // At the surface, under it, and where the iron is.
            for y in [top - 4, top - 40, 8] {
                let origin = [x, y, z].map(|v| v.div_euclid(16) * 16);
                let chunk = gen.generate(origin, 1, blocks);
                for i in 0..16 * 16 * 16 {
                    let at = [i % 16, i / 16 % 16, i / 256];
                    let block = name(Some(chunk.get(at[0], at[1], at[2])));
                    sum = hash(sum, block.as_bytes());
                    rock += usize::from(block.contains("rock_"));
                    iron += usize::from(block == "cubara:iron_ore");
                    if i % 7 == 0 {
                        let [x, y, z] = std::array::from_fn(|a| origin[a] + at[a] as i32);
                        let alone = gen.block_at(x, y, z, blocks);
                        sum = hash(sum, name(alone).as_bytes());
                    }
                }
            }
            let (step, v) = [(2, 1), (4, 1), (8, 2)][k % 3];
            let origin = [x, top, z].map(|v| v.div_euclid(16 * step) * 16 * step);
            let node = gen.generate_aniso(origin, step, v, blocks);
            let [nx, ny, nz] = node.dims();
            for i in 0..nx * ny * nz {
                let block = Some(node.get(i % nx, i / nx % ny, i / (nx * ny)));
                coarse = hash(coarse, name(block).as_bytes());
            }
        }
        eprintln!("{seed}: blocks {sum:#x}, coarse {coarse:#x}, {rock} of a canyon's rock, {iron} of iron");
        got.push([sum, coarse]);
        assert_eq!(rock > 1000, cell.is_some(), "{rock}");
        assert!(iron > 100, "{iron}");
    }
    assert_eq!(
        got,
        // What moved the blocks: the caves along cracks (`WORLDGEN_VERSION` 16, #535), and
        // in the canyon's land the banks of its rivers, a block higher at most since they
        // are rounded after the canyon's lift alone (17, #348). These maps have no floors in
        // their canyons and no mountains of #357, and the other land has no canyon.
        // What moved the coarse cells alone: a cliff's edge keeps its rock from afar
        // (#348, #365), 4,162 of the 409,600 cells here, each in a wall under its top:
        // grass before (31 of them soil or rock), now the rock or soil that shows there.
        // What moved both sums with the ten lands (`WORLDGEN_VERSION` 19, #365) is iron
        // alone: it lies at every height, no coarse cell is ore, and a canyon's coloured
        // rock holds none. With those three taken back the sums before it come out, to
        // the bit (run so, 2026-12).
        [
            [0x20dd_529e_5246_cc91, 0x17b8_e633_38df_b5b5],
            [0x901a_adf3_12e3_ac30, 0x46ce_dae1_53c2_90d2],
        ],
        "the world changed"
    );
}
