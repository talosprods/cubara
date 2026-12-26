//! Block 2.13 — prediction and reconciliation, tested against real latency.
//!
//! `docs/RESEARCH_MULTIPLAYER.md` §8.4 is the reason this block exists here and
//! not earlier:
//!
//! > Building them before there is latency means building them against a round
//! > trip that is always zero, which cannot show whether they work.
//!
//! The latency in this file is **simulated, in-process, and exact**: the harness
//! below holds every message for a fixed number of ticks before delivering it.
//! That is deliberate, and it is not a weaker substitute for testing over a real
//! socket. A test that drives two machines is testable to the flake; this one is
//! testable to the tick, and `CLAUDE.md` is explicit that what counts as
//! verification here is an automated check rather than something someone watched
//! once. The real socket has its own test (`two_processes.rs`), and it is a
//! different question: *does the wire work*, not *does the compensation work*.
//!
//! The number being compensated for is real, though. Measured between two
//! machines on a LAN while block 2.12b was being written: ~72 ms of TCP round
//! trip, which is between four and five ticks at 60 Hz. `LATENCY` below is four.

use cubara_server::predict::{Prediction, MAX_PENDING};
use cubara_server::{Effect, Server};
use cubara_sim::{InputFrame, Player, PlayerId, PlayerInputs, PlayerState, WorldHash, MAX_BREATH};
use cubara_voxel::{Angle, BlockId, ChunkCoord, FixedVec3};
use cubara_world::World;

/// One-way delay, in ticks. Four each way is ~133 ms round trip at 60 Hz —
/// slightly worse than the LAN measurement, which is the right side to err on.
const LATENCY: u64 = 4;

/// Walking forward, held.
/// How far the walking lane runs ahead of the client, in blocks.
const LANE_LENGTH: i32 = 90;

/// The pool `Harness::with_pool` digs into the lane: the cells from
/// `POOL_NEAR` to `POOL_FAR` blocks ahead of the client, `POOL_DEPTH` deep.
const POOL_NEAR: i32 = 6;
const POOL_FAR: i32 = 14;
const POOL_DEPTH: i32 = 4;

fn forward() -> InputFrame {
    InputFrame {
        move_axes: [0.0, 0.0, 1.0],
        ..InputFrame::default()
    }
}

/// A client, a server, and a wire between them that takes time.
///
/// Both directions are queues of `(deliver_at_tick, payload)`. Nothing is
/// handed over early, and nothing is handed over out of order — this models a
/// reliable ordered link, which is what `net::Link` is today.
struct Harness {
    server: Server,
    /// The id this client answers to *on the server*. Deliberately not
    /// `PlayerId::LOCAL`: the server's own local player is 0, and a test that
    /// used it would be testing the one case a real client never is in.
    me: PlayerId,
    /// The client's replica world, generated from the seed like a real one.
    world: World,
    client: Prediction,
    now: u64,
    up: Vec<(u64, u64, InputFrame)>,
    down: Vec<(u64, Vec<Effect>)>,
    /// The last sequence number the server has applied — what `Session` tracks
    /// per connection, done here by hand because this test is not a `Session`.
    last_seq: u64,
    /// What the client believed immediately after predicting each sequence
    /// number, kept so it can be checked against what the server later says
    /// about that same input.
    ///
    /// This is the recording that makes the central claim testable. Comparing
    /// the client's state *before and after* a correction is not enough, and
    /// the difference is the whole point: a client that is restored every tick
    /// and then steps once is never visibly yanked, yet it renders a full round
    /// trip in the past. That is precisely the defect prediction exists to
    /// prevent, and a before/after check cannot see it. Only asking "was the
    /// guess for input N right?" can.
    predicted: std::collections::HashMap<u64, PlayerState>,
    /// Corrections that disagreed with what the client had predicted for that
    /// same input.
    mispredictions: u32,
    /// Corrections checked against a recorded prediction, so a test cannot pass
    /// by never having compared anything.
    checked: u32,
    /// The cell the client's feet start in, at the near end of the lane: the
    /// lane's floor is the block under it, and it runs toward `-z`.
    lane: [i32; 3],
}

