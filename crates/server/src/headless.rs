//! Running a world with nobody watching.
//!
//! # What this is, and what it is not
//!
//! It is the authoritative loop of `docs/RESEARCH_MULTIPLAYER.md` §3.3's
//! standalone deployment: load the world, tick it at a fixed rate, save it, shut
//! down cleanly. It is what `cubara-server` and `cubara server` both run.
//!
//! It is **not networked**. Nothing listens on a port, and no client can
//! connect. The loop that will service a socket is this loop — the socket is
//! the part that does not exist. Until it does, a dedicated server is a world
//! that keeps running rather than a world people can join.
//!
//! Building it in this order is deliberate. §8.5: the seam is cheap to move
//! while there is no netcode and expensive afterwards, so every piece that can
//! be built and *tested* before the transport should be. This is one: a
//! headless tick loop is testable to the tick, where a networked one is testable
//! to the flake.
//!
//! # The loop
//!
//! [`Session`] is the pure half — it advances by a tick count and never reads a
//! clock, so a test can run ten thousand ticks in a millisecond. [`run`] is the
//! half with the clock in it, and it is thin on purpose: everything worth
//! testing is on the other side of that line.

use crate::assets;
use crate::clock::Pacer;
use crate::net::{Acceptor, Link, NetLimits};
use crate::wire::{ClientMessage, ServerMessage};
use crate::{Action, Server};
use cubara_sim::{InputFrame, PlayerId, PlayerInputs};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};

/// How the server was asked to run.
pub struct Config {
    /// Where the world is saved and loaded from.
    pub world: PathBuf,
    /// Ticks per second. 60 matches `cubara_sim::TICK_DT`, and anything else is
    /// a different game — a world running at 30 is not the same world at half
    /// speed, because block timings are counted in ticks.
    pub tps: u32,
    /// How often to write the world to disk, in ticks.
    pub autosave_ticks: u64,
    /// Stop after this many ticks instead of running until interrupted. What
    /// makes the loop testable, and what a smoke test in CI uses.
    pub run_ticks: Option<u64>,
    /// Where to listen for clients, if anywhere (block 2.12).
    ///
    /// `None` is a world that runs with nobody able to join -- which is what
    /// this binary did before there was a protocol, and still the right default:
    /// opening a port should be something someone asked for.
    pub listen: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            world: assets::world_dir(),
            tps: 60,
            // Five minutes at 60 tps. Frequent enough that a power cut costs a
            // session rather than a world; rare enough that a big world is not
            // serialising itself constantly.
            autosave_ticks: 60 * 60 * 5,
            run_ticks: None,
            listen: None,
        }
    }
}

/// A world being run headlessly, advanced in whole ticks and never by seconds.
///
/// The clock is [`run`]'s business, not this type's — which is what makes the
/// loop testable, and what keeps this file inside Rule 1.
/// How many actions one client may have applied in a single tick (block 2.14).
///
/// See [`Session::collect_input`] for why the excess is dropped rather than
/// held over, and why the number is deliberately loose.
pub const MAX_ACTIONS_PER_TICK: usize = 8;

/// How many accepted-but-unseated connections a session will hold at once.
///
/// A connection costs a socket until it says `Hello`; a *player* costs a body
/// in the world and a per-client view. This is the bound on the first, and it
/// exists because the second used to have no bound at all (#232).
///
/// 16 is far above what a real join burst looks like (friends joining one
/// server) and small enough that a flood of silent sockets costs 16 reader
/// threads, not thousands.
pub const MAX_PENDING: usize = 16;

/// How many clients a session will seat at once.
///
/// A seated client costs a body, a view and a per-tick flush. Together with
/// [`MAX_PENDING`] this fixes the connection cap handed to the acceptor
/// ([`MAX_CONNECTIONS`]); both numbers live here so there is one place to
/// read them.
pub const MAX_CLIENTS: usize = 64;

/// Most sockets open at once, pending and seated together. Beyond this the
/// acceptor closes a connection before spawning any thread for it.
pub const MAX_CONNECTIONS: usize = MAX_PENDING + MAX_CLIENTS;

/// How many received-but-unapplied inputs one client may have queued.
///
/// The server applies one input per tick, so a jitter burst becomes a short
/// backlog that stays at its depth while the client keeps sending one per tick.
/// Without a bound a client could queue seconds of movement and have it replayed
/// later. Past this, the **oldest** are discarded (and counted as passed by the
/// ack); the client's next reconcile corrects the difference. Eight ticks is
/// ~130 ms, more than any jitter burst this protocol is for.
pub const MAX_QUEUED_INPUTS: usize = 8;

/// How long a connection may stay silent before it is dropped, in ticks.
///
/// 600 ticks is ten seconds at 60 tps, which is the same patience the client
/// already has: `Game::join_over` gives up waiting for its `Welcome` after ten
/// seconds. Both sides forgetting each other at the same moment is the property
/// worth having -- a server that waited longer would hold connections no client
/// is still interested in.
pub const HELLO_DEADLINE_TICKS: u32 = 600;

