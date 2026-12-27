//! What the rocks and ores of `docs/ROCK_LAYERS.md` §4.2 give, through the server's
//! own break and its own furnaces, with the assets the game ships.

use std::collections::BTreeMap;

use cubara_server::Server;
use cubara_sim::{Player, PlayerId};
use cubara_voxel::rock::ROCKS;
use cubara_voxel::{Angle, Chunk, FixedVec3};

/// High enough that nothing is there.
const SKY: i32 = 400;

/// The picks, by their tier.
const PICKS: [&str; 6] = [
    "",
    "cubara:wooden_pick",
    "cubara:stone_pick",
    "cubara:copper_pick",
    "cubara:steel_pick",
    "cubara:diamond_pick",
];

/// A server with the shipped assets and one player in the empty sky.
fn fixture() -> (Server, PlayerId) {
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-rock-fixture"));
    let at = FixedVec3::from_blocks(0, SKY, 0);
    let who = s.sim.join(Player::new(at, Angle::ZERO, Angle::ZERO));
    s.open_view(who);
    (s, who)
}

/// What a player gets who breaks one `block` holding the pick of `tier`: how many of
/// each item, the pick left out. `""` is the bare hand.
fn broken(s: &mut Server, who: PlayerId, block: &str, pick: &str) -> BTreeMap<String, u32> {
    let items = s.items.as_ref().expect("assets").clone();
    let pick = items.id_of(pick);
    let inventory = &mut s.sim.player_mut(who).inventory;
    for slot in 0..cubara_sim::SLOT_COUNT {
        inventory.set_slot(slot, None);
    }
    inventory.set_slot(
        0,
        pick.map(|pick| items.new_stack(pick, 1).expect("a pick")),
    );
    inventory.select(0);
    let blocks = s.blocks_registry.as_deref().expect("assets");
    let id = blocks
        .id_of(block)
        .unwrap_or_else(|| panic!("no block {block}"));
    // Three blocks along the look a player has when made.
    let at = [0, SKY, -3];
    s.set_block(at, id);
    assert_eq!(s.break_looked_at_as(who), Some(at), "{block}");
    let mut got = BTreeMap::new();
    for stack in s.sim.player(who).inventory.slots().flatten() {
        if Some(stack.item()) != pick {
            let name = items.name_of(stack.item()).expect("a name").to_string();
            *got.entry(name).or_insert(0) += u32::from(stack.count());
        }
    }
    got
}

/// **Every ore gives what the table says to the tool it needs, and nothing to the
/// tool one tier lower**; every rock gives cobble to any pick, and nothing to a hand.
/// The table here is the design's, said again: an ore the rocks hold and this does
/// not name is a failure.
#[test]
fn every_ore_drops_what_the_table_says_with_its_tool() {
    let table = [
        ("cubara:coal_ore", 1, "cubara:coal", 1),
        ("cubara:copper_ore", 2, "cubara:raw_copper", 1),
        ("cubara:iron_ore", 2, "cubara:raw_iron", 1),
        ("cubara:gold_ore", 3, "cubara:raw_gold", 1),
        ("cubara:power_ore", 3, "cubara:power_dust", 4),
        ("cubara:diamond_ore", 4, "cubara:diamond", 1),
        ("cubara:emerald_ore", 4, "cubara:emerald", 1),
    ];
    let ores: Vec<_> = ROCKS.iter().filter_map(|rock| rock.ore).collect();
    assert_eq!(ores.len(), table.len());
    let rocks = ROCKS.map(|rock| (rock.block, 1, "cubara:cobble", 1));
    let (mut s, who) = fixture();
    for (block, tier, item, count) in table.into_iter().chain(rocks) {
        assert!(block.contains("rock_") || ores.contains(&block), "{block}");
        for (held, pick) in PICKS.iter().enumerate() {
            let want = if held >= tier {
                BTreeMap::from([(item.to_string(), count)])
            } else {
                BTreeMap::new()
            };
            assert_eq!(
                broken(&mut s, who, block, pick),
                want,
                "{block}, tier {held}"
            );
        }
        let blocks = s.blocks_registry.as_deref().expect("assets");
        let like = if item == "cubara:cobble" { 135 } else { 210 };
        let id = blocks.id_of(block).expect("a block");
        assert_eq!(blocks.hardness(id), Some(like), "{block}");
    }
}