impl Harness {
    fn new() -> Self {
        let mut server = Server::new();
        server.open(std::path::Path::new(
            "cubara-nonexistent-prediction-fixture",
        ));
        server.place_player_on_ground();

        // A second player, six blocks along, so this client is never the
        // server's own local player.
        let ground = server.sim.player(server.local.expect("a local client")).pos;
        let me = server.sim.join(Player::new(
            FixedVec3::from_blocks(
                ground.x.floor_block() + 6,
                ground.y.floor_block(),
                ground.z.floor_block(),
            ),
            Angle::ZERO,
            Angle::ZERO,
        ));
        server.open_view(me);

        let seed = server.world.seed();
        let mut world = cubara_server::assets::world(seed);

        // A clear lane to walk down. Forward at yaw 0 is -Z, and the default
        // terrain beside the spawn has a step a walking player cannot climb:
        // measured, the client stopped 0.7 blocks along and then stood against
        // it for the rest of every test here, so "walks for 90 ticks" and
        // "predicts across a long walk" were tests of a player at rest. Both
        // sides get the same lane, so nothing below is a misprediction caused
        // by the harness itself.
        let (px, py, pz) = (
            ground.x.floor_block() + 6,
            // `pos` is the eye, 1.62 above the feet: two blocks down is the
            // block the feet are in.
            ground.y.floor_block() - 2,
            ground.z.floor_block(),
        );
        for z in (pz - LANE_LENGTH)..=(pz + 2) {
            for x in (px - 1)..=(px + 1) {
                for (dy, block) in [
                    (-1, BlockId::STONE),
                    (0, BlockId::AIR),
                    (1, BlockId::AIR),
                    (2, BlockId::AIR),
                    (3, BlockId::AIR),
                ] {
                    world.set_block(x, py + dy, z, block);
                    server.set_block([x, py + dy, z], block);
                }
            }
        }

        // The client starts from the state the handshake would have carried.
        let client = Prediction::new(seed, *server.sim.player(me));
        Self {
            server,
            me,
            world,
            client,
            now: 0,
            up: Vec::new(),
            down: Vec::new(),
            last_seq: 0,
            predicted: std::collections::HashMap::new(),
            mispredictions: 0,
            checked: 0,
            lane: [px, py, pz],
        }
    }

    /// The same, with **a pool in the lane** (issue #343): four blocks of
    /// water, three wide and nine long, its top level with the lane's floor,
    /// its near end six blocks ahead of the client. Walled and floored in stone
    /// on both sides, so nothing about it depends on what the terrain under
    /// the lane happens to be.
    ///
    /// Placed by edits, on the server and on the replica alike: the way a
    /// client learns of any block it did not generate.
    fn with_pool() -> Self {
        let mut h = Self::new();
        let water = h.server.terrain().water;
        let [px, py, pz] = h.lane;
        let mut set = |pos: [i32; 3], block: BlockId| {
            h.world.set_block(pos[0], pos[1], pos[2], block);
            h.server.set_block(pos, block);
        };
        for z in (pz - POOL_FAR - 1)..=(pz - POOL_NEAR + 1) {
            for x in (px - 2)..=(px + 2) {
                for y in (py - POOL_DEPTH - 1)..=(py - 1) {
                    let inside = (px - 1..=px + 1).contains(&x)
                        && (pz - POOL_FAR..=pz - POOL_NEAR).contains(&z)
                        && y >= py - POOL_DEPTH;
                    set([x, y, z], if inside { water } else { BlockId::STONE });
                }
            }
        }
        h
    }

    /// The pool of [`Self::with_pool`] with **a bank of stone `height` blocks
    /// high at its far end**, on the lane's floor: the water's surface is the
    /// floor's top, so a bank of one block has its top one block over it.
    fn with_bank(height: i32) -> Self {
        let mut h = Self::with_pool();
        let [px, py, pz] = h.lane;
        for z in (pz - POOL_FAR - 12)..=(pz - POOL_FAR - 1) {
            for x in (px - 1)..=(px + 1) {
                for y in py..(py + height) {
                    h.world.set_block(x, y, z, BlockId::STONE);
                    h.server.set_block([x, y, z], BlockId::STONE);
                }
            }
        }
        h
    }

    /// How far the client's feet are under the lane's floor, in blocks, as
    /// the client believes them: zero on the lane, four on the pool's bed.
    fn depth_below_the_lane(&self) -> f32 {
        // The eye is 1.62 over the feet.
        self.lane[1] as f32 - (self.believed().pos.y.to_f32() - 1.62)
    }

    /// One tick of everything: the client acts, the wire delivers what is due,
    /// the server steps, and the client is corrected by whatever has arrived.
    fn tick(&mut self, frame: InputFrame) {
        let blocks = self.server.terrain();

        // 1. The client acts on its own input immediately.
        if let Some(seq) = self.client.predict(frame, &mut self.world, blocks) {
            self.predicted.insert(seq, self.client.player().state());
            self.up.push((self.now + LATENCY, seq, frame));
        }

        // 2. Whatever has reached the server by now.
        let mut inputs = PlayerInputs::default();
        let due: Vec<(u64, InputFrame)> = self
            .up
            .iter()
            .filter(|&&(at, _, _)| at <= self.now)
            .map(|&(_, seq, f)| (seq, f))
            .collect();
        self.up.retain(|&(at, _, _)| at > self.now);
        for (seq, f) in due {
            inputs.set(self.me, f);
            self.last_seq = self.last_seq.max(seq);
        }

        // 3. The server steps, then says what it thinks.
        self.server.tick_sim_all(&inputs);
        self.server.tick_world();
        self.server.publish_self_state(self.me, self.last_seq);
        let owed = self.server.drain_effects_for(self.me);
        if !owed.is_empty() {
            self.down.push((self.now + LATENCY, owed));
        }

        // 4. Whatever has reached the client by now.
        let arrived: Vec<Vec<Effect>> = self
            .down
            .iter()
            .filter(|&&(at, _)| at <= self.now)
            .map(|(_, fx)| fx.clone())
            .collect();
        self.down.retain(|&(at, _)| at > self.now);
        for fx in arrived {
            self.deliver(fx, blocks);
        }

        self.now += 1;
    }