pub struct Session {
    pub server: Server,
    /// Ticks run since this session started. Not the world's tick count, which
    /// is `server.sim.tick` and survives a restart; this one is uptime.
    pub ticks: u64,
    /// The tick at which the world was last written to disk.
    last_save: u64,
    /// Where new clients arrive, when this world is listening (block 2.12).
    acceptor: Option<Acceptor>,
    /// One link per connected client, keyed by the player it drives.
    ///
    /// A `BTreeMap` for the reason everything else in this project is: the order
    /// clients are serviced must be a property of the id, not of whose packet
    /// landed first (Rule 1).
    clients: BTreeMap<PlayerId, Link<ServerMessage, ClientMessage>>,
    /// The last input sequence number applied, per client (block 2.12b).
    ///
    /// Echoed back in `Effect::SelfState` so a predicting client (block 2.13)
    /// knows which of its outstanding inputs the server has seen. Counted here
    /// rather than in `Server` because it is a property of the *connection*, and
    /// a world has no opinion about how many messages a link has carried.
    ///
    /// **Means exactly: every input up to this number has been applied** (or, if
    /// the queue overflowed, deliberately discarded -- see [`MAX_QUEUED_INPUTS`]).
    /// `0` means none yet, which is why the client counts from 1.
    last_seq: BTreeMap<PlayerId, u64>,
    /// Inputs received and not yet applied, per client, oldest first. One is
    /// consumed per tick, so the server steps a player exactly as often, and
    /// with exactly the same frames, as that player's prediction did.
    queued: BTreeMap<PlayerId, VecDeque<(u64, InputFrame)>>,
    /// Actions refused this session for exceeding [`MAX_ACTIONS_PER_TICK`].
    ///
    /// Counted rather than only logged, for two reasons. A server operator
    /// wants to know that a client is being throttled — a number climbing
    /// steadily is a script, and a log line lost among thousands is not. And a
    /// limit whose effect cannot be observed cannot be tested: the first
    /// version of this block's test asserted that the *constant* was a
    /// plausible size, which is a test that passes whether or not the code
    /// enforcing it exists.
    dropped_actions: u64,
    /// The most actions any one client has had applied in a single tick.
    ///
    /// The cap's actual invariant, and therefore what a test can assert without
    /// depending on timing: *how* a burst splits across ticks is a property of
    /// the socket, not of the limit, so counting refusals alone makes a test
    /// that fails on a slow runner and passes on a fast one.
    most_in_one_tick: usize,
    /// The save currently being written, if any (block 2.15).
    ///
    /// One at a time. A save asked for while one is in flight waits for it
    /// rather than queueing: a queue of world snapshots is a memory leak with a
    /// slow disk attached, and the newer save supersedes the older one anyway.
    writing: Option<std::thread::JoinHandle<()>>,
    /// Writer threads started, and writer threads waited for.
    ///
    /// They must be equal whenever no save is in flight. Counted rather than
    /// trusted because the failure they guard against is invisible: dropping a
    /// `JoinHandle` does not stop the thread, it *detaches* it, so a `save` that
    /// forgot to wait would leave an older writer running into the same
    /// directory as a newer one and nothing would look wrong until two saves
    /// interleaved on a slow disk.
    writers_started: u64,
    writers_joined: u64,
    /// Connections accepted but not yet seated: they have not said `Hello`.
    ///
    /// **The fix for #232.** Seating happened on `accept`, which meant a bare
    /// TCP connection -- one that opened and closed without sending a byte --
    /// became a player in the world, with an id and a view, that everyone
    /// nearby could see standing there with no colour. Waiting here costs a
    /// socket and nothing else.
    pending: Vec<Pending>,
    /// Connections refused because [`MAX_PENDING`] was already reached.
    ///
    /// Counted for the reason `dropped_actions` is: a limit whose effect cannot
    /// be observed cannot be tested, and a test that asserts the constant is a
    /// plausible size passes whether or not the code enforcing it exists.
    refused_connections: u64,
    /// Connections dropped for never saying `Hello` within
    /// [`HELLO_DEADLINE_TICKS`].
    silent_connections: u64,
}

/// One connection that has arrived but not yet introduced itself.
struct Pending {
    link: Link<ServerMessage, ClientMessage>,
    /// Ticks since it was accepted. Ticks rather than an `Instant` because the
    /// world is counted in ticks and nothing here may depend on wall-clock time
    /// (Rule 1) -- a deadline in seconds would make this loop's behaviour
    /// depend on how fast the machine ran it.
    waited: u32,
}

impl Session {
    /// Load every definition and the save at `cfg.world`, and report whether a
    /// world was restored or a fresh one generated.
    /// A session around a server that already exists.
    ///
    /// What a client hosting its own world builds before assets are loaded:
    /// `Game::new()` runs before a window does, so the world it will host cannot
    /// be read off disk yet. Everything else about hosting -- accepting,
    /// collecting input, flushing, autosaving -- is the same from the first
    /// tick, which is why this is a constructor rather than a second kind of
    /// session.
    pub fn around(server: Server, _cfg: &Config) -> Self {
        Self {
            server,
            ticks: 0,
            last_save: 0,
            acceptor: None,
            clients: BTreeMap::new(),
            last_seq: BTreeMap::new(),
            queued: BTreeMap::new(),
            dropped_actions: 0,
            most_in_one_tick: 0,
            writing: None,
            writers_started: 0,
            writers_joined: 0,
            pending: Vec::new(),
            refused_connections: 0,
            silent_connections: 0,
        }
    }