/// **Every pick there is, on all seven ores** (`ORES_AND_TOOLS.md` step 5): its
/// tier, speed and uses as §4.1 has them, and an ore that asks one tier more than
/// it has gives it nothing. A pick this does not name is a failure.
#[test]
fn every_pick_opens_what_the_table_says() {
    // The iron pick of before is copper's in every number (§12.3).
    let picks = [
        ("cubara:copper_pick", 3, 6, 400),
        ("cubara:diamond_pick", 5, 10, 4500),
        ("cubara:iron_pick", 3, 6, 400),
        ("cubara:steel_pick", 4, 8, 2250),
        ("cubara:stone_pick", 2, 4, 150),
        ("cubara:wooden_pick", 1, 2, 50),
    ];
    // What each tier opens: the ores before it too.
    let ores = [
        ("cubara:coal_ore", 1, "cubara:coal"),
        ("cubara:copper_ore", 2, "cubara:raw_copper"),
        ("cubara:iron_ore", 2, "cubara:raw_iron"),
        ("cubara:gold_ore", 3, "cubara:raw_gold"),
        ("cubara:power_ore", 3, "cubara:power_dust"),
        ("cubara:diamond_ore", 4, "cubara:diamond"),
        ("cubara:emerald_ore", 4, "cubara:emerald"),
    ];
    let (mut s, who) = fixture();
    let items = s.items.as_ref().expect("assets").clone();
    let shipped: Vec<&str> = items
        .ids()
        .filter(|&i| items.tool(i) == Some(cubara_voxel::ToolKind::Pick))
        .filter_map(|i| items.name_of(i))
        .collect();
    let mut named = picks.map(|p| p.0).to_vec();
    let mut shipped_sorted = shipped.clone();
    shipped_sorted.sort_unstable();
    named.sort_unstable();
    assert_eq!(shipped_sorted, named);
    for (pick, tier, speed, uses) in picks {
        let id = items.id_of(pick).expect("a pick");
        assert_eq!((items.tier(id), items.speed(id)), (tier, speed), "{pick}");
        assert_eq!(items.durability(id), Some(uses), "{pick}");
        for (ore, needs, gives) in ores {
            let got = broken(&mut s, who, ore, pick);
            assert_eq!(
                got.contains_key(gives),
                tier >= needs,
                "{pick} on {ore}: {got:?}"
            );
        }
    }
}

/// **Iron lies at every height, as much of it on high land as under the sea**: nothing
/// about an ore changes with height (`ROCK_LAYERS.md` §0). The first hour needs it: the
/// default world starts more than 500 blocks up.
#[test]
fn iron_lies_at_every_height() {
    let (s, _) = fixture();
    let start = s.world_spawn().expect("a start").to_f32();
    let id = |name| s.blocks_registry.as_deref().expect("assets").id_of(name);
    let (stone, iron) = (id("cubara:stone"), id("cubara:iron_ore"));
    let ground = start[1] as i32;
    assert!(ground > 500, "the start is at {ground}: take higher land");
    for y in [-80, 0, 48, 160, 320, ground - 48] {
        let (mut rock, mut ore) = (0, 0);
        for i in 0..9 {
            let by = [i % 3 * 16, 0, i / 3 * 16];
            let at = [0, 1, 2].map(|a| [start[0] as i32, y, start[2] as i32][a] + by[a]);
            let origin = at.map(|v| v.div_euclid(16) * 16);
            let chunk = s.world.worldgen().generate(origin, 1, s.terrain());
            for b in 0..Chunk::VOLUME {
                let block = Some(chunk.get(b & 15, b >> 4 & 15, b >> 8));
                rock += usize::from(block == stone || block == iron);
                ore += usize::from(block == iron);
            }
        }
        let share = ore as f64 / rock as f64;
        assert!(rock > 9 * 2048, "{rock} blocks of rock at y {y}");
        assert!(
            (0.005..0.02).contains(&share),
            "{share} of it iron at y {y}"
        );
    }
}

/// **One coal smelts eight**, and not a ninth: twice an oak log.
#[test]
fn coal_smelts_eight() {
    let (mut s, _) = fixture();
    let items = s.items.as_ref().expect("assets").clone();
    // Beside the player the world runs round, so that it ticks.
    let p = s.sim.player(s.local.expect("a local client")).pos;
    let at = [p.x.floor_block() + 2, p.y.floor_block(), p.z.floor_block()];
    let id = |name: &str| {
        items
            .id_of(name)
            .unwrap_or_else(|| panic!("no item {name}"))
    };
    for (fuel, smelts) in [("cubara:coal", 8), ("cubara:oak_log", 4)] {
        s.add_furnace(at);
        let mut furnace = *s.world.furnace_at(at).expect("just added");
        furnace.input = Some((id("cubara:raw_iron"), 12));
        furnace.fuel = Some((id(fuel), 1));
        furnace.output = None;
        s.set_furnace(at, furnace);
        for _ in 0..12 * 200 + 50 {
            s.tick_furnaces();
        }
        let furnace = s.world.furnace_at(at).expect("still there");
        assert_eq!(
            furnace.output,
            Some((id("cubara:iron_ingot"), smelts)),
            "{fuel}"
        );
        assert_eq!(furnace.fuel, None, "{fuel}");
    }
}