    /// Apply one batch exactly as a client would: edits onto the replica first,
    /// then the correction — so a replay runs against a world that already has
    /// the changes the same batch brought.
    fn deliver(&mut self, effects: Vec<Effect>, blocks: cubara_world::TerrainBlocks) {
        let mut correction: Option<(u64, PlayerState)> = None;
        for e in effects {
            match e {
                Effect::Edit { .. } | Effect::Edits { .. } => {
                    for (pos, block) in e.edits() {
                        self.world.set_block(pos[0], pos[1], pos[2], block);
                    }
                }
                Effect::SelfState { seq, state } => correction = Some((seq, state)),
                _ => {}
            }
        }
        if let Some((seq, state)) = correction {
            // The claim, checked at the only moment it can be: the server has
            // now applied input `seq`, and the client predicted a state for
            // that same input some ticks ago. If prediction works, they agree.
            if let Some(&guess) = self.predicted.get(&seq) {
                self.checked += 1;
                if guess != state {
                    self.mispredictions += 1;
                }
            }
            self.client.reconcile(seq, state, &mut self.world, blocks);
        }
    }

    /// Run until the wire is empty and both sides have stopped changing, so the
    /// two states can be compared without one of them being mid-flight.
    fn settle(&mut self) {
        for _ in 0..(LATENCY * 4 + 8) {
            self.tick(InputFrame::default());
        }
    }

    fn believed(&self) -> PlayerState {
        self.client.player().state()
    }

    fn authoritative(&self) -> PlayerState {
        self.server.sim.player(self.me).state()
    }
}

// ---------------------------------------------------------------------------
// What prediction buys
// ---------------------------------------------------------------------------

/// The whole product of the block, measured as a tick count.
///
/// With a round trip of `2 * LATENCY`, a client that did not predict could not
/// move before tick `2 * LATENCY` — the server has not even *seen* the input
/// until `LATENCY`. A predicting client moves on the tick the key went down.
#[test]
fn the_player_moves_on_the_tick_the_key_was_pressed() {
    let mut h = Harness::new();
    let start = h.believed().pos;

    h.tick(forward());

    // Asserted on `z` alone, which is the axis `forward` drives at yaw zero.
    // Not on the whole position: gravity moves `y` on both sides every tick
    // whether or not anyone pressed anything, so comparing positions would
    // conflate "the input arrived" with "time passed" and the test would pass
    // for the wrong reason.
    assert_ne!(
        h.believed().pos.z,
        start.z,
        "the client did not move on the tick it pressed forward; \
         prediction is not doing anything"
    );
    assert_eq!(
        h.authoritative().pos.z,
        start.z,
        "the server moved along the input axis before the input could possibly \
         have reached it — the harness is not actually delaying anything, so \
         this test proves nothing"
    );
}

/// Prediction is a guess, and the guess has to be right.
///
/// The client walks for a while under latency, then everything drains. If
/// prediction and reconciliation agree with the server, the two states are
/// **identical** at the end — not close, identical, because both sides ran the
/// same integer tick over the same world.
#[test]
fn prediction_converges_on_what_the_server_later_says() {
    let mut h = Harness::new();
    let start_z = h.believed().pos.z;
    for _ in 0..90 {
        h.tick(forward());
    }
    h.settle();

    assert_eq!(
        h.believed(),
        h.authoritative(),
        "the client and the server disagree about where the client is after \
         everything has been delivered"
    );
    let walked = start_z.floor_block() - h.believed().pos.z.floor_block();
    assert!(
        walked >= 5,
        "the player walked only {walked} blocks of -Z in 90 ticks (start {:?}, ended at {:?}), so this          proved nothing about prediction",
        start_z,
        h.believed().pos
    );
}

