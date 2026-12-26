//! Steps 1 and 2 of `docs/ORES_AND_TOOLS.md`, on the real shipped assets: every
//! tool its own work, the blast furnace, and steel.
//!
//! The numbers asserted here are §4.1's table, written out. They are the one
//! place the table is typed a second time, on purpose: a file that changes a
//! speed or a hardness fails here and says which number moved, which is what
//! "the next one who changes a file sees what it does" means.

use cubara_server::{Action, Server};
use cubara_sim::{InputFrame, PlayerId, PlayerInputs};
use cubara_voxel::{Angle, BlockId, FixedVec3, ItemId, ItemStack, ItemState};

use cubara_sim::Player;

const SKY: i32 = 400;

struct Rig {
    s: Server,
    who: PlayerId,
    target: [i32; 3],
}

impl Rig {
    /// A player in the sky looking at a block three away, as `untrusted.rs`
    /// does: nothing to fall on, and nothing to ray at but the block.
    fn new() -> Rig {
        let mut s = Server::new();
        s.open(std::path::Path::new("cubara-nonexistent-tools-fixture"));
        // The local player, not a second one: the chunks that tick are the ones
        // round the player the server centres on, and the furnace tests need
        // the sky's chunk among them.
        let who = s.local.expect("a local client");
        *s.sim.player_mut(who) =
            Player::new(FixedVec3::from_blocks(0, SKY, 0), Angle::ZERO, Angle::ZERO);
        Rig {
            s,
            who,
            target: [0, SKY, -3],
        }
    }

    fn block(&self, name: &str) -> BlockId {
        self.s
            .blocks_registry
            .as_deref()
            .and_then(|r| r.id_of(name))
            .unwrap_or_else(|| panic!("no block {name}"))
    }

    fn item(&self, name: &str) -> ItemId {
        self.s
            .items
            .as_ref()
            .and_then(|i| i.id_of(name))
            .unwrap_or_else(|| panic!("no item {name}"))
    }

    /// Hold `name` with `remaining` uses left (a full one when `None`).
    fn hold(&mut self, name: &str, remaining: Option<u16>) {
        let id = self.item(name);
        let items = self.s.items.as_ref().unwrap();
        let stack = match remaining {
            Some(r) => ItemStack::new(id, 1, ItemState::Durability { remaining: r }, 1).unwrap(),
            None => items.new_stack(id, 1).unwrap(),
        };
        let inv = &mut self.s.sim.player_mut(self.who).inventory;
        let slot = inv.selected_slot() as usize;
        inv.set_slot(slot, Some(stack));
    }

    fn held(&self) -> Option<ItemStack> {
        let inv = &self.s.sim.player(self.who).inventory;
        inv.slot(inv.selected_slot() as usize)
    }

    fn count(&self, name: &str) -> u32 {
        let id = self.item(name);
        let inv = &self.s.sim.player(self.who).inventory;
        (0..cubara_sim::SLOT_COUNT)
            .filter_map(|i| inv.slot(i))
            .filter(|st| st.item() == id)
            .map(|st| st.count() as u32)
            .sum()
    }

    /// Put `block` at the target and dig it with the button held. How many ticks
    /// until it was gone: counted by the server's own mining, not computed.
    fn ticks_to_break(&mut self, block: &str) -> u32 {
        let id = self.block(block);
        self.s.set_block(self.target, id);
        let holding = InputFrame {
            breaking: true,
            ..InputFrame::default()
        };
        for t in 1..=400 {
            self.s
                .tick_mining_all(&PlayerInputs::one(self.who, holding));
            let [x, y, z] = self.target;
            if self.s.world.block_at(x, y, z, self.s.terrain()) == BlockId::AIR {
                return t;
            }
        }
        panic!("{block} was not broken in 400 ticks");
    }
}