    pub fn open(cfg: &Config) -> Self {
        let mut server = Server::new();
        let loaded = server.open(&cfg.world);
        log::info!(
            "{} ({})",
            if loaded {
                "world loaded"
            } else {
                "new world generated"
            },
            cfg.world.display()
        );
        Self {
            server,
            ticks: 0,
            last_save: 0,
            acceptor: None,
            clients: BTreeMap::new(),
            last_seq: BTreeMap::new(),
            queued: BTreeMap::new(),
            dropped_actions: 0,
            most_in_one_tick: 0,
            writing: None,
            writers_started: 0,
            writers_joined: 0,
            pending: Vec::new(),
            refused_connections: 0,
            silent_connections: 0,
        }
    }

    /// Start listening, and report the address actually bound.
    ///
    /// Returned rather than only logged because a caller that asked for port 0
    /// -- every test does -- has no other way to find out which port it got.
    pub fn listen(&mut self, addr: &str) -> std::io::Result<std::net::SocketAddr> {
        self.listen_with(
            addr,
            NetLimits {
                max_connections: MAX_CONNECTIONS,
                ..NetLimits::default()
            },
        )
    }

    /// [`listen`](Self::listen) with explicit transport limits, so a test can
    /// reach a limit without thousands of ticks.
    pub fn listen_with(
        &mut self,
        addr: &str,
        limits: NetLimits,
    ) -> std::io::Result<std::net::SocketAddr> {
        let acceptor = Acceptor::bind_with(addr, limits)?;
        let bound = acceptor.addr();
        self.acceptor = Some(acceptor);
        // A world that is served is not also played here. Done at `listen`
        // rather than at `open` so that `--ticks` without `--listen` -- the
        // smoke test, and anyone running a world forward on purpose -- still has
        // a player for the simulation to be about.
        self.server.go_headless();
        Ok(bound)
    }

    /// Writer threads started but never waited for. Zero whenever no save is
    /// in flight; anything else is a detached writer.
    pub fn writers_outstanding(&self) -> u64 {
        self.writers_started - self.writers_joined
    }

    /// How many actions have been refused for exceeding
    /// [`MAX_ACTIONS_PER_TICK`] since this session started.
    pub fn dropped_actions(&self) -> u64 {
        self.dropped_actions
    }

    /// The most actions one client has had applied in a single tick. Never
    /// above [`MAX_ACTIONS_PER_TICK`], which is the whole claim.
    pub fn most_actions_in_one_tick(&self) -> usize {
        self.most_in_one_tick
    }

    /// Attach an already-connected client, and hand back its end of the link.
    ///
    /// The in-process join: no socket, no acceptor, no waiting. What
    /// singleplayer uses -- a client whose transport happens to be a channel --
    /// and what a test uses when it wants delivery to be a fact rather than a
    /// race.
    ///
    /// Goes through exactly the same `accept` path a TCP connection does, so
    /// nothing can be true here that would not be true over a wire (§2).
    pub fn attach(&mut self) -> Link<ClientMessage, ServerMessage> {
        // Same as `listen`: a world with clients is served, not played here. The
        // attached client *is* a player, so keeping the local one would leave a
        // second body standing on spawn -- the ghost, by another door.
        self.server.go_headless();
        let (server_side, client_side) = crate::net::local_pair();
        // **Seated without waiting for `Hello`, and that is deliberate.** The
        // wait added in #232 exists because a *remote* connection is an unknown
        // party until it says something. In-process there is no unknown party:
        // the caller holds the other end of this channel and is the client. So
        // this path seats directly, through the same `seat` the socket path
        // ends at -- what differs is when the colour arrives, not what seating
        // does.
        //
        // The consequence, said plainly rather than left to be discovered: the
        // pending queue is *not* exercised by the in-process path, so it is
        // covered by tests that drive it directly and by the socket tests,
        // never as a side effect of singleplayer.
        self.seat(server_side, None);
        client_side
    }

    /// How many connections are waiting to say `Hello`.
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Connections refused for exceeding [`MAX_PENDING`] or
    /// [`MAX_CONNECTIONS`].
    pub fn refused_connections(&self) -> u64 {
        self.refused_connections + self.acceptor.as_ref().map_or(0, |a| a.refused())
    }

    /// Connections dropped for never saying `Hello`.
    pub fn silent_connections(&self) -> u64 {
        self.silent_connections
    }

    /// How many clients are connected.
    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    /// Take in whoever has connected, and give each of them a player.
    ///
    /// The server assigns the `PlayerId`; the client is told which one it got in
    /// [`ServerMessage::Welcome`]. Section 3.4 -- a client may never be believed
    /// -- made structural: there is no message a client could send that names
    /// itself.
    ///
    /// The welcome carries the **seed**, not the world. Terrain is a pure
    /// function of it, so a joining client generates its own; what follows is
    /// the edit overlay for what that client can actually see, which is
    /// `snapshot_for` and therefore already interest-filtered (block 2.11).
    fn accept_new_clients(&mut self) {
        let Some(acceptor) = self.acceptor.as_mut() else {
            return;
        };
        let arrivals = acceptor.accepted();
        for link in arrivals {
            if self.pending.len() >= MAX_PENDING {
                // Dropped by falling out of scope, which closes the socket. The
                // alternative -- seating them anyway -- is the behaviour this
                // limit exists to prevent.
                self.refused_connections += 1;
                log::warn!(
                    "refusing a connection: {} already waiting to say hello",
                    self.pending.len()
                );
                continue;
            }
            self.pending.push(Pending { link, waited: 0 });
        }
    }