/// **The central claim**: the guess is right.
///
/// For every input the client predicted, the server later reports the state it
/// reached applying that same input — and the two must be identical, because
/// both ran the same integer tick over the same world.
///
/// Asserted this way rather than by watching for a visible jump at correction
/// time, and the difference matters more than it looks. Deleting the replay
/// from `reconcile` — the heart of this block — leaves a client that is
/// restored every tick and steps once, which never jumps and is always a full
/// round trip behind. A before/after check calls that correct. This one does
/// not, and it was written after the before/after version failed to notice the
/// replay had been removed.
#[test]
fn every_prediction_matches_what_the_server_later_reports() {
    let mut h = Harness::new();
    // Prime, and the length is not arbitrary. Two things have to finish before
    // a prediction can be expected to be right, and the second is the longer:
    //
    // 1. The round trip has to fill. Until the client's first input has been
    //    all the way there and back, the server has been ticking this player
    //    with no input at all, so the client genuinely is wrong.
    // 2. The player has to come to rest on the terrain. This client spawns at
    //    another player's ground height six blocks away, so it starts by
    //    falling and stepping onto whatever is actually under it — and while
    //    that is resolving, the two sides are a step apart for real.
    //
    // Both are the system working. A client that joins mid-world is wrong until
    // it has been corrected, which is what correction is for. Measured: this
    // settles by tick ~24, and 40 leaves room without hiding a regression,
    // because a defect that survived settling would still be caught over the
    // 120 ticks below.
    for _ in 0..40 {
        h.tick(forward());
    }
    h.mispredictions = 0;
    h.checked = 0;

    for _ in 0..120 {
        h.tick(forward());
    }

    assert!(
        h.checked > 100,
        "only {} predictions were ever checked against the server; the test \
         is not comparing anything",
        h.checked
    );
    assert_eq!(
        h.mispredictions, 0,
        "{} of {} predictions disagreed with what the server later reported \
         for the same input",
        h.mispredictions, h.checked
    );
}

/// Entering, flying and leaving Spectator (#305) are predicted exactly: the
/// camera and the frozen body are both player state, driven by the same input
/// stream on both sides, so no prediction across the whole round trip may
/// disagree with the server.
///
/// Flies up and forward, so the camera really leaves the body -- and checks
/// that it did, and that the body was waiting where F4 was pressed.
#[test]
fn entering_flying_and_leaving_spectator_is_predicted_exactly() {
    let f4 = InputFrame {
        toggle_spectate: true,
        ..InputFrame::default()
    };
    let fly = InputFrame {
        move_axes: [0.0, 1.0, 1.0],
        ..InputFrame::default()
    };
    let mut h = Harness::new();
    // Settle first, for the reasons `every_prediction_matches_...` gives.
    for _ in 0..40 {
        h.tick(forward());
    }
    for _ in 0..(LATENCY * 2 + 2) {
        h.tick(InputFrame::default());
    }
    h.mispredictions = 0;
    h.checked = 0;

    let body = h.believed().pos;
    h.tick(f4);
    for _ in 0..60 {
        h.tick(fly);
    }
    let flying = h.believed();
    let camera = flying
        .spectating
        .expect("F4 should have started spectating")
        .pos;
    assert_eq!(flying.pos, body, "the body moved while spectating");
    assert!(
        camera.y > body.y,
        "the camera never left the body ({camera:?} vs {body:?}), so this proved nothing"
    );
    h.tick(f4);
    for _ in 0..30 {
        h.tick(InputFrame::default());
    }
    h.settle();

    assert!(
        h.believed().spectating.is_none(),
        "F4 again should have left"
    );
    assert!(h.checked > 80, "only {} predictions checked", h.checked);
    assert_eq!(
        h.mispredictions, 0,
        "{} of {} predictions disagreed with the server around Spectator",
        h.mispredictions, h.checked
    );
    assert_eq!(h.believed(), h.authoritative());
}

// ---------------------------------------------------------------------------
// Through water (block 3.1e, issue #343)
// ---------------------------------------------------------------------------

/// A scripted swim: walk off the lane into the pool, sink to its bed and
/// stand there with the eye under water, swim up and across holding jump,
/// climb out at the far end and walk on.
fn swim_script() -> Vec<InputFrame> {
    let swim = InputFrame {
        // The vertical axis is jump held: it is what swims up.
        move_axes: [0.0, 1.0, 1.0],
        ..InputFrame::default()
    };
    let mut script = Vec::new();
    script.extend(std::iter::repeat_n(forward(), 150));
    script.extend(std::iter::repeat_n(InputFrame::default(), 150));
    script.extend(std::iter::repeat_n(swim, 200));
    script.extend(std::iter::repeat_n(forward(), 60));
    script
}

/// What a run of [`swim_script`] went through, as the client believed it.
struct Swim {
    harness: Harness,
    deepest: f32,
    least_breath: i16,
    /// Ticks the client believed itself sinking faster than the water lets it.
    too_fast: u32,
}

fn swim() -> Swim {
    let mut h = Harness::with_pool();
    let script = swim_script();
    let (mut deepest, mut least_breath, mut too_fast) = (0.0f32, MAX_BREATH, 0);
    for (i, frame) in script.iter().enumerate() {
        if i == 40 {
            // Settled, for the reasons `every_prediction_matches_...` gives.
            h.mispredictions = 0;
            h.checked = 0;
        }
        h.tick(*frame);
        let depth = h.depth_below_the_lane();
        deepest = deepest.max(depth);
        least_breath = least_breath.min(h.believed().breath);
        // In the pool with the whole box under the lane's floor, nothing
        // sinks faster than 2 blocks/s.
        if depth > 0.5 && h.believed().velocity.y < cubara_voxel::Fixed::from_blocks(-2) {
            too_fast += 1;
        }
    }
    h.settle();
    Swim {
        harness: h,
        deepest,
        least_breath,
        too_fast,
    }
}

