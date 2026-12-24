//! What a player does in a world: the faults that playing turned up.

use cubara_server::headless::{Config, Session};
use cubara_server::{Action, Server};
use cubara_sim::{InputFrame, Player, PlayerId, PlayerInputs};
use cubara_voxel::{Angle, BlockId, Fixed, FixedVec3, ItemStack};

const SKY: i32 = 400;

fn at(x: f32, y: f32, z: f32) -> FixedVec3 {
    FixedVec3::from_f32([x, y, z])
}

fn open() -> (Server, PlayerId) {
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-playing"));
    let who = s.local.expect("a local client");
    (s, who)
}

fn block(s: &Server, name: &str) -> BlockId {
    s.blocks_registry
        .as_deref()
        .and_then(|r| r.id_of(name))
        .unwrap_or_else(|| panic!("no block {name}"))
}

fn stack(s: &Server, name: &str, count: u8) -> ItemStack {
    let items = s.items.as_ref().unwrap();
    items
        .new_stack(
            items
                .id_of(name)
                .unwrap_or_else(|| panic!("no item {name}")),
            count,
        )
        .unwrap()
}

fn count(s: &Server, who: PlayerId, name: &str) -> u32 {
    let id = s.items.as_ref().unwrap().id_of(name).unwrap();
    let inv = &s.sim.player(who).inventory;
    (0..cubara_sim::SLOT_COUNT)
        .filter_map(|i| inv.slot(i))
        .filter(|st| st.item() == id)
        .map(|st| st.count() as u32)
        .sum()
}

fn tick(s: &mut Server, inputs: &PlayerInputs) {
    s.tick_sim_all(inputs);
    s.tick_mining_all(inputs);
    s.tick_world();
}

/// A floor of stone in the sky, its top at `SKY`.
fn floor(s: &mut Server) {
    let stone = block(s, "cubara:stone");
    for x in -6..=6 {
        for z in -16..=6 {
            s.set_block([x, SKY - 1, z], stone);
        }
    }
}

/// what falls on the floor can be picked up by walking over it.
#[test]
fn walking_over_what_a_furnace_spilt_picks_it_up() {
    let (mut s, who) = open();
    floor(&mut s);
    let furnace = [0, SKY, -4];
    let id = block(&s, "cubara:furnace");
    s.set_block(furnace, id);
    s.add_furnace(furnace);
    let ingot = s
        .items
        .as_ref()
        .unwrap()
        .id_of("cubara:iron_ingot")
        .unwrap();
    s.set_furnace(
        furnace,
        cubara_world::Furnace {
            output: Some((ingot, 20)),
            ..Default::default()
        },
    );
    // Three blocks before it, a quarter of a block off its middle.
    let eye = SKY as f32 + 1.62;
    *s.sim.player_mut(who) = Player::new(at(0.75, eye, 0.0), Angle::ZERO, Angle::ZERO);
    let idle = PlayerInputs::default();
    for _ in 0..5 {
        tick(&mut s, &idle);
    }
    s.break_at_as(who, furnace);
    for _ in 0..120 {
        tick(&mut s, &idle);
    }
    for (_, d) in s.sim.entities.sorted() {}
    // Walk over it, to well beyond, and back.
    let ahead = PlayerInputs::one(
        who,
        InputFrame {
            move_axes: [0.0, 0.0, 1.0],
            ..InputFrame::default()
        },
    );
    let back = PlayerInputs::one(
        who,
        InputFrame {
            move_axes: [0.0, 0.0, -1.0],
            ..InputFrame::default()
        },
    );
    for _ in 0..90 {
        tick(&mut s, &ahead);
    }
    for _ in 0..90 {
        tick(&mut s, &back);
    }
    assert_eq!(
        count(&s, who, "cubara:iron_ingot"),
        20,
        "walked over the ingots twice and carries none"
    );
}

/// dying with a shaft dug at the start is one death, not a row of them.
#[test]
fn a_shaft_at_the_start_does_not_kill_for_ever() {
    let (mut s, who) = open();
    let spawn = s.sim.player(who).spawn;
    let [x, y, z] = spawn.floor_block();
    // Straight down where the player began: forty blocks, on rock.
    for dy in 0..42 {
        s.set_block([x, y - dy, z], BlockId::AIR);
    }
    let stone = block(&s, "cubara:stone");
    s.set_block([x, y - 42, z], stone);
    // One death, anywhere: here a fall a while away from the start.
    s.sim.player_mut(who).pos = FixedVec3::new(
        spawn.x + Fixed::from_blocks(60),
        spawn.y + Fixed::from_blocks(60),
        spawn.z,
    );
    let idle = PlayerInputs::default();
    let (mut deaths, mut before) = (0, s.sim.player(who).pos.y);
    for _ in 0..60 * 60 {
        tick(&mut s, &idle);
        let now = s.sim.player(who).pos.y;
        if now - before > Fixed::from_blocks(10) {
            deaths += 1;
        }
        before = now;
    }
    // The first time is the return from the fall itself.
    assert!(deaths <= 1, "came back {deaths} times in a minute");
}

