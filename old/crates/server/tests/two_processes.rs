//! Phase 2's *"a real socket, two processes"* gate criterion (`ROADMAP.md`).
//!
//! Block 2.12. Everything else about the transport is tested inside one
//! process — `net.rs` has a loopback test, and `client_view.rs` drives two
//! clients through a `Server` directly. Those are worth having and they all
//! share one blind spot: nothing in them proves the **binary** works.
//!
//! So this test spawns the real `cubara-server` executable, connects to it over
//! a real TCP socket from this process, and completes a scripted exchange. Two
//! processes, one socket, no shared memory and no shared `Server`. If the
//! protocol, the framing, the argument parsing or the tick loop's servicing of
//! clients is wrong, this is where it shows.
//!
//! `CARGO_BIN_EXE_cubara-server` is Cargo's own path to the binary it just
//! built, so the test always exercises the current code rather than whatever is
//! on `$PATH`.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use cubara_server::net::connect;
use cubara_server::wire::{ClientMessage, ServerMessage};
use cubara_sim::InputFrame;
use cubara_voxel::FixedVec3;

/// Any colour will do here: what is being tested is the exchange, not the
/// paint. A real client hard-codes its own (`cubara::game::MY_SHIRT`).
const TEST_SHIRT: cubara_server::wire::Shirt = [10, 20, 30];

/// Kills the server when the test ends, however it ends.
///
/// Without this a failing assertion leaves a world ticking in the background
/// for the rest of the run, holding its port and its save directory.
struct ServerProcess(Child);

impl Drop for ServerProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Start `cubara-server --listen 127.0.0.1:0` and wait for it to say which port
/// it got.
///
/// Port 0 rather than a fixed number on purpose: a hard-coded port makes a test
/// that fails when the developer happens to be running the game, and makes two
/// copies of the suite unable to run at once.
fn start_server(world: &std::path::Path) -> (ServerProcess, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cubara-server"))
        .arg("--listen")
        .arg("127.0.0.1:0")
        .arg("--world")
        .arg(world)
        // Long enough to outlast the exchange, short enough that a wedged test
        // does not leave a process behind forever if the guard is bypassed.
        .arg("--ticks")
        .arg("3600")
        .arg("--autosave")
        .arg("0")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the cubara-server binary runs");

    let stdout = child.stdout.take().expect("stdout was piped");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();

    // The binary prints its bound address as its first line of stdout. Reading
    // it is also how we know the listener is actually up: connecting before
    // that is a race, and a sleep would be a slower, flakier way to lose it.
    reader
        .read_line(&mut line)
        .expect("the server announced itself");
    let addr = line
        .trim()
        .rsplit_once(' ')
        .map(|(_, a)| a.to_string())
        .unwrap_or_else(|| panic!("could not read an address out of {line:?}"));

    (ServerProcess(child), addr)
}

