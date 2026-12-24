//! What a chest costs a tick (`docs/ORES_AND_TOOLS.md` section 12.4): one
//! comparison, passed over. A thousand chests are told to nobody and change
//! nothing, and the furnace tick over them takes as long as over none.
//!
//! The timing is `#[ignore]`d, because a number from a shared machine is not a
//! test: run it with
//! `cargo test --release -p cubara-server --test chest_tick_cost -- --ignored --nocapture`
//! and put the output in `BENCHMARKS.md`.

use cubara_server::Server;
use std::time::Instant;

fn world_with(chests: usize, furnaces: usize) -> Server {
    let mut s = Server::new();
    s.open(std::path::Path::new(
        "cubara-nonexistent-chest-tick-fixture",
    ));
    let who = s.local.expect("a local client");
    let p = s.sim.player(who).pos;
    let (x0, y, z0) = (p.x.floor_block(), p.y.floor_block(), p.z.floor_block());
    for i in 0..chests {
        s.add_chest([x0 + (i % 32) as i32, y, z0 + 4 + (i / 32) as i32]);
    }
    for i in 0..furnaces {
        s.add_furnace([x0 + (i % 32) as i32, y, z0 - 4 - (i / 32) as i32]);
    }
    s
}

#[test]
fn a_thousand_chests_change_nothing_in_a_tick() {
    let mut s = world_with(1000, 0);
    let before = s.world.block_entities().count();
    assert_eq!(before, 1000);
    s.tick_furnaces();
    s.tick_furnaces();
    assert_eq!(s.world.block_entities().count(), 1000);
    assert!(
        s.world.furnace_positions().is_empty(),
        "a chest is not on the furnaces' list"
    );
}

#[test]
#[ignore = "a timing, for BENCHMARKS.md"]
fn a_tick_with_a_thousand_chests() {
    const TICKS: u32 = 20_000;
    let time = |label: &str, mut s: Server| -> f64 {
        for _ in 0..500 {
            s.tick_furnaces();
        }
        let start = Instant::now();
        for _ in 0..TICKS {
            s.tick_furnaces();
        }
        let us = start.elapsed().as_secs_f64() * 1e6 / TICKS as f64;
        println!("{label}: {us:.3} us a tick_furnaces");
        us
    };
    let none = time("no chests, 100 furnaces   ", world_with(0, 100));
    let some = time("1000 chests, 100 furnaces ", world_with(1000, 100));
    let only = time("1000 chests, no furnace   ", world_with(1000, 0));
    let empty = time("nothing at all            ", world_with(0, 0));
    println!(
        "a thousand chests add {:.3} us over the furnaces alone, {:.3} us over nothing",
        some - none,
        only - empty
    );
}