/// a block is not placed in the head of whoever places it.
#[test]
fn a_block_is_not_placed_in_ones_own_head() {
    let (mut s, who) = open();
    floor(&mut s);
    let stone = block(&s, "cubara:stone");
    for y in 0..3 {
        s.set_block([0, SKY + y, -1], stone);
    }
    // Against the wall, looking at it: as close as the walls let a player.
    let eye = SKY as f32 + 1.62;
    *s.sim.player_mut(who) = Player::new(at(0.5, eye, 0.5), Angle::ZERO, Angle::ZERO);
    let ahead = PlayerInputs::one(
        who,
        InputFrame {
            move_axes: [0.0, 0.0, 1.0],
            ..InputFrame::default()
        },
    );
    for _ in 0..30 {
        tick(&mut s, &ahead);
    }
    let cobble = stack(&s, "cubara:cobble", 5);
    s.sim.player_mut(who).inventory.set_slot(0, Some(cobble));
    s.sim.player_mut(who).inventory.select(0);
    s.apply_as(who, Action::Place);
    let eye = s.sim.player(who).pos.floor_block();
    let there = s.world.block_at(eye[0], eye[1], eye[2], s.terrain());
    assert_eq!(there, BlockId::AIR, "the block went into the player's head");
}

fn furnace_beside(session: &mut Session, who: PlayerId) -> [i32; 3] {
    let s = &mut session.server;
    let [x, y, z] = s.sim.player(who).pos.floor_block();
    let pos = [x + 2, y + 1, z];
    let id = block(s, "cubara:furnace");
    s.set_block(pos, id);
    s.add_furnace(pos);
    let items = s.items.as_ref().unwrap();
    let (raw, log) = (
        items.id_of("cubara:raw_iron").unwrap(),
        items.id_of("cubara:oak_log").unwrap(),
    );
    s.set_furnace(
        pos,
        cubara_world::Furnace {
            input: Some((raw, 2)),
            fuel: Some((log, 4)),
            ..Default::default()
        },
    );
    pos
}

/// a server that was stopped with a guest on it, and started again: the
/// guest's body stands where he was, and what burns is round him.
#[test]
fn a_furnace_burns_by_a_player_when_a_saved_one_is_elsewhere() {
    let dir = std::env::temp_dir().join("cubara-playing-furnace");
    let _ = std::fs::remove_dir_all(&dir);
    let cfg = Config {
        world: dir.clone(),
        autosave_ticks: 0,
        ..Config::default()
    };
    {
        let mut session = Session::open(&cfg);
        let _guest = session.attach();
        session.advance(5, &cfg);
        // A walk of 300 blocks from the start.
        let who = session.server.sim.player_ids()[0];
        session.server.sim.player_mut(who).pos.x += Fixed::from_blocks(300);
        session.save(&dir);
    }
    let mut session = Session::open(&cfg);
    let _client = session.attach();
    let ids = session.server.sim.player_ids();
    let who = *ids.last().unwrap();
    session.advance(5, &cfg);
    let pos = furnace_beside(&mut session, who);
    session.advance(260, &cfg);
    let f = *session.server.world.furnace_at(pos).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        f.output.is_some(),
        "a furnace beside the player never burnt"
    );
}

/// one click in creative takes one block.
#[test]
fn a_click_in_creative_breaks_one_block() {
    let (mut s, who) = open();
    floor(&mut s);
    let stone = block(&s, "cubara:stone");
    for z in -12..=-2 {
        for y in 0..4 {
            for x in -1..=1 {
                s.set_block([x, SKY + y, z], stone);
            }
        }
    }
    let eye = SKY as f32 + 1.62;
    *s.sim.player_mut(who) = Player::new(at(0.5, eye, 0.5), Angle::ZERO, Angle::ZERO);
    s.apply_as(who, Action::SetCreative(true));
    // A click: the button is down for a tenth of a second.
    let click = PlayerInputs::one(
        who,
        InputFrame {
            breaking: true,
            ..InputFrame::default()
        },
    );
    for _ in 0..6 {
        tick(&mut s, &click);
    }
    let gone = (-12..=-2)
        .filter(|&z| s.world.block_at(0, SKY + 1, z, s.terrain()) == BlockId::AIR)
        .count();
    assert_eq!(gone, 1, "one click took {gone} blocks");
}

/// A floor built over the start: after a death you wake with room to stand,
/// not waist-deep in it.
#[test]
fn a_floor_on_the_start_point_is_not_woken_in() {
    let (mut s, who) = open();
    let spawn = s.sim.player(who).spawn;
    let [x, y, z] = spawn.floor_block();
    let stone = block(&s, "cubara:stone");
    for dx in -1..=1 {
        for dz in -1..=1 {
            s.set_block([x + dx, y - 1, z + dz], stone);
        }
    }
    // A fall that kills, a while away from the start.
    s.sim.player_mut(who).pos = FixedVec3::new(
        spawn.x + Fixed::from_blocks(60),
        spawn.y + Fixed::from_blocks(60),
        spawn.z,
    );
    let idle = PlayerInputs::default();
    for _ in 0..600 {
        tick(&mut s, &idle);
    }
    let p = s.sim.player(who);
    assert_eq!(p.health, cubara_sim::MAX_HEALTH, "the fall never happened");
    let [px, py, pz] = p.pos.floor_block();
    for cell in [py - 1, py] {
        assert!(
            !s.world.is_solid_at(px, cell, pz, s.terrain()),
            "standing in a block at {:?}",
            p.pos.to_f32()
        );
    }
}