    /// Seat whoever has introduced themselves, and forget whoever never did.
    ///
    /// Runs before input is collected, so a client that says `Hello` and sends
    /// an input in the same breath is seated in time to be heard that tick
    /// rather than the next one.
    fn admit_pending(&mut self) {
        let mut admitted: Vec<(Link<ServerMessage, ClientMessage>, crate::wire::Shirt)> =
            Vec::new();
        let mut waiting = std::mem::take(&mut self.pending);

        waiting.retain_mut(|p| {
            // Only `Hello` is read here. Anything else a client sends before it
            // has been seated is discarded rather than queued: it was sent by
            // somebody who does not yet exist, and holding it would mean
            // holding unbounded input for a party that may never introduce
            // itself.
            let hello = p.link.poll().into_iter().find_map(|m| match m {
                ClientMessage::Hello(shirt) => Some(shirt),
                _ => None,
            });
            if let Some(shirt) = hello {
                // `retain_mut` cannot move the link out, so it is swapped for a
                // dead one and the real one carried away to be seated.
                let (dead, _) = crate::net::local_pair();
                admitted.push((std::mem::replace(&mut p.link, dead), shirt));
                return false;
            }
            if p.link.is_closed() {
                // The #232 case exactly: opened, said nothing, closed. The
                // world never knew about it, which is the whole point.
                return false;
            }
            p.waited += 1;
            if p.waited > HELLO_DEADLINE_TICKS {
                self.silent_connections += 1;
                log::warn!("dropping a connection that never said hello");
                return false;
            }
            true
        });

        self.pending = waiting;
        for (link, shirt) in admitted {
            if self.clients.len() >= MAX_CLIENTS {
                // Dropping the link closes its socket.
                self.refused_connections += 1;
                log::warn!("refusing a client: {MAX_CLIENTS} already seated");
                continue;
            }
            self.seat(link, Some(shirt));
        }
    }

    /// Seat one newly-connected client: give them a player, a view, and the
    /// handshake.
    ///
    /// Split out of `accept_new_clients` so that [`attach`](Self::attach) joins
    /// by the same route a socket does rather than by a parallel one that could
    /// drift.
    fn seat(
        &mut self,
        mut link: Link<ServerMessage, ClientMessage>,
        shirt: Option<crate::wire::Shirt>,
    ) {
        // From the *world*, not from a player. This used to read the local
        // player's spawn field, which is why a dedicated server needed a
        // player nobody was driving.
        let Some(spawn) = self.server.world_spawn() else {
            log::warn!("no spawn point yet -- refusing a connection until assets are set");
            return;
        };
        let (yaw, pitch) = self.server.world_look().unwrap_or_default();
        let player = cubara_sim::Player::new(spawn, yaw, pitch);
        let id = self.server.sim.join(player);
        self.server.open_view(id);
        self.server.driven.insert(id);

        let rules = match (&self.server.recipes, &self.server.smelting) {
            (Some(r), Some(s)) => crate::join::rules_fingerprint(r, s),
            _ => 0,
        };
        link.send(ServerMessage::Welcome {
            rules,
            seed: self.server.world.seed(),
            you: id,
            blocks: self
                .server
                .blocks_registry
                .as_ref()
                .map(|r| r.fingerprint())
                .unwrap_or(0),
            items: self
                .server
                .items
                .as_ref()
                .map(|r| r.fingerprint())
                .unwrap_or(0),
            tick: self.server.sim.tick,
        });
        // **The view's own backfill is the handshake.** `open_view` centres
        // the view, and a first centring makes everything in range newly
        // visible -- which is exactly what `snapshot_for` computes, plus the
        // players standing in it.
        //
        // This used to send `snapshot_for` and then *discard* what the view
        // had queued, on the grounds that the same edits must not go twice.
        // That was true when the view only backfilled edits. Since players
        // are backfilled too (and `snapshot_for` has never carried them),
        // the discard threw those away: a joining client was never told
        // about anybody already standing there, until they happened to move.
        // Two changes that were each correct alone.
        //
        // Draining the view instead of computing a second, nearly-identical
        // list also means there is one answer to "what can this client see"
        // rather than two that can drift.
        let handshake = self.server.drain_effects_for(id);
        log::info!(
            "player {id:?} joined; handshake is {} effects",
            handshake.len()
        );
        link.send(ServerMessage::Effects(handshake));
        self.clients.insert(id, link);
        // After the insert, so the new player is among the watchers told about
        // their own colour -- `note_shirt` publishes to everyone who can see
        // them, and that now includes them.
        if let Some(shirt) = shirt {
            self.server.note_shirt(id, shirt);
        }
    }