/// **Prediction and the server agree through a swim, and a swim is
/// deterministic** (issue #343's done-when).
///
/// The water's rules and the breath run inside `Sim::tick`, which is the
/// server's tick and the client's prediction both -- so there is one
/// implementation to disagree with itself, and this shows that it does not:
/// every state the client guessed under four ticks of latency, into the
/// water, under it and out again, is the state the server later reported
/// for that input. Breath is part of that state.
///
/// Then the same script again, from nothing: the two servers' worlds hash
/// alike, at one worker and at six.
#[test]
fn swimming_is_deterministic() {
    let a = swim();
    let h = &a.harness;

    // The script did what it says, or everything below proves nothing.
    assert!(
        a.deepest > POOL_DEPTH as f32 - 0.1,
        "never reached the bed: {} blocks down",
        a.deepest
    );
    assert!(
        a.least_breath < MAX_BREATH - 100,
        "the eye was hardly under water: breath never below {}",
        a.least_breath
    );
    assert_eq!(a.too_fast, 0, "sank faster than 2 blocks/s in the pool");
    let end = h.believed();
    let far_bank = h.lane[2] - POOL_FAR - 1;
    assert!(
        end.on_ground
            && end.pos.z.floor_block() < far_bank
            && a.harness.depth_below_the_lane().abs() < 0.01,
        "did not climb out at the far end: at {:?}, {} under the lane",
        end.pos,
        a.harness.depth_below_the_lane()
    );
    assert_eq!(end.breath, MAX_BREATH, "and has its breath back");

    // The claim: every guess was right.
    assert!(
        h.checked > 500,
        "only {} predictions were checked against the server",
        h.checked
    );
    assert_eq!(
        h.mispredictions, 0,
        "{} of {} predictions disagreed with the server through the swim",
        h.mispredictions, h.checked
    );
    assert_eq!(h.believed(), h.authoritative());

    // And the swim replayed reaches the same world, however it is hashed.
    let b = swim();
    let blocks = h.server.terrain();
    let [px, py, pz] = h.lane;
    let mid = ChunkCoord::from_block(px, py, pz - (POOL_NEAR + POOL_FAR) / 2);
    let region: Vec<ChunkCoord> = (-1..=1)
        .flat_map(|x| {
            (-1..=1).flat_map(move |y| {
                (-1..=1).map(move |z| ChunkCoord::new(mid.x + x, mid.y + y, mid.z + z))
            })
        })
        .collect();
    let hash = |s: &Swim, workers: usize| {
        WorldHash::compute(
            &s.harness.server.sim,
            &s.harness.server.world,
            &region,
            blocks,
            workers,
        )
    };
    assert_eq!(hash(&a, 1), hash(&b, 1), "the same swim, twice");
    assert_eq!(hash(&a, 1), hash(&a, 6), "one worker and six");
    assert_eq!(hash(&b, 1), hash(&b, 6));
}

/// The swim of [`swim_script`] across a pool whose far end is a bank
/// `height` blocks high; returns the harness with the predictions checked.
fn swim_to_a_bank(height: i32) -> Harness {
    let mut h = Harness::with_bank(height);
    for (i, frame) in swim_script().iter().enumerate() {
        if i == 40 {
            h.mispredictions = 0;
            h.checked = 0;
        }
        h.tick(*frame);
    }
    h.settle();
    h
}

/// **A swimmer climbs out onto a bank one block high, and the client
/// predicted it as the server did** (the lift is in `physics::step`, which is
/// the server's tick and the prediction both).
#[test]
fn a_swimmer_climbs_onto_a_one_block_bank_and_prediction_agrees() {
    let h = swim_to_a_bank(1);
    let end = h.believed();
    let [_, py, pz] = h.lane;
    assert!(
        end.on_ground && end.pos.z.floor_block() < pz - POOL_FAR - 1,
        "did not get onto the bank: at {:?}",
        end.pos
    );
    // Standing on the bank: its top is a block over the lane's floor top.
    let feet = end.pos.y.to_f32() - 1.62;
    assert!(
        (feet - (py + 1) as f32).abs() < 0.01,
        "feet at {feet}, the lane floor at {py}"
    );
    assert!(h.checked > 500, "only {} predictions checked", h.checked);
    assert_eq!(h.mispredictions, 0, "prediction disagreed with the server");
    assert_eq!(h.believed(), h.authoritative());
}