fn scratch_world(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cubara-two-process-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Poll a link until `want` says it has seen enough, or time runs out.
///
/// A deadline rather than a fixed number of sleeps: the server is a separate
/// process on a shared CI runner, and how long it takes to answer is not
/// something this test should pretend to know.
fn collect_until(
    link: &mut cubara_server::net::Link<ClientMessage, ServerMessage>,
    timeout: Duration,
    mut want: impl FnMut(&[ServerMessage]) -> bool,
) -> Vec<ServerMessage> {
    let deadline = Instant::now() + timeout;
    let mut all = Vec::new();
    while Instant::now() < deadline {
        all.extend(link.poll());
        if want(&all) {
            break;
        }
        assert!(!link.is_closed(), "the server closed the connection");
        std::thread::sleep(Duration::from_millis(10));
    }
    all
}

/// **The gate criterion.** A server process, a client process, one socket, and
/// a scripted exchange that completes.
#[test]
fn a_client_process_joins_a_server_process_over_a_real_socket() {
    let world = scratch_world("join");
    let (_server, addr) = start_server(&world);

    let mut link = connect(&addr).expect("connect to the server process");
    link.send(ClientMessage::Hello(TEST_SHIRT));

    // 1. The welcome. This is the whole of "the server never sends terrain":
    //    a seed and an id, and the client generates the world from the first.
    let messages = collect_until(&mut link, Duration::from_secs(20), |all| {
        all.iter()
            .any(|m| matches!(m, ServerMessage::Welcome { .. }))
    });

    let welcome = messages
        .iter()
        .find_map(|m| match m {
            ServerMessage::Welcome { seed, you, .. } => Some((*seed, *you)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no welcome arrived; got {messages:?}"));

    let (seed, me) = welcome;
    assert_ne!(
        seed, 0,
        "the welcome carried no seed to generate terrain from"
    );
    assert_ne!(
        me,
        cubara_sim::PlayerId::LOCAL,
        "a joining client was handed the server's own local player"
    );

    // 2. The world keeps turning, and says so. A `Tick` after the welcome is
    //    what proves the loop is servicing this client every tick rather than
    //    only at the handshake.
    link.send(ClientMessage::Input {
        seq: 0,
        frame: InputFrame::default(),
    });
    let messages = collect_until(&mut link, Duration::from_secs(20), |all| {
        all.iter().any(|m| matches!(m, ServerMessage::Tick(_)))
    });
    let ticks: Vec<u64> = messages
        .iter()
        .filter_map(|m| match m {
            ServerMessage::Tick(t) => Some(*t),
            _ => None,
        })
        .collect();
    assert!(
        !ticks.is_empty(),
        "the server never reported a tick; got {messages:?}"
    );
    assert!(
        ticks.windows(2).all(|w| w[1] >= w[0]),
        "tick numbers went backwards: {ticks:?}"
    );

    let _ = std::fs::remove_dir_all(&world);
}

/// Two clients, two connections, one server process — and each is given its own
/// player.
///
/// The single-client test above would pass just as happily if the server handed
/// every connection the same id, which is the kind of thing that only shows up
/// when the second person joins.
#[test]
fn two_client_processes_get_two_different_players() {
    let world = scratch_world("two-clients");
    let (_server, addr) = start_server(&world);

    let mut first = connect(&addr).expect("first client connects");
    first.send(ClientMessage::Hello(TEST_SHIRT));
    let id_of = |link: &mut cubara_server::net::Link<ClientMessage, ServerMessage>| {
        let messages = collect_until(link, Duration::from_secs(20), |all| {
            all.iter()
                .any(|m| matches!(m, ServerMessage::Welcome { .. }))
        });
        messages
            .iter()
            .find_map(|m| match m {
                ServerMessage::Welcome { you, .. } => Some(*you),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no welcome; got {messages:?}"))
    };
    let a = id_of(&mut first);

    let mut second = connect(&addr).expect("second client connects");
    second.send(ClientMessage::Hello(TEST_SHIRT));
    let b = id_of(&mut second);

    assert_ne!(a, b, "both connections were given the same player");

    let _ = std::fs::remove_dir_all(&world);
}

/// A server that was not asked to listen does not open a port.
///
/// Opening one by default would mean every world anyone ran was reachable, which
/// is a thing to do on purpose or not at all -- and doubly so while the protocol
/// has no authentication (block 2.14).
#[test]
fn a_server_without_listen_serves_nobody() {
    let world = scratch_world("silent");
    let child = Command::new(env!("CARGO_BIN_EXE_cubara-server"))
        .arg("--world")
        .arg(&world)
        .arg("--ticks")
        .arg("5")
        .arg("--autosave")
        .arg("0")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("runs");

    let out = child.wait_with_output().expect("the server exits");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("listening on"),
        "a server with no --listen announced a port: {stdout}"
    );
    assert!(out.status.success(), "the server did not exit cleanly");

    let _ = std::fs::remove_dir_all(&world);
}

/// **A dedicated server has nobody standing on spawn.**
///
/// Block 2.10 wrote "a dedicated server has many players and no local one" into
/// `Server::local`'s doc comment and then made the field a bare `PlayerId`, so
/// the sentence was a promise rather than a fact. A LAN test found the
/// consequence: a motionless `PlayerId(0)` on spawn, replicated to every client
/// every tick, that nobody was driving.
///
/// Checked from the client's side rather than by reading the server's fields,
/// because "what a client is told" is the thing that actually mattered.
#[test]
fn a_served_world_has_no_ghost_standing_on_spawn() {
    let world = scratch_world("no-ghost");
    let (_server, addr) = start_server(&world);

    let mut link = connect(&addr).expect("connect");
    link.send(ClientMessage::Hello(TEST_SHIRT));

    let messages = collect_until(&mut link, Duration::from_secs(20), |all| {
        // Wait for a few ticks to pass, so anyone who was going to be announced
        // has been.
        all.iter()
            .filter(|m| matches!(m, ServerMessage::Tick(_)))
            .count()
            >= 5
    });

    let strangers: Vec<cubara_sim::PlayerId> = messages
        .iter()
        .filter_map(|m| match m {
            ServerMessage::Effects(v) => Some(v.clone()),
            _ => None,
        })
        .flatten()
        .filter_map(|e| match e {
            cubara_server::Effect::PlayerMoved { who, .. } => Some(who),
            _ => None,
        })
        .collect();

    assert!(
        strangers.is_empty(),
        "the only client on a dedicated server was told about {} other player(s): \
         {strangers:?} — a dedicated server should have nobody but its clients",
        strangers.len()
    );
}

/// **A joining client is told about people who are already standing there.**
///
/// The join used to send `snapshot_for` and then discard whatever the client's
/// view had queued, on the grounds that the same edits must not be sent twice.
/// That was true when a view only backfilled edits. Once it backfilled *players*
/// too — and `snapshot_for` has never carried them — the discard threw those
/// away, so a joining client saw an empty world until somebody moved.
///
/// Two changes that were each correct on their own. This is the test that would
/// have caught the second one.
#[test]
fn a_joining_client_is_told_who_is_already_here() {
    let world = scratch_world("already-here");
    let (_server, addr) = start_server(&world);

    // Somebody is already in the world and standing perfectly still, which is
    // the case the bug hid behind: a motionless player generates no updates.
    let mut first = connect(&addr).expect("first connects");
    first.send(ClientMessage::Hello(TEST_SHIRT));
    let first_id = collect_until(&mut first, Duration::from_secs(20), |all| {
        all.iter()
            .any(|m| matches!(m, ServerMessage::Welcome { .. }))
    })
    .iter()
    .find_map(|m| match m {
        ServerMessage::Welcome { you, .. } => Some(*you),
        _ => None,
    })
    .expect("first welcome");

    let mut second = connect(&addr).expect("second connects");
    second.send(ClientMessage::Hello(TEST_SHIRT));
    let messages = collect_until(&mut second, Duration::from_secs(20), |all| {
        all.iter()
            .filter(|m| matches!(m, ServerMessage::Tick(_)))
            .count()
            >= 3
    });

    let seen: Vec<cubara_sim::PlayerId> = messages
        .iter()
        .filter_map(|m| match m {
            ServerMessage::Effects(v) => Some(v.clone()),
            _ => None,
        })
        .flatten()
        .filter_map(|e| match e {
            cubara_server::Effect::PlayerMoved { who, .. } => Some(who),
            _ => None,
        })
        .collect();

    assert!(
        seen.contains(&first_id),
        "a client that joined a world with somebody already in it was never told \
         they were there. Saw: {seen:?}"
    );
}

/// The newest `Effect::SelfState` among what `link` has received since the last
/// call: the last input the server has applied for this client, and where that
/// left its player. `None` when no state arrived.
///
/// The newest is the last one read: one connection carries the ticks in order.
fn newest_self_state(
    link: &mut cubara_server::net::Link<ClientMessage, ServerMessage>,
) -> Option<(u64, FixedVec3)> {
    let mut newest = None;
    for msg in link.poll() {
        if let ServerMessage::Effects(effects) = msg {
            for e in effects {
                if let cubara_server::Effect::SelfState { seq, state } = e {
                    newest = Some((seq, state.pos));
                }
            }
        }
    }
    newest
}

/// **Two people, one world, and each one sees the other move.**
///
/// This is the owner's goal reduced to what a test can hold: two clients on one
/// server, over real sockets, and when one walks the other is *told* — with the
/// position it walked to, not merely that something happened.
///
/// Everything else about seeing each other is pixels, and pixels have their own
/// check (`cubara-render`'s `two_players` golden image). What no picture can
/// show is that the position travelled between two processes at all. Until this
/// test, nothing did: `a_client_process_joins_a_server_process_over_a_real_socket`
/// proves a client can join, and `two_client_processes_get_two_different_players`
/// proves they are told apart, and neither proves they can *see* each other.
#[test]
fn two_clients_see_each_other_move() {
    use cubara_server::headless::MAX_QUEUED_INPUTS;
    use cubara_server::others::OtherPlayers;
    use cubara_server::Effect;

    let world = scratch_world("see-each-other");
    let (_server, addr) = start_server(&world);

    let mut walker = connect(&addr).expect("the first client connects");
    walker.send(ClientMessage::Hello(TEST_SHIRT));
    let mut watcher = connect(&addr).expect("the second client connects");
    watcher.send(ClientMessage::Hello(TEST_SHIRT));

    // Each learns which player it is. The watcher needs the walker's id to know
    // which of the poses arriving is not its own.
    let id_of = |link: &mut cubara_server::net::Link<ClientMessage, ServerMessage>| {
        collect_until(link, Duration::from_secs(20), |all| {
            all.iter()
                .any(|m| matches!(m, ServerMessage::Welcome { .. }))
        })
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::Welcome { you, .. } => Some(you),
            _ => None,
        })
        .expect("a welcome")
    };
    let walker_id = id_of(&mut walker);
    let watcher_id = id_of(&mut watcher);
    assert_ne!(walker_id, watcher_id, "both clients got the same player");

    // Where the walker stands before its first step, in the server's own words:
    // `Effect::SelfState` is sent to every client every tick (`headless.rs`,
    // `flush_effects`), and a player with no input is not stepped at all.
    let deadline = Instant::now() + Duration::from_secs(20);
    let start = loop {
        if let Some((_, pos)) = newest_self_state(&mut walker) {
            break pos;
        }
        assert!(
            Instant::now() < deadline,
            "the server never told the walker where it stands"
        );
        assert!(
            !walker.is_closed(),
            "the server closed the walker's connection"
        );
        std::thread::sleep(Duration::from_millis(10));
    };

    // One of them walks: `STEPS` numbered inputs, the way a real client sends
    // them since block 2.13, paced at the tick (`cubara_sim::TICK_DT`, 60/s) and
    // scheduled against the walk's own start rather than one `sleep(tick)` per
    // input, so per-sleep drift cannot compound. Numbered from 1, as a real
    // client numbers them: an ack of 0 means "nothing applied yet"
    // (`Session::last_seq`).
    //
    // **And never more than `MAX_QUEUED_INPUTS` ahead of the server's ack**
    // (#546). The server applies one input per client per tick and keeps at
    // most that many waiting; past that it discards the oldest and acks them as
    // passed, by design (`headless.rs`, `MAX_QUEUED_INPUTS`). Pacing alone does
    // not keep a walk under it: a server process that is not scheduled for more
    // than eight ticks finds nine or more inputs waiting at its next poll, and a
    // client that wakes late sends its backlog at once. On macOS CI the walker
    // ended where this walk is after 102 and after 99 of its 120 steps while the
    // ack said 120, and the test blamed the relay; stopping either process for
    // 450 ms mid-walk drops 19 to 21 inputs the same way. Within the window the
    // queue can never hold more than it keeps, so here an acked input is an
    // applied one however either process is scheduled: a stall only makes the
    // walk take longer.
    //
    // `jump: true` every tick, not just the one that clears a ledge: the land at
    // the start place is not flat (today a one-block rise stands half a block in
    // front of spawn), and `step()` only reads `jump` while `on_ground`, so this
    // is a continuous hop rather than a held key doing nothing after the first
    // press. Horizontal velocity is set from `move_axes` every tick whether or
    // not the player is airborne (`physics.rs`), so a hop costs no forward
    // distance; walking into the face of a rise does, until a hop clears it.
    const STEPS: u64 = 120;
    let forward = InputFrame {
        move_axes: [0.0, 0.0, 1.0],
        jump: true,
        ..InputFrame::default()
    };
    let window = MAX_QUEUED_INPUTS as u64;
    let tick = Duration::from_secs_f64(f64::from(cubara_sim::TICK_DT));
    let walk_start = Instant::now();
    // Input `n` is due `n - 1` ticks into the walk.
    let due = |n: u64| walk_start + tick * (n - 1) as u32;
    let (mut sent, mut acked, mut walked_to) = (0u64, 0u64, start);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some((seq, pos)) = newest_self_state(&mut walker) {
            (acked, walked_to) = (seq, pos);
        }
        if acked >= STEPS {
            break;
        }
        while sent < STEPS && sent - acked < window && Instant::now() >= due(sent + 1) {
            sent += 1;
            walker.send(ClientMessage::Input {
                seq: sent,
                frame: forward,
            });
        }
        assert!(
            Instant::now() < deadline,
            "the server applied {acked} of {STEPS} inputs in 20 s ({sent} sent) -- \
             inputs were lost on the way to the server, which is a different bug \
             than the watcher not being told"
        );
        assert!(
            !walker.is_closed(),
            "the server closed the walker's connection"
        );
        // Until the next input is due, or a moment while the ack is awaited.
        let wait = if sent < STEPS {
            due(sent + 1).saturating_duration_since(Instant::now())
        } else {
            Duration::ZERO
        };
        std::thread::sleep(wait.max(Duration::from_millis(1)));
    }

    // The walk itself, before anything about the relay: 120 ticks at
    // WALK_SPEED = 5 blocks/s and 60 ticks/s is 10 blocks of input, less the
    // ticks the walker spends against the face of a rise (today eight, 0.63
    // blocks). Every one of the 120 was applied (the window above), so a short
    // walk here is the land or the simulation, and names itself rather than
    // being read as a relay defect further down.
    let walked = (walked_to.x.to_f64() - start.x.to_f64()).abs()
        + (walked_to.z.to_f64() - start.z.to_f64()).abs();
    assert!(
        walked >= 8.0,
        "the server acked all {STEPS} inputs, none of them can have been discarded \
         (the walker never ran more than the queue ahead), and it moved the walker \
         only {walked:.2} blocks, from {:?} to {:?}: the land at the start place \
         stops it, or an applied input did not move it -- not a relay defect",
        start.to_f64(),
        walked_to.to_f64()
    );

    // **The relay.** The watcher assembles what it was told exactly as a real
    // client does -- through `OtherPlayers`, not by reading the messages by
    // hand, so this covers the client-side half as well as the wire -- and must
    // end up drawing the walker at exactly the position the server reported to
    // the walker after its last input: the same fixed-point position, not
    // "somewhere far enough". That position was published to every watcher in
    // the same tick it was reached (`tick_world` runs before `flush_effects`),
    // so the deadline only covers the socket.
    let want = walked_to.to_f64();
    let walker_drawn = |others: &OtherPlayers| {
        others
            .drawn(1.0)
            .into_iter()
            .find(|(who, _)| *who == walker_id)
            .map(|(_, p)| p.pos)
    };
    let mut others = OtherPlayers::new();
    let mut first: Option<[f64; 3]> = None;
    let deadline = Instant::now() + Duration::from_secs(20);
    let now = loop {
        for msg in watcher.poll() {
            if let ServerMessage::Effects(effects) = msg {
                for e in effects {
                    match e {
                        Effect::PlayerMoved {
                            who,
                            pos,
                            yaw,
                            pitch,
                        } => {
                            assert_ne!(
                                who, watcher_id,
                                "a client was sent its own pose as somebody else's"
                            );
                            others.moved(who, pos, yaw, pitch);
                            if first.is_none() {
                                first = walker_drawn(&others);
                            }
                        }
                        Effect::PlayerGone(who) => others.gone(who),
                        _ => {}
                    }
                }
            }
        }
        let now = walker_drawn(&others);
        if now == Some(want) || Instant::now() >= deadline {
            break now;
        }
        assert!(
            !watcher.is_closed(),
            "the server closed the watcher's connection"
        );
        std::thread::sleep(Duration::from_millis(20));
    };

    let known = others.len();
    let _ = std::fs::remove_dir_all(&world);
    assert_eq!(
        now,
        Some(want),
        "the watcher was never told the walker is where the server says it walked \
         to. Every input was applied, so this is a movement-relay defect. Players \
         it knows about: {known}, walker first seen at {first:?}"
    );
    // And it saw the walk, not a figure appearing at its end: the first place it
    // was told about is most of the walk away from the last. Not the full 10:
    // the first sighting can come a few ticks into the walk.
    let first = first.expect("seen at the end, so seen first");
    let moved = (want[0] - first[0]).abs() + (want[2] - first[2]).abs();
    assert!(
        moved >= 8.0,
        "the watcher only saw the last {moved:.2} blocks of the walk: first told \
         about the walker at {first:?}, which ended at {want:?}"
    );
}