    /// Read whatever every client sent, and turn it into this tick's input.
    ///
    /// Inputs are queued per client and one is applied per tick: a client that
    /// sends faster than the world ticks does not get to move faster than it,
    /// and none of what it sent is silently skipped. Actions are applied in the order they arrived, per client, and
    /// clients are visited in id order.
    fn collect_input(&mut self) -> PlayerInputs {
        let mut inputs = PlayerInputs::default();
        let mut took_shirt: Vec<(PlayerId, crate::wire::Shirt)> = Vec::new();
        let last_seq = &mut self.last_seq;
        let queued = &mut self.queued;
        let dropped = &mut self.dropped_actions;
        let mut actions: Vec<(PlayerId, Action)> = Vec::new();
        let mut gone: Vec<PlayerId> = Vec::new();

        for (&who, link) in self.clients.iter_mut() {
            for msg in link.poll() {
                match msg {
                    // Already welcomed on accept; what it carries is the
                    // colour this client asked to be drawn in.
                    ClientMessage::Hello(shirt) => took_shirt.push((who, shirt)),
                    ClientMessage::Input { seq, frame } => {
                        // Block 2.14: the one place untrusted input enters the
                        // simulation, so the one place it is cleaned.
                        //
                        // Queued, not applied: one input per tick, in order, so
                        // the ack below can mean "applied". A seq that is not
                        // above everything already received is a duplicate or
                        // a reorder and is ignored.
                        let q = queued.entry(who).or_default();
                        let newest = q
                            .back()
                            .map(|&(s, _)| s)
                            .or_else(|| last_seq.get(&who).copied());
                        if newest.is_none_or(|n| seq > n) {
                            q.push_back((seq, frame.sanitized()));
                            while q.len() > MAX_QUEUED_INPUTS {
                                q.pop_front();
                            }
                        }
                    }
                    ClientMessage::Act(a) => {
                        // Block 2.14. A client that sends a thousand actions in
                        // one tick gets `MAX_ACTIONS_PER_TICK` of them and the
                        // rest are **dropped, not queued**: queueing turns a
                        // burst into the same burst arriving slightly later,
                        // which is the cheat with a delay on it rather than a
                        // cheat prevented.
                        //
                        // The number is generous on purpose. Ordinary play
                        // sends at most a click or two per tick, so this is far
                        // above anything a person produces and far below what a
                        // script would want -- a limit tight enough to argue
                        // about is a limit that eventually rejects a laggy
                        // client's legitimate catch-up.
                        let n = actions.iter().filter(|(p, _)| *p == who).count();
                        if n < MAX_ACTIONS_PER_TICK {
                            actions.push((who, a));
                        } else {
                            *dropped += 1;
                            log::debug!(
                                "{who:?} exceeded {MAX_ACTIONS_PER_TICK} actions in one tick"
                            );
                        }
                    }
                }
            }
            if link.is_closed() {
                gone.push(who);
            }
        }

        for &who in self.clients.keys() {
            let n = actions.iter().filter(|(p, _)| *p == who).count();
            self.most_in_one_tick = self.most_in_one_tick.max(n);
        }
        // One input per client per tick. With nothing queued the client is
        // **paused for the tick**, not stepped with `InputFrame::default()`: its
        // prediction took one step per input, so a step with no input behind it
        // is one the two sides could never agree on.
        for &who in self.clients.keys() {
            match self.queued.get_mut(&who).and_then(|q| q.pop_front()) {
                Some((seq, frame)) => {
                    self.last_seq.insert(who, seq);
                    inputs.set(who, frame);
                }
                None => inputs.pause(who),
            }
        }
        for (who, shirt) in took_shirt {
            self.server.note_shirt(who, shirt);
        }
        for (who, action) in actions {
            self.server.apply_as(who, action);
        }
        for who in gone {
            self.drop_client(who);
        }
        inputs
    }

    /// A client has hung up: forget its link, its view, and its player.
    ///
    /// Everyone still watching is told, so nobody is left drawing a person who
    /// left. What happens to their *things* is a gameplay question nobody has
    /// answered, so their inventory goes with them rather than being invented
    /// onto the floor.
    fn drop_client(&mut self, who: PlayerId) {
        log::info!("player {who:?} disconnected");
        self.clients.remove(&who);
        self.last_seq.remove(&who);
        self.queued.remove(&who);
        self.server.close_view(who);
        self.server.driven.remove(&who);
        self.server.sim.leave(who);
        self.server.announce_departure(who);
    }

    /// Hand each client what it is owed.
    fn flush_effects(&mut self) {
        // The correction first, so it is in the same batch as whatever else this
        // tick produced rather than trailing a tick behind it.
        for &who in self.clients.keys() {
            let seq = self.last_seq.get(&who).copied().unwrap_or(0);
            self.server.publish_self_state(who, seq);
        }
        // Items separately, and only when they changed -- an inventory is large
        // and changes rarely, where a pose is small and changes constantly.
        for who in self.clients.keys().copied().collect::<Vec<_>>() {
            self.server.publish_self_items(who);
        }
        for (&who, link) in self.clients.iter_mut() {
            let owed = self.server.drain_effects_for(who);
            if !owed.is_empty() {
                link.send(ServerMessage::Effects(owed));
            }
            link.send(ServerMessage::Tick(self.server.sim.tick));
        }
    }