/// **A bank level with the water is walked onto without a hop**, and the
/// client predicted that too: on no tick does the client believe the feet
/// more than a hair over the lane's floor.
#[test]
fn a_level_bank_is_walked_onto_without_a_hop_and_prediction_agrees() {
    let mut h = Harness::with_bank(0);
    let mut highest = f32::MIN;
    for (i, frame) in swim_script().iter().enumerate() {
        if i == 40 {
            h.mispredictions = 0;
            h.checked = 0;
        }
        h.tick(*frame);
        // From the settled ticks on: the client starts above the lane and
        // lands on it first.
        if i >= 40 {
            highest = highest.max(-h.depth_below_the_lane());
        }
    }
    h.settle();
    assert!(
        highest <= 0.01,
        "the feet came {highest} over the level bank"
    );
    assert!(h.believed().pos.z.floor_block() < h.lane[2] - POOL_FAR - 1);
    assert!(h.checked > 500, "only {} predictions checked", h.checked);
    assert_eq!(h.mispredictions, 0, "prediction disagreed with the server");
}

/// A bank two blocks high stays a wall, on both sides alike.
#[test]
fn a_two_block_bank_stays_a_wall_and_prediction_agrees() {
    let h = swim_to_a_bank(2);
    let end = h.believed();
    let [_, _, pz] = h.lane;
    assert!(
        end.pos.z.floor_block() >= pz - POOL_FAR - 1,
        "went through the bank: at {:?}",
        end.pos
    );
    assert!(
        h.depth_below_the_lane() > -0.5,
        "was lifted over a two block bank"
    );
    assert!(h.checked > 500, "only {} predictions checked", h.checked);
    assert_eq!(h.mispredictions, 0, "prediction disagreed with the server");
    // (No end-state comparison: the swimmer is still sinking, one
    // tick of latency apart.)
}

// ---------------------------------------------------------------------------
// When the client is wrong
// ---------------------------------------------------------------------------

/// Prediction is for latency, never for truth (§3.4).
///
/// The server drops a solid block into this client's path. For `LATENCY` ticks
/// the client does not know it is there and happily predicts through it; then
/// the edit and the correction arrive together and the server's answer wins.
#[test]
fn a_correction_wins_when_the_client_was_wrong() {
    let mut h = Harness::new();
    for _ in 0..(LATENCY * 2 + 2) {
        h.tick(forward());
    }

    // A wall ahead of where the player is walking, at body height. Forward at
    // yaw 0 is -Z (`horizontal_axes`), so ahead is `z - dz`; the first version
    // of this test built it at `z + dz`, behind the walker, and passed with no
    // collision at all.
    let p = h.authoritative().pos;
    let start_z = p.z;
    h.mispredictions = 0;
    for dy in 0..3 {
        for dz in 1..4 {
            h.server.set_block(
                [
                    p.x.floor_block(),
                    p.y.floor_block() - 1 + dy,
                    p.z.floor_block() - dz,
                ],
                BlockId::STONE,
            );
        }
    }

    for _ in 0..60 {
        h.tick(forward());
    }
    h.settle();

    assert!(
        h.mispredictions > 0,
        "the client never mispredicted, so the wall was never in its way and          this test exercised no correction"
    );
    let walked = start_z.floor_block() - h.authoritative().pos.z.floor_block();
    assert!(
        (0..=4).contains(&walked),
        "the player walked {walked} blocks into a wall 1..4 blocks ahead;          the server's collision did not stop it"
    );
    assert_eq!(
        h.believed(),
        h.authoritative(),
        "the client kept its own answer after the server disagreed — \
         a client is never to be believed about where it is"
    );
}

// ---------------------------------------------------------------------------
// The protocol's sharp edges
// ---------------------------------------------------------------------------

/// A stale or duplicated correction must never rewind the player.
///
/// TCP delivers in order, so this cannot happen today. It is checked because
/// the check is what makes a future UDP link a rewiring rather than a rewrite —
/// and because a rewind is invisible in a log and obvious on screen.
#[test]
fn a_stale_correction_is_ignored() {
    let mut server = Server::new();
    server.open(std::path::Path::new(
        "cubara-nonexistent-prediction-fixture",
    ));
    server.place_player_on_ground();
    let blocks = server.terrain();
    let seed = server.world.seed();
    let mut world = cubara_server::assets::world(seed);
    let start = *server.sim.player(server.local.expect("a local client"));
    let mut client = Prediction::new(seed, start);

    for _ in 0..10 {
        client.predict(forward(), &mut world, blocks);
    }

    let mut recent = start.state();
    recent.pos = FixedVec3::from_blocks(10, 40, 10);
    client.reconcile(5, recent, &mut world, blocks);
    let after_recent = client.player().state();

    let mut ancient = start.state();
    ancient.pos = FixedVec3::from_blocks(-99, 40, -99);
    client.reconcile(3, ancient, &mut world, blocks);

    assert_eq!(
        client.player().state(),
        after_recent,
        "a correction older than one already applied rewound the player"
    );
    assert_eq!(client.acked(), 5, "the stale correction moved the ack back");
}

