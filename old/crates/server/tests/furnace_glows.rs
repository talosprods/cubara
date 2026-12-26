//! A furnace that burns is another block, one that gives light
//! (`docs/LIGHT.md` step 9), on the shipped assets.
//!
//! The server keeps the block to the fire. What these hold is that it is the
//! fire it follows and not the moment of lighting, that nothing in the furnace
//! is lost over the swap, and that the room's light does not blink between two
//! logs.

use cubara_server::Server;
use cubara_sim::Player;
use cubara_voxel::{Angle, BlockId, FixedVec3, ItemId};
use cubara_world::Furnace;

/// High over the land: nothing but what the test puts there.
const SKY: i32 = 400;
const AT: [i32; 3] = [0, SKY, -3];

/// A world with its player in the sky, as `tools_and_steel.rs` does: the
/// chunks that tick are the ones round the local player.
fn server() -> Server {
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-glow-fixture"));
    let who = s.local.expect("a local client");
    *s.sim.player_mut(who) =
        Player::new(FixedVec3::from_blocks(0, SKY, 0), Angle::ZERO, Angle::ZERO);
    s
}

fn block(s: &Server, name: &str) -> BlockId {
    s.blocks_registry
        .as_deref()
        .and_then(|r| r.id_of(name))
        .unwrap_or_else(|| panic!("no block {name}"))
}

fn item(s: &Server, name: &str) -> ItemId {
    s.items
        .as_ref()
        .and_then(|i| i.id_of(name))
        .unwrap_or_else(|| panic!("no item {name}"))
}

/// Put the block `name` at [`AT`] with `furnace` in it.
fn put(s: &mut Server, name: &str, furnace: Furnace) {
    let id = block(s, name);
    s.set_block(AT, id);
    s.add_furnace(AT);
    s.set_furnace(AT, furnace);
}

fn block_at(s: &Server) -> BlockId {
    s.world.block_at(AT[0], AT[1], AT[2], s.terrain())
}

fn fire(s: &Server) -> u32 {
    s.world.furnace_at(AT).expect("the furnace").burning
}

#[test]
fn a_furnace_that_burned_in_an_old_save_glows() {
    // A save from before there was a lit block holds a plain furnace with fire
    // left in it. Nothing lights it again, so a block that changed only when a
    // fire starts would stay dark until its fuel was gone.
    let mut s = server();
    put(
        &mut s,
        "cubara:furnace",
        Furnace {
            burning: 40,
            ..Default::default()
        },
    );
    s.tick_world();
    assert_eq!(
        block_at(&s),
        block(&s, "cubara:furnace_lit"),
        "a furnace with fire in it is not the lit block after a tick"
    );

    // And it goes dark with the fire.
    for _ in 0..200 {
        if fire(&s) == 0 {
            break;
        }
        s.tick_world();
    }
    assert_eq!(fire(&s), 0, "40 ticks of fire did not burn down");
    s.tick_world();
    assert_eq!(
        block_at(&s),
        block(&s, "cubara:furnace"),
        "a furnace whose fire is out still glows"
    );
}

#[test]
fn a_lit_furnace_a_save_left_cold_goes_dark() {
    // The other way round: the lit block with no fire in it, as a save can
    // hold it when the fire ended while its chunk slept.
    let mut s = server();
    put(&mut s, "cubara:furnace_lit", Furnace::default());
    s.tick_world();
    assert_eq!(block_at(&s), block(&s, "cubara:furnace"));
}

#[test]
fn a_furnace_keeps_its_goods_when_it_lights() {
    // The goods are kept by position, so swapping the block must leave them:
    // were the lit block placed as a player places one, the furnace would be
    // made anew and empty.
    let mut s = server();
    let (iron, log, ingot) = (
        item(&s, "cubara:raw_iron"),
        item(&s, "cubara:oak_log"),
        item(&s, "cubara:iron_ingot"),
    );
    put(
        &mut s,
        "cubara:furnace",
        Furnace {
            input: Some((iron, 3)),
            fuel: Some((log, 2)),
            output: Some((ingot, 5)),
            ..Default::default()
        },
    );
    s.tick_world();
    assert_eq!(block_at(&s), block(&s, "cubara:furnace_lit"), "it lit");
    let f = *s.world.furnace_at(AT).expect("the furnace is gone");
    assert_eq!(f.input, Some((iron, 3)));
    assert_eq!(f.fuel, Some((log, 1)), "one log is on the fire");
    assert_eq!(f.output, Some((ingot, 5)));
    assert!(f.burning > 0, "{f:?}");

    // And when it goes out: melt the three, burn the log down.
    for _ in 0..2000 {
        s.tick_world();
        if block_at(&s) == block(&s, "cubara:furnace") {
            break;
        }
    }
    assert_eq!(
        block_at(&s),
        block(&s, "cubara:furnace"),
        "it never went out"
    );
    let f = *s.world.furnace_at(AT).expect("the furnace is gone");
    assert_eq!(f.input, None);
    assert_eq!(f.fuel, Some((log, 1)), "the second log was not needed");
    assert_eq!(f.output, Some((ingot, 8)));
}