    /// Advance the world by `ticks`, autosaving if enough have passed.
    ///
    /// **No input.** A dedicated server with nobody connected has no one
    /// pressing anything, and [`InputFrame::default`] is what "nobody is doing
    /// anything" means — not a special no-player code path, which would be a
    /// second implementation of the tick (Rule 5) and would drift.
    pub fn advance(&mut self, ticks: u64, cfg: &Config) {
        for _ in 0..ticks {
            self.accept_new_clients();
            self.admit_pending();
            let inputs = self.collect_input();
            self.server.tick_sim_all(&inputs);
            // Between the two halves: mining raycasts from the pose this tick
            // produced, and the break it completes is an edit the world half
            // then publishes. Reordering these would reorder the tick (Rule 1).
            self.server.tick_mining_all(&inputs);
            self.server.tick_world();
            self.flush_effects();
            self.ticks += 1;
        }
        if cfg.autosave_ticks > 0 && self.ticks - self.last_save >= cfg.autosave_ticks {
            // The autosave is the whole reason saving moved off the tick
            // loop, so it is the one caller that must not wait.
            self.save_in_background(&cfg.world);
        }
    }

    /// Write the world to disk and remember that we did.
    /// Write the world to `dir` and **wait for it**.
    ///
    /// The blocking one, and it keeps the plain name on purpose. Block 2.15
    /// moved saving onto a worker thread and gave `save` that behaviour, which
    /// turned every existing caller into a race: `a_world_survives_a_restart`
    /// saved and reopened the directory immediately, and started failing on
    /// macOS CI while passing on Windows and locally. Atomic writes mean the
    /// files it did see were whole — they were simply not all there yet.
    ///
    /// So the surprising behaviour got the surprising name. A caller that wants
    /// the tick loop back straight away asks for
    /// [`save_in_background`](Self::save_in_background) and says so.
    pub fn save(&mut self, dir: &Path) {
        self.save_in_background(dir);
        self.finish_save();
    }

    /// Start writing the world to `dir` and return immediately.
    ///
    /// **The world is not on disk when this returns.** Call
    /// [`finish_save`](Self::finish_save) before reading the directory, or use
    /// [`save`](Self::save), which is this plus that wait.
    ///
    /// What the autosave uses: the disk's latency is unbounded and a tick loop
    /// has no business waiting on it (block 2.15).
    pub fn save_in_background(&mut self, dir: &Path) {
        let Some(plan) = self.server.plan_save(dir) else {
            return;
        };
        // Wait for the previous writer before starting another, so there is
        // never more than one process writing into this directory.
        self.finish_save();
        let where_to = plan.dir().to_path_buf();
        self.writers_started += 1;
        self.writing = Some(std::thread::spawn(move || match plan.commit() {
            Ok(()) => log::info!("world saved to {}", where_to.display()),
            Err(e) => log::error!("could not save the world: {e}"),
        }));
        self.last_save = self.ticks;
    }

    /// Wait for any save still being written.
    ///
    /// Called before starting another and on shutdown. A process that exits
    /// with a writer mid-flight leaves exactly the half-written directory
    /// atomic writes exist to prevent -- each *file* would still be whole, but
    /// the set would be missing the ones the thread had not reached.
    pub fn finish_save(&mut self) {
        if let Some(handle) = self.writing.take() {
            // A writer thread that panicked has already logged it; there is
            // nothing useful to do here but carry on, and propagating it would
            // take a running server down over a failed autosave.
            let _ = handle.join();
            self.writers_joined += 1;
        }
    }

    /// One line of "is it alive and is it keeping up", for the operator.
    pub fn status(&self) -> String {
        format!(
            "tick {} (uptime {} ticks) — {} chunks simulating, {} block entities",
            self.server.sim.tick,
            self.ticks,
            self.server.world.chunk_states().active().count(),
            self.server.world.block_entity_positions().len(),
        )
    }
}

/// Run a world until `cfg.run_ticks` is reached, or forever.
///
/// The only function in this crate that knows what a second is, and it delegates
/// even that to [`Pacer`].
///
/// **Ctrl-C is not trapped.** Handling it means either a signal crate (a
/// dependency, which needs asking about) or a hand-rolled handler, and an
/// unhandled Ctrl-C loses at most `autosave_ticks` of world rather than the
/// world. `--ticks` is the clean shutdown that exists today, and it is the one
/// CI uses.
pub fn run(cfg: &Config) {
    let mut session = Session::open(cfg);
    let mut pacer = Pacer::new(cfg.tps);

    log::info!(
        "cubara-server: {} tps, autosave every {} ticks, world {}",
        cfg.tps,
        cfg.autosave_ticks,
        cfg.world.display()
    );
    match cfg.listen.as_deref() {
        Some(addr) => match session.listen(addr) {
            // **Printed, not only logged.** A caller that asked for port 0 --
            // every test does -- has to be told which port it got, and stdout is
            // the one channel a spawned process always has. The prefix is part
            // of the contract: `tests/two_processes.rs` parses this line.
            Ok(bound) => println!("cubara-server listening on {bound}"),
            Err(e) => {
                eprintln!("could not listen on {addr}: {e}");
                std::process::exit(1);
            }
        },
        None => log::info!("not listening — pass --listen <addr> to let clients connect"),
    }
    log::info!("{}", session.status());

    // A status line a minute: enough to see the world is alive, quiet enough to
    // leave running in a terminal.
    let status_every = cfg.tps as u64 * 60;
    let mut last_status = 0;
    let mut last_dropped = 0;

    loop {
        if let Some(limit) = cfg.run_ticks {
            if session.ticks >= limit {
                break;
            }
        }

        let mut owed = pacer.wait();
        if let Some(limit) = cfg.run_ticks {
            owed = owed.min(limit - session.ticks);
        }
        session.advance(owed, cfg);

        if pacer.dropped > last_dropped {
            log::warn!(
                "behind by {} ticks — the world is running slower than real time",
                pacer.dropped - last_dropped
            );
            last_dropped = pacer.dropped;
        }
        if session.ticks - last_status >= status_every {
            log::info!("{}", session.status());
            last_status = session.ticks;
        }
    }

    log::info!("{}", session.status());
    session.save(&cfg.world);
    // Explicit rather than left to `Drop`, so "stopped after N ticks" is the
    // last thing printed and means it: the world really is on disk by then.
    session.finish_save();
    log::info!("stopped after {} ticks", session.ticks);
}