/// `(held, block, ticks)`: §4.1's ladder from the shipped files. Tier 3 is copper's,
/// and the iron pick of before, which stays until RL 7 (§12.3).
const LADDER: &[(Option<&str>, &str, u32)] = &[
    // Rock (135): the pick.
    (None, "cubara:stone", 135),
    (Some("cubara:wooden_pick"), "cubara:stone", 68),
    (Some("cubara:stone_pick"), "cubara:stone", 34),
    (Some("cubara:iron_pick"), "cubara:stone", 23),
    (Some("cubara:copper_pick"), "cubara:stone", 23),
    (Some("cubara:diamond_pick"), "cubara:stone", 14),
    (Some("cubara:steel_pick"), "cubara:stone", 17),
    // Ore (210).
    (None, "cubara:iron_ore", 210),
    (Some("cubara:wooden_pick"), "cubara:iron_ore", 105),
    (Some("cubara:stone_pick"), "cubara:iron_ore", 53),
    (Some("cubara:iron_pick"), "cubara:iron_ore", 35),
    (Some("cubara:copper_pick"), "cubara:iron_ore", 35),
    (Some("cubara:diamond_pick"), "cubara:iron_ore", 21),
    (Some("cubara:steel_pick"), "cubara:iron_ore", 27),
    // Wood (90): the axe.
    (None, "cubara:oak_log", 90),
    (Some("cubara:wooden_axe"), "cubara:oak_log", 45),
    (Some("cubara:stone_axe"), "cubara:oak_log", 23),
    (Some("cubara:steel_axe"), "cubara:oak_log", 12),
    (Some("cubara:copper_axe"), "cubara:oak_log", 15),
    (Some("cubara:diamond_axe"), "cubara:oak_log", 9),
    // Soil (45): the shovel.
    (None, "cubara:soil", 45),
    (Some("cubara:wooden_shovel"), "cubara:soil", 23),
    (Some("cubara:stone_shovel"), "cubara:soil", 12),
    (Some("cubara:copper_shovel"), "cubara:soil", 8),
    (Some("cubara:diamond_shovel"), "cubara:soil", 5),
    (Some("cubara:steel_shovel"), "cubara:soil", 6),
];

#[test]
fn the_ladder_in_ticks() {
    for &(held, block, want) in LADDER {
        let mut rig = Rig::new();
        if let Some(h) = held {
            rig.hold(h, None);
        }
        assert_eq!(
            rig.ticks_to_break(block),
            want,
            "{block} with {held:?} should take {want} ticks"
        );
    }
}

#[test]
fn a_tool_is_a_hand_on_another_tools_block() {
    // Speed read without the kind would make a pick fell trees at its own speed.
    for &(held, block, want) in &[
        (Some("cubara:wooden_pick"), "cubara:oak_log", 90),
        (Some("cubara:steel_pick"), "cubara:oak_log", 90),
        (Some("cubara:stone_axe"), "cubara:stone", 135),
        (Some("cubara:steel_axe"), "cubara:soil", 45),
        (Some("cubara:steel_shovel"), "cubara:iron_ore", 210),
        (Some("cubara:steel_pick"), "cubara:soil", 45),
        // Leaves are for the hand: no tool is faster.
        (Some("cubara:steel_axe"), "cubara:oak_leaves", 12),
    ] {
        let mut rig = Rig::new();
        rig.hold(held.unwrap(), None);
        assert_eq!(rig.ticks_to_break(block), want, "{held:?} on {block}");
    }
    // The stone axe is 23 on its own wood, the contrast that makes the above mean something.
    let mut rig = Rig::new();
    rig.hold("cubara:stone_axe", None);
    assert_eq!(rig.ticks_to_break("cubara:oak_log"), 23);
}

#[test]
fn a_high_axe_wins_no_ore() {
    // Tier read without the kind: a steel axe (tier 4) would clear iron ore's
    // tier 2. It breaks the ore like a hand, and yields nothing.
    let mut rig = Rig::new();
    rig.hold("cubara:steel_axe", None);
    rig.ticks_to_break("cubara:iron_ore");
    assert_eq!(rig.count("cubara:raw_iron"), 0, "an axe won iron");
    assert_eq!(
        rig.held().map(|s| s.state()),
        Some(ItemState::Durability { remaining: 2250 }),
        "a break that yields nothing costs no use"
    );

    // The same ore under a steel pick, the contrast.
    let mut rig = Rig::new();
    rig.hold("cubara:steel_pick", None);
    rig.ticks_to_break("cubara:iron_ore");
    assert_eq!(rig.count("cubara:raw_iron"), 1);
    assert_eq!(
        rig.held().map(|s| s.state()),
        Some(ItemState::Durability { remaining: 2249 })
    );
}