/// A correction carrying the sequence number already acknowledged is **not**
/// stale, and dropping it would be a slow desync.
///
/// The server sends one every tick whether or not new input arrived, so a client
/// standing still sees the same `seq` over and over while gravity keeps changing
/// the state it names. This is the case a naive `seq <= acked` check breaks.
#[test]
fn a_repeat_of_the_same_sequence_still_applies() {
    let mut server = Server::new();
    server.open(std::path::Path::new(
        "cubara-nonexistent-prediction-fixture",
    ));
    server.place_player_on_ground();
    let blocks = server.terrain();
    let seed = server.world.seed();
    let mut world = cubara_server::assets::world(seed);
    let start = *server.sim.player(server.local.expect("a local client"));
    let mut client = Prediction::new(seed, start);

    let seq = client
        .predict(InputFrame::default(), &mut world, blocks)
        .expect("a sequence number");

    let mut first = start.state();
    first.pos = FixedVec3::from_blocks(5, 40, 5);
    client.reconcile(seq, first, &mut world, blocks);

    let mut second = start.state();
    second.pos = FixedVec3::from_blocks(5, 30, 5);
    client.reconcile(seq, second, &mut world, blocks);

    assert_eq!(
        client.player().state().pos.y,
        second.pos.y,
        "a second correction under the same sequence number was dropped; \
         a standing-still client would stop being corrected at all"
    );
}

/// An unanswered client stops guessing rather than growing without bound.
///
/// The failure this prevents only happens on a bad connection, which is exactly
/// when nobody is in a position to debug it.
#[test]
fn an_unacknowledged_client_stops_predicting_rather_than_growing() {
    let mut server = Server::new();
    server.open(std::path::Path::new(
        "cubara-nonexistent-prediction-fixture",
    ));
    server.place_player_on_ground();
    let blocks = server.terrain();
    let seed = server.world.seed();
    let mut world = cubara_server::assets::world(seed);
    let start = *server.sim.player(server.local.expect("a local client"));
    let mut client = Prediction::new(seed, start);

    for _ in 0..(MAX_PENDING * 2) {
        client.predict(forward(), &mut world, blocks);
        assert!(
            client.pending_len() <= MAX_PENDING,
            "the unacknowledged-input log grew past its bound"
        );
    }

    assert!(
        client.is_stalled(),
        "a client with no acknowledgement for {MAX_PENDING} ticks kept guessing"
    );
    assert_eq!(
        client.predict(forward(), &mut world, blocks),
        None,
        "a stalled client still handed out sequence numbers to send"
    );

    // The next correction is truth, and prediction resumes from it.
    let mut rescue = start.state();
    rescue.pos = FixedVec3::from_blocks(3, 40, 3);
    client.reconcile(500, rescue, &mut world, blocks);

    assert!(
        !client.is_stalled(),
        "the correction did not restart prediction"
    );
    assert_eq!(
        client.player().state().pos,
        rescue.pos,
        "the client did not accept the correction as truth after stalling"
    );
    assert!(
        client.predict(forward(), &mut world, blocks).is_some(),
        "prediction did not resume after the stall was cleared"
    );
}

// ---------------------------------------------------------------------------
// Against a real `Session`: what the server acknowledges means "applied"
// ---------------------------------------------------------------------------