impl Drop for Session {
    /// Never leave a save half-written.
    ///
    /// Every *file* would still be whole -- that is what atomic writes buy --
    /// but a writer killed part-way through leaves the set incomplete: newer
    /// regions with no header, or a header with no players. The shutdown path
    /// joins explicitly; this catches every other way a `Session` ends,
    /// including a test that drops one.
    fn drop(&mut self) {
        self.finish_save();
    }
}

/// Parse the dedicated server's arguments.
///
/// `args` is everything *after* the subcommand, so `cubara-server --tps 30` and
/// `cubara server --tps 30` hand this the identical slice. That is the point:
/// two entry points, one parser, one loop — Rule 5 applied to a CLI.
///
/// Hand-rolled rather than pulling in an argument-parsing crate: this is four
/// flags, and a new dependency is something to ask about, not to assume.
/// Unknown flags are an error rather than ignored — a typo'd `--tick 30`
/// silently running at 60 is the sort of thing an operator finds out about
/// hours later.
pub fn parse_args(args: &[String]) -> Result<Config, String> {
    let mut cfg = Config::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| -> Result<String, String> {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--world" => cfg.world = PathBuf::from(value("--world")?),
            "--tps" => {
                cfg.tps = value("--tps")?
                    .parse()
                    .map_err(|_| "--tps needs a number".to_string())?
            }
            "--autosave" => {
                cfg.autosave_ticks = value("--autosave")?
                    .parse()
                    .map_err(|_| "--autosave needs a number of ticks".to_string())?
            }
            "--ticks" => {
                cfg.run_ticks = Some(
                    value("--ticks")?
                        .parse()
                        .map_err(|_| "--ticks needs a number".to_string())?,
                )
            }
            "--listen" => cfg.listen = Some(value("--listen")?),
            "--help" | "-h" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown option {other}\n\n{USAGE}")),
        }
    }
    if cfg.tps == 0 {
        return Err("--tps must be at least 1".to_string());
    }
    Ok(cfg)
}

/// What both entry points print.
pub const USAGE: &str = "\
Run a Cubara world with no window and no GPU.

  cubara-server [options]      the dedicated server
  cubara server [options]      the same thing, from the game binary

  --world <dir>     world directory (default: saves/world)
  --tps <n>         ticks per second (default: 60 — anything else is a
                    different game, since block timings are counted in ticks)
  --autosave <n>    save every n ticks, 0 to disable (default: 18000, 5 min)
  --ticks <n>       run n ticks and exit, instead of running until interrupted
  --listen <addr>   accept clients on <addr>, e.g. 0.0.0.0:25650 or
                    127.0.0.1:0 to be given a free port. Without it the world
                    runs but nobody can join.
  -h, --help        this

