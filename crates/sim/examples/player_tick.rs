//! What one player's tick costs, by where the player is (#572).
//!
//! ```text
//! cargo run --release -p cubara-sim --example player_tick
//! ```
//!
//! `Sim::tick` for one player on the game's world, at four places: dry land out
//! of every river's reach, a river's bank, water a block deep, and the deepest
//! water near the bank. At each, 3,000 ticks standing still and 3,000 walking
//! in a slow circle, after 600 that are not counted: the median, the 99th
//! percentile and the slowest tick, in microseconds.

use std::path::Path;
use std::time::Instant;

use cubara_sim::{InputFrame, Player, PlayerId, PlayerInputs, Sim, SENSITIVITY_PER_PIXEL};
use cubara_voxel::{Angle, BlockRegistry, FixedVec3, OreRegistry, StructureRegistry};
use cubara_world::{TerrainBlocks, World};

const UNCOUNTED: usize = 600;
const TICKS: usize = 3_000;

fn ticks(world: &mut World, blocks: TerrainBlocks, at: (i32, i32), input: InputFrame) -> String {
    let y = world.surface_height(at.0, at.1);
    let eye = [at.0 as f32 + 0.5, y as f32 + 3.0, at.1 as f32 + 0.5];
    let mut player = Player::new(FixedVec3::from_f32(eye), Angle::ZERO, Angle::ZERO);
    // A creative player takes no fall damage: a walk off a ledge stays here.
    player.set_creative(true);
    let mut sim = Sim::new(7, player);
    let inputs = PlayerInputs::one(PlayerId::LOCAL, input);
    let mut us: Vec<f64> = (0..UNCOUNTED + TICKS)
        .map(|_| {
            let t = Instant::now();
            sim.tick(world, &inputs, blocks);
            t.elapsed().as_secs_f64() * 1e6
        })
        .skip(UNCOUNTED)
        .collect();
    us.sort_by(f64::total_cmp);
    let end = sim.player(PlayerId::LOCAL).pos.to_f32();
    format!(
        "median {:8.1}  p99 {:8.1}  slowest {:8.1}  (ends at {:.0}, {:.0}, {:.0})",
        us[TICKS / 2],
        us[TICKS * 99 / 100],
        us[TICKS - 1],
        end[0],
        end[1],
        end[2]
    )
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let registry = BlockRegistry::load(&root.join("assets/blocks")).expect("blocks");
    let structures = StructureRegistry::load(&root.join("assets/structures")).expect("structures");
    let ores = OreRegistry::load(&root.join("assets/ores")).expect("ores");
    let blocks = TerrainBlocks::from_registry(&registry)
        .with_oak(&structures, &registry)
        .with_ores(&ores, &registry);
    let mut world = World::new();

    // Blocks of water over the ground of a column.
    let depth = |world: &World, x: i32, z: i32| {
        let ground = world.surface_height(x, z);
        (1..64)
            .take_while(|h| world.block_at(x, ground + h, z, blocks) == blocks.water)
            .count()
    };
    // Round the wide river of the river costs (`river_cost`).
    let near: Vec<(i32, i32, usize)> = (-48..=48)
        .flat_map(|j| (-48..=48).map(move |i| (1862 + i, -962 + j)))
        .map(|(x, z)| (x, z, depth(&world, x, z)))
        .collect();
    let wet: std::collections::HashSet<(i32, i32)> = near
        .iter()
        .filter(|c| c.2 > 0)
        .map(|c| (c.0, c.1))
        .collect();
    let bank = near
        .iter()
        .find(|c| c.2 == 0 && wet.contains(&(c.0 + 1, c.1)))
        .expect("a bank");
    let wade = near
        .iter()
        .find(|c| c.2 == 1)
        .or(near.iter().find(|c| c.2 > 0));
    let wade = wade.expect("water to wade in");
    let swim = near.iter().max_by_key(|c| c.2).expect("deep water");

    let walk = InputFrame {
        move_axes: [0.0, 0.0, 1.0],
        look_delta: [Angle::from_raw(2 * SENSITIVITY_PER_PIXEL), Angle::ZERO],
        ..InputFrame::default()
    };
    for (name, x, z, deep) in [
        ("dry", 5440, 6080, 0),
        ("bank", bank.0, bank.1, bank.2),
        ("wade", wade.0, wade.1, wade.2),
        ("swim", swim.0, swim.1, swim.2),
    ] {
        println!("{name} ({x}, {z}), {deep} blocks of water, us a tick:");
        println!(
            "  still {}",
            ticks(&mut world, blocks, (x, z), InputFrame::default())
        );
        println!("  walks {}", ticks(&mut world, blocks, (x, z), walk));
    }
}