#[test]
fn an_iron_pick_of_before_still_digs() {
    // Step 2 takes the recipe away, not the item: somebody's iron pick, saved
    // at 217 uses, comes back at 217 and digs at speed 6, tier 3. Were the item
    // deleted too early the save would drop it ("save names unknown item").
    let mut rig = Rig::new();
    rig.hold("cubara:iron_pick", Some(217));

    let dir = std::env::temp_dir().join(format!("cubara-iron-pick-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(rig.s.save_to(&dir).is_some(), "the world did not save");
    let mut loaded = Server::new();
    assert!(loaded.open(&dir), "the saved world did not load");
    let _ = std::fs::remove_dir_all(&dir);

    let who = loaded.sim.player_ids().into_iter().find(|&p| {
        let inv = &loaded.sim.player(p).inventory;
        (0..cubara_sim::SLOT_COUNT).any(|i| inv.slot(i).is_some())
    });
    let who = who.expect("the player with the pick came back");
    let items = loaded.items.as_ref().unwrap();
    let pick = items.id_of("cubara:iron_pick").unwrap();
    let inv = &loaded.sim.player(who).inventory;
    let held: Vec<_> = (0..cubara_sim::SLOT_COUNT)
        .filter_map(|i| inv.slot(i))
        .filter(|s| s.item() == pick)
        .collect();
    assert_eq!(held.len(), 1, "the save dropped the iron pick");
    assert_eq!(held[0].state(), ItemState::Durability { remaining: 217 });

    // And it digs as before, in play.
    let mut rig = Rig::new();
    rig.hold("cubara:iron_pick", Some(217));
    assert_eq!(rig.ticks_to_break("cubara:iron_ore"), 35, "speed 6 on ore");
    assert_eq!(rig.count("cubara:raw_iron"), 1, "tier 3 wins iron");
    assert_eq!(
        rig.held().map(|s| s.state()),
        Some(ItemState::Durability { remaining: 216 })
    );
}

/// A blast furnace block placed by the player at the target, with `input` and
/// `fuel` in it. Returns where it stands.
fn blast_furnace_with(rig: &mut Rig, block: &str, input: (&str, u8), fuel: (&str, u8)) -> [i32; 3] {
    let at = [0, SKY, -3];
    let id = rig.block(block);
    rig.s.set_block(at, id);
    rig.s.add_furnace(at);
    let (input, fuel) = ((rig.item(input.0), input.1), (rig.item(fuel.0), fuel.1));
    rig.s.set_furnace(
        at,
        cubara_world::Furnace {
            input: Some(input),
            fuel: Some(fuel),
            ..Default::default()
        },
    );
    at
}

#[test]
fn one_block_one_fuel_one_steel() {
    // 1,600 ticks is a coal; there is no coal until the rock layers, and two
    // logs burn the same 1,600. One block of iron, 1,600 ticks of fire, one
    // steel, and nothing left alight: were the price changed in one file of two
    // (the recipe's ticks, the fuel's burn), the leftovers would show it.
    let mut rig = Rig::new();
    let at = blast_furnace_with(
        &mut rig,
        "cubara:blast_furnace",
        ("cubara:iron_block", 1),
        ("cubara:oak_log", 2),
    );
    for _ in 0..1599 {
        rig.s.tick_world();
    }
    let f = *rig.s.world.furnace_at(at).unwrap();
    assert_eq!(f.output, None, "steel one tick early");
    rig.s.tick_world();
    let f = *rig.s.world.furnace_at(at).unwrap();
    assert_eq!(f.output, Some((rig.item("cubara:steel_ingot"), 1)));
    assert_eq!((f.input, f.fuel, f.burning), (None, None, 0));
}

#[test]
fn a_block_of_iron_is_nothing_to_the_plain_furnace() {
    let mut rig = Rig::new();
    let at = blast_furnace_with(
        &mut rig,
        "cubara:furnace",
        ("cubara:iron_block", 1),
        ("cubara:oak_log", 2),
    );
    for _ in 0..1700 {
        rig.s.tick_world();
    }
    let f = *rig.s.world.furnace_at(at).unwrap();
    assert_eq!(f.output, None, "the plain furnace made steel");
    assert_eq!(f.input, Some((rig.item("cubara:iron_block"), 1)));
    assert_eq!(
        f.fuel,
        Some((rig.item("cubara:oak_log"), 2)),
        "burnt for nothing"
    );
}

#[test]
fn the_blast_furnace_melts_raw_iron_in_half_the_time() {
    let mut rig = Rig::new();
    let at = blast_furnace_with(
        &mut rig,
        "cubara:blast_furnace",
        ("cubara:raw_iron", 2),
        ("cubara:oak_log", 1),
    );
    for _ in 0..100 {
        rig.s.tick_world();
    }
    let f = *rig.s.world.furnace_at(at).unwrap();
    assert_eq!(f.output, Some((rig.item("cubara:iron_ingot"), 1)));
    assert_eq!(f.input, Some((rig.item("cubara:raw_iron"), 1)));
}

#[test]
fn a_placed_blast_furnace_burns() {
    // Placed, filled, never opened: `place_held_as` must give the block its
    // entity, or it sits there inert until somebody right-clicks it.
    let mut rig = Rig::new();
    let stone = rig.block("cubara:stone");
    rig.s.set_block(rig.target, stone);
    rig.hold("cubara:blast_furnace", None);

    rig.s.apply_as(rig.who, Action::Place);
    let at = [0, SKY, -2];
    assert_eq!(
        rig.s.world.block_at(at[0], at[1], at[2], rig.s.terrain()),
        rig.block("cubara:blast_furnace"),
        "the blast furnace was not placed against the stone"
    );
    assert!(
        rig.s.world.furnace_at(at).is_some(),
        "a placed blast furnace has no furnace entity"
    );
    let (input, fuel) = (rig.item("cubara:iron_block"), rig.item("cubara:oak_log"));
    rig.s.set_furnace(
        at,
        cubara_world::Furnace {
            input: Some((input, 1)),
            fuel: Some((fuel, 2)),
            ..Default::default()
        },
    );
    for _ in 0..1600 {
        rig.s.tick_world();
    }
    assert_eq!(
        rig.s.world.furnace_at(at).unwrap().output,
        Some((rig.item("cubara:steel_ingot"), 1))
    );
}

#[test]
fn another_ore_in_the_middle_of_a_block_of_iron() {
    // 800 ticks into a block of iron (1,600), the player swaps it for raw iron
    // (100): what has been worked must not count for the raw iron, and nothing
    // may go wrong.
    let mut rig = Rig::new();
    let at = blast_furnace_with(
        &mut rig,
        "cubara:blast_furnace",
        ("cubara:iron_block", 1),
        ("cubara:oak_log", 2),
    );
    for _ in 0..800 {
        rig.s.tick_world();
    }
    let raw = rig.item("cubara:raw_iron");
    let stack = rig.s.items.as_ref().unwrap().new_stack(raw, 5).unwrap();
    rig.s.sim.player_mut(rig.who).crafting.set_held(Some(stack));
    rig.s.apply_as(
        rig.who,
        Action::ClickFurnace {
            pos: at,
            slot: cubara_server::FurnaceSlot::Input,
        },
    );
    let f = *rig.s.world.furnace_at(at).unwrap();
    assert_eq!(f.input, Some((raw, 5)), "the click did not swap the input");
    rig.s.tick_world();
    let f = *rig.s.world.furnace_at(at).unwrap();
    assert_eq!(f.output, None, "an ingot out of one tick's work");
}