Note: connections are neither authenticated nor encrypted. Anyone who can reach
the port can join and can edit the world. Do not expose this to the internet
yet -- untrusted clients are block 2.14.";

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cubara-headless-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn cfg_in(dir: PathBuf) -> Config {
        Config {
            world: dir,
            run_ticks: Some(0),
            ..Config::default()
        }
    }

    /// The claim the whole crate exists to make: a world runs, with no window,
    /// no adapter and no client.
    #[test]
    fn a_world_runs_headlessly() {
        let cfg = cfg_in(scratch("runs"));
        let mut s = Session::open(&cfg);
        let before = s.server.sim.tick;

        s.advance(600, &cfg); // ten seconds of world
        assert_eq!(s.ticks, 600);
        assert_eq!(
            s.server.sim.tick,
            before + 600,
            "the simulation advanced by exactly the ticks it was given"
        );
    }

    /// Ticking with nobody connected must not be a special code path — and the
    /// evidence is a furnace that smelts while nobody is watching it.
    ///
    /// This is the claim a dedicated server exists to make: the world does not
    /// stop when the player does. It runs through `tick_world`, which is the
    /// half a server with no players connected is entirely made of.
    #[test]
    fn a_furnace_smelts_with_nobody_playing() {
        let cfg = cfg_in(scratch("nobody"));
        let mut s = Session::open(&cfg);

        let items = s.server.items.as_ref().expect("assets are loaded");
        let raw_iron = items.id_of("cubara:raw_iron").expect("raw iron exists");
        let ingot = items.id_of("cubara:iron_ingot").expect("iron ingot exists");
        let plank = items.id_of("cubara:plank").expect("plank exists");

        // Right next to the player, so it is inside the simulation radius.
        let p = s
            .server
            .sim
            .player(s.server.local.expect("a local client"))
            .pos
            .to_f32();
        let pos = [p[0] as i32 + 1, p[1] as i32, p[2] as i32];
        {
            let world = Arc::make_mut(&mut s.server.world);
            world.add_furnace(pos);
            let f = world.furnace_at_mut(pos).expect("just added");
            f.input = Some((raw_iron, 1));
            // One plank burns the recipe's whole 200 ticks; twenty is fuel to
            // spare, so running out cannot be why this fails.
            f.fuel = Some((plank, 20));
        }

        // The recipe is 200 ticks; give it a little room.
        s.advance(260, &cfg);

        let f = s.server.world.furnace_at(pos).expect("still there");
        assert_eq!(
            f.output,
            Some((ingot, 1)),
            "nobody was playing, and the iron still smelted"
        );
    }

    /// Determinism, from the server's own entry point (Rule 1). Two sessions
    /// opened on the same seed and ticked the same number of times are the same
    /// world, byte for byte as the hash sees it.
    #[test]
    fn two_headless_sessions_agree() {
        let a_cfg = cfg_in(scratch("det-a"));
        let b_cfg = cfg_in(scratch("det-b"));
        let mut a = Session::open(&a_cfg);
        let mut b = Session::open(&b_cfg);

        a.advance(300, &a_cfg);
        b.advance(300, &b_cfg);

        assert_eq!(
            a.server.hash(),
            b.server.hash(),
            "two servers ran the same world and disagreed"
        );
    }

    /// A restart is not a new world: what the server saved is what it comes
    /// back to. This is the dedicated-server version of #179, and it goes
    /// through `Session` rather than through `Game`, so it holds for a host
    /// that has no client at all.
    #[test]
    fn a_world_survives_a_restart() {
        let dir = scratch("restart");
        let cfg = Config {
            world: dir.clone(),
            run_ticks: Some(0),
            // Never autosave: this asserts the explicit save, so an autosave
            // firing would hide a broken one.
            autosave_ticks: 0,
            ..Config::default()
        };

        let mut first = Session::open(&cfg);
        first.advance(120, &cfg);
        // An edit only a save can carry: dig out the block under the player.
        let p = first
            .server
            .sim
            .player(first.server.local.expect("a local client"))
            .pos
            .to_f32();
        let block = [p[0] as i32, p[1] as i32 - 2, p[2] as i32];
        first.server.break_at(block);
        let hash = first.server.hash();
        first.save(&dir);

        let second = Session::open(&cfg);
        assert_eq!(
            second.server.hash(),
            hash,
            "the world that came back is not the world that was saved"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `run` is the part with a clock in it, so it gets one test: that it
    /// terminates on `run_ticks` and leaves a save behind. Kept to a handful of
    /// ticks at a high rate so it costs milliseconds.
    #[test]
    fn run_stops_at_its_tick_limit_and_saves() {
        let dir = scratch("run");
        let cfg = Config {
            world: dir.clone(),
            tps: 10_000,
            run_ticks: Some(20),
            ..Config::default()
        };
        run(&cfg);
        assert!(
            dir.join("level.ron").exists(),
            "a clean shutdown writes the world"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_defaults_are_the_game_speed_and_the_game_world() {
        let cfg = parse_args(&[]).expect("no arguments is valid");
        assert_eq!(
            cfg.tps, 60,
            "60 tps is TICK_DT; anything else is a different game"
        );
        assert_eq!(cfg.world, assets::world_dir());
        assert_eq!(cfg.run_ticks, None, "a server runs until stopped");
    }

    #[test]
    fn every_flag_parses() {
        let args: Vec<String> = "--world /tmp/w --tps 30 --autosave 100 --ticks 5"
            .split(' ')
            .map(String::from)
            .collect();
        let cfg = parse_args(&args).expect("valid");
        assert_eq!(cfg.world, PathBuf::from("/tmp/w"));
        assert_eq!(cfg.tps, 30);
        assert_eq!(cfg.autosave_ticks, 100);
        assert_eq!(cfg.run_ticks, Some(5));
    }

    /// A typo must not silently run the default. `--tick 30` looks like it
    /// worked and is not what was asked for -- the operator finds out hours
    /// later, from the wrong numbers.
    #[test]
    fn a_typo_is_an_error_rather_than_a_default() {
        assert!(parse_args(&["--tick".into(), "30".into()]).is_err());
        assert!(
            parse_args(&["--tps".into()]).is_err(),
            "a flag with no value"
        );
        assert!(parse_args(&["--tps".into(), "nope".into()]).is_err());
        assert!(
            parse_args(&["--tps".into(), "0".into()]).is_err(),
            "zero tps never ticks"
        );
    }
}