/// A client predicting against the real server loop, over a link that delays,
/// bunches and starves its inputs.
///
/// The harness above applies inputs by hand, so it can never notice what
/// `Session::collect_input` does with them -- which is where the defect was:
/// two inputs arriving in one tick were collapsed to the last but *both*
/// acknowledged, a tick with none stepped the player with a default input the
/// client never predicted, and `0` was acknowledged before anything was applied.
/// All three make the ack mean something other than "applied", and the client
/// replays from the ack.
///
/// The assertion is the same one the central claim above makes -- the state the
/// server reports for input N is identical to what the client predicted for N --
/// but through the real queue, with a tick that delivers two inputs and ticks
/// that deliver none.
#[test]
fn acks_mean_applied_through_a_bunched_and_starved_link() {
    use cubara_server::headless::{Config, Session};
    use cubara_server::wire::{ClientMessage, ServerMessage, Shirt};

    let cfg = Config {
        world: std::path::PathBuf::from("cubara-nonexistent-prediction-session-fixture"),
        autosave_ticks: 0,
        ..Config::default()
    };
    let mut session = Session::open(&cfg);
    let mut link = session.attach();
    link.send(ClientMessage::Hello(Shirt::default()));
    session.advance(1, &cfg);
    let me = *session
        .server
        .sim
        .player_ids()
        .first()
        .expect("the attached client has a player");
    let seed = session.server.world.seed();
    let blocks = session.server.terrain();
    let mut world = cubara_server::assets::world(seed);
    let mut client = Prediction::new(seed, *session.server.sim.player(me));

    // Every input differs (a turn of a different size each tick), so an input
    // the server skipped changes the reported yaw whether or not the walker is
    // currently blocked by terrain.
    let frame_for = |now: u64| InputFrame {
        look_delta: [
            Angle::from_raw(1_000_000 + (now as i32) * 7_919),
            Angle::ZERO,
        ],
        jump: now.is_multiple_of(37),
        ..forward()
    };
    let mut up: Vec<(u64, ClientMessage)> = Vec::new();
    let mut last_due = 0;
    let mut down: Vec<(u64, Vec<Effect>)> = Vec::new();
    let mut predicted: std::collections::HashMap<u64, PlayerState> = Default::default();
    let (mut checked, mut wrong) = (0u32, 0u32);
    let (mut bunched, mut starved) = (false, false);
    let mut seen_seqs = Vec::new();
    let mut distinct = std::collections::HashSet::new();

    for now in 0..400u64 {
        if let Some(seq) = client.predict(frame_for(now), &mut world, blocks) {
            predicted.insert(seq, client.player().state());
            // Seq 150 is late by one tick (a starved tick, then two at once);
            // 200..=202 are held back until they arrive together.
            let extra = match seq {
                150 => 1,
                200 => 3,
                _ => 0,
            };
            last_due = last_due.max(now + LATENCY + extra);
            up.push((
                last_due,
                ClientMessage::Input {
                    seq,
                    frame: frame_for(now),
                },
            ));
        }
        let mut delivered = 0;
        for (_, m) in up.iter().filter(|(at, _)| *at <= now) {
            link.send(m.clone());
            delivered += 1;
        }
        up.retain(|(at, _)| *at > now);
        if now > 100 {
            bunched |= delivered >= 2;
            starved |= delivered == 0;
        }

        session.advance(1, &cfg);

        for m in link.poll() {
            if let ServerMessage::Effects(fx) = m {
                down.push((now + LATENCY, fx));
            }
        }
        let arrived: Vec<Vec<Effect>> = down
            .iter()
            .filter(|(at, _)| *at <= now)
            .map(|(_, fx)| fx.clone())
            .collect();
        down.retain(|(at, _)| *at > now);
        for fx in arrived {
            for e in fx {
                if let Effect::SelfState { seq, state } = e {
                    seen_seqs.push(seq);
                    distinct.insert(state.yaw.raw());
                    if now > 60 {
                        if let Some(&guess) = predicted.get(&seq) {
                            checked += 1;
                            wrong += u32::from(guess != state);
                        }
                    }
                    client.reconcile(seq, state, &mut world, blocks);
                }
            }
        }
    }

    assert!(
        bunched && starved,
        "the link never bunched and starved inputs; the test exercised nothing"
    );
    assert!(
        distinct.len() > 100,
        "the player's yaw barely changed ({} values), so a skipped input would not show",
        distinct.len()
    );
    assert!(checked > 200, "only {checked} predictions were compared");
    assert_eq!(
        wrong, 0,
        "{wrong} of {checked} acknowledged inputs disagreed with the client's \
         prediction: the ack claims more (or fewer) inputs than were applied"
    );
    assert!(
        seen_seqs.windows(2).all(|w| w[0] <= w[1]),
        "an ack went backwards"
    );
}

/// A duplicated or reordered input is not applied twice.
#[test]
fn a_duplicate_or_reordered_input_is_ignored() {
    use cubara_server::headless::{Config, Session};
    use cubara_server::wire::{ClientMessage, ServerMessage, Shirt};

    let cfg = Config {
        world: std::path::PathBuf::from("cubara-nonexistent-prediction-dup-fixture"),
        autosave_ticks: 0,
        ..Config::default()
    };
    let mut session = Session::open(&cfg);
    let mut link = session.attach();
    link.send(ClientMessage::Hello(Shirt::default()));
    session.advance(1, &cfg);
    let _ = link.poll();
    for seq in [1, 2, 2, 1] {
        link.send(ClientMessage::Input {
            seq,
            frame: forward(),
        });
    }
    let mut acks = Vec::new();
    for _ in 0..4 {
        session.advance(1, &cfg);
        for m in link.poll() {
            if let ServerMessage::Effects(fx) = m {
                for e in fx {
                    if let Effect::SelfState { seq, .. } = e {
                        acks.push(seq);
                    }
                }
            }
        }
    }
    assert_eq!(
        acks,
        vec![1, 2, 2, 2],
        "a repeated or older seq was applied again (or an ack went backwards)"
    );
}

/// An ack of `n` means inputs `..=n` were applied, so before anything has been
/// applied the ack must be a number no input carries.
#[test]
fn a_client_with_nothing_applied_is_not_told_input_zero_was() {
    let mut server = Server::new();
    server.open(std::path::Path::new(
        "cubara-nonexistent-prediction-fixture",
    ));
    server.place_player_on_ground();
    let blocks = server.terrain();
    let mut world = server.world.untouched();
    let start = *server.sim.player(server.local.expect("a local client"));
    let mut client = Prediction::new(server.world.seed(), start);

    let first = client.predict(forward(), &mut world, blocks).expect("seq");
    // The server's "nothing applied yet" ack, delivered before it saw the input.
    client.reconcile(0, start.state(), &mut world, blocks);
    assert_eq!(
        client.pending_len(),
        1,
        "an ack of 0 (nothing applied) discarded the first input (seq {first}) unreplayed"
    );
}