#[test]
fn a_furnace_glows_without_a_blink_from_one_log_to_the_next() {
    // A fire that ends is 0 at the end of its tick and takes the next log at
    // the start of the next one. A block that went dark at 0 would be two
    // edits a log, and the room dark for a tick each time.
    let mut s = server();
    let (iron, log) = (item(&s, "cubara:raw_iron"), item(&s, "cubara:oak_log"));
    put(
        &mut s,
        "cubara:furnace",
        Furnace {
            input: Some((iron, 6)),
            fuel: Some((log, 2)),
            ..Default::default()
        },
    );
    let lit = block(&s, "cubara:furnace_lit");
    let mut between = false;
    for tick in 1..=1000 {
        s.tick_world();
        let f = *s.world.furnace_at(AT).expect("the furnace");
        if f.input.is_none() {
            break;
        }
        between |= f.burning == 0 && f.fuel.is_some();
        assert_eq!(block_at(&s), lit, "dark at tick {tick}, with {f:?}");
    }
    assert!(
        between,
        "the fire was never at 0 with a log waiting: this run does not reach what it is for"
    );
    assert_eq!(
        s.world.furnace_at(AT).unwrap().fuel,
        None,
        "both logs burned"
    );
}

#[test]
fn a_blast_furnace_glows_too_and_stays_one() {
    // Which furnace it is is asked of the block, so the lit twin must answer
    // as its own: raw iron in 100 ticks, not the plain furnace's 200.
    let mut s = server();
    let (iron, log, ingot) = (
        item(&s, "cubara:raw_iron"),
        item(&s, "cubara:oak_log"),
        item(&s, "cubara:iron_ingot"),
    );
    put(
        &mut s,
        "cubara:blast_furnace",
        Furnace {
            input: Some((iron, 2)),
            fuel: Some((log, 1)),
            ..Default::default()
        },
    );
    for _ in 0..100 {
        s.tick_world();
    }
    assert_eq!(block_at(&s), block(&s, "cubara:blast_furnace_lit"));
    assert_eq!(
        s.world.furnace_at(AT).unwrap().output,
        Some((ingot, 1)),
        "a lit blast furnace works at the plain furnace's pace"
    );
}

#[test]
fn a_burning_furnace_breaks_as_a_furnace_and_spills_its_goods() {
    let mut s = server();
    let who = s.local.expect("a local client");
    let (iron, log) = (item(&s, "cubara:raw_iron"), item(&s, "cubara:oak_log"));
    put(
        &mut s,
        "cubara:furnace",
        Furnace {
            input: Some((iron, 3)),
            fuel: Some((log, 2)),
            ..Default::default()
        },
    );
    s.tick_world();
    assert_eq!(block_at(&s), block(&s, "cubara:furnace_lit"), "it lit");

    s.break_at(AT);
    assert_eq!(block_at(&s), BlockId::AIR);
    assert!(
        s.world.furnace_at(AT).is_none(),
        "its goods stayed behind in the air"
    );
    // A furnace in the hand, and no burning one: nobody carries a fire.
    let furnace = item(&s, "cubara:furnace");
    let got: Vec<_> = s
        .sim
        .player(who)
        .inventory
        .slots()
        .flatten()
        .filter(|stack| stack.item() != iron && stack.item() != log)
        .map(|stack| (stack.item(), stack.count()))
        .collect();
    assert_eq!(got, [(furnace, 1)], "what breaking a burning furnace gave");
    // What was in it lies on the floor: the three to melt, and the log that
    // was not on the fire yet.
    let spilt = |what: ItemId| -> u32 {
        s.sim
            .entities
            .sorted()
            .into_iter()
            .map(|(_, d)| d.stack)
            .filter(|stack| stack.item() == what)
            .map(|stack| u32::from(stack.count()))
            .sum()
    };
    assert_eq!((spilt(iron), spilt(log)), (3, 1));
}
