//! Phase 2's three interest-management gate criteria (`ROADMAP.md`), as tests.
//!
//! Block 2.11. All three run **in-process, with no socket** — deliberately, per
//! `docs/PHASE2_MULTIPLAYER.md` §5: everything that can be built and tested
//! before the transport should be, because a headless tick loop is testable to
//! the tick where a networked one is testable to the flake.
//!
//! The criteria, in `ROADMAP.md`'s words:
//!
//! - *Two clients, one world, one hash.*
//! - *The server never sends terrain.*
//! - *Bandwidth per client does not grow with player count.*

use std::collections::BTreeSet;

use cubara_server::view::VIEW_RADIUS;
use cubara_server::{Effect, Server};
use cubara_sim::{InputFrame, Player, PlayerId, PlayerInputs};
use cubara_voxel::{Angle, BlockId, Chunk, Fixed, FixedVec3, ItemId, ItemStack, ItemState};

/// A fresh world with the real assets and nothing loaded from disk.
fn server() -> Server {
    let mut s = Server::new();
    s.open(std::path::Path::new(
        "cubara-nonexistent-client-view-fixture",
    ));
    s.place_player_on_ground();
    s
}

/// Put a player at a block position and give them a view.
fn add_player(s: &mut Server, block: [i32; 3]) -> PlayerId {
    let id = s.sim.join(Player::new(
        FixedVec3::from_blocks(block[0], block[1], block[2]),
        Angle::ZERO,
        Angle::ZERO,
    ));
    s.open_view(id);
    id
}

/// One whole tick: the simulation, then the world.
fn tick(s: &mut Server, inputs: &PlayerInputs) {
    s.tick_sim_all(inputs);
    s.tick_world();
}

// ---------------------------------------------------------------------------
// Criterion 1 — two clients, one world, one hash.
// ---------------------------------------------------------------------------

/// Two clients in one world, both driven, and the world stays one world.
///
/// The multiplayer sibling of the survival replay: the point is not that
/// anything interesting happens, it is that two clients acting on the same
/// server leave a single authoritative state that neither of them privately
/// disagrees with.
#[test]
fn two_clients_in_one_world_leave_one_authoritative_state() {
    let mut a = server();
    let local = a.local.expect("a local client");
    let ground = a.sim.player(local).pos;
    // On its own column's ground, two blocks over the surface block as the
    // first stands: since block 3.1b (#340) the columns around the default
    // spawn are under a sea a block or two deep, and at the first player's
    // height the second would hang over the water with nothing solid under it.
    let (sx, sz) = (ground.x.floor_block() + 6, ground.z.floor_block() + 6);
    let sy = a.world.surface_height(sx, sz) + 2;
    let second_at = [sx, sy, sz];
    let second = add_player(&mut a, second_at);

    assert_eq!(a.sim.player_count(), 2, "two players are in the world");

    // Both act: one breaks a block under its feet, the other elsewhere.
    let under = |s: &Server, who: PlayerId| {
        let p = s.sim.player(who).pos;
        [p.x.floor_block(), p.y.floor_block() - 2, p.z.floor_block()]
    };
    let a_block = under(&a, local);
    let b_block = under(&a, second);
    let terrain = a.terrain();
    assert!(
        a.world
            .is_solid_at(a_block[0], a_block[1], a_block[2], terrain)
            && a.world
                .is_solid_at(b_block[0], b_block[1], b_block[2], terrain),
        "both blocks start solid, or breaking them proves nothing"
    );
    a.break_at(a_block);
    // The second client mines its own block, as itself: the drop lands in its
    // inventory, not the local player's.
    a.break_at_as(second, b_block);
    // The script did something. Without this, every comparison below holds
    // just as well when `break_at` is a no-op.
    for block in [a_block, b_block] {
        assert!(
            !a.world.is_solid_at(block[0], block[1], block[2], terrain),
            "{block:?} is still solid after being broken"
        );
    }

    for _ in 0..20 {
        tick(&mut a, &PlayerInputs::default());
    }

    // Replay the identical script on a second server. Same events, same order,
    // same world -- and the hash is what says so, at one worker and at six.
    let mut b = server();
    let b_local = b.local.expect("a local client");
    let b_second = add_player(&mut b, second_at);
    assert_eq!(b_local, local, "the local id is not positional luck");
    assert_eq!(b_second, second, "the second id is not positional luck");
    b.break_at(a_block);
    b.break_at_as(b_second, b_block);
    for _ in 0..20 {
        tick(&mut b, &PlayerInputs::default());
    }

    // Controls: the hash must be able to tell this world from one in which the
    // script did not happen, and from one in which the second client is not
    // there. If it cannot, "the hashes agree" says nothing about two clients.
    let mut untouched = server();
    add_player(&mut untouched, second_at);
    for _ in 0..20 {
        tick(&mut untouched, &PlayerInputs::default());
    }
    assert_ne!(
        a.hash_with_workers(1),
        untouched.hash_with_workers(1),
        "the hash does not notice two broken blocks"
    );
    // Same two blocks gone, same two players, but the local player mined both
    // and the second mined none: the terrain is identical and only whose
    // pockets the drops landed in differs. If the hash cannot see that,
    // players are not in it.
    let mut swapped = server();
    let swapped_second = add_player(&mut swapped, second_at);
    let _ = swapped_second;
    swapped.break_at(a_block);
    swapped.break_at(b_block);
    for _ in 0..20 {
        tick(&mut swapped, &PlayerInputs::default());
    }
    assert_ne!(
        a.hash_with_workers(1),
        swapped.hash_with_workers(1),
        "the hash does not notice whose inventory the drops went to"
    );
    let mut alone = server();
    alone.break_at(a_block);
    alone.break_at(b_block);
    for _ in 0..20 {
        tick(&mut alone, &PlayerInputs::default());
    }
    assert_ne!(
        a.hash_with_workers(1),
        alone.hash_with_workers(1),
        "the hash does not notice the second player"
    );

    assert_eq!(
        a.hash_with_workers(1),
        b.hash_with_workers(1),
        "two identical two-player runs reached different worlds"
    );
    assert_eq!(
        a.hash_with_workers(1),
        a.hash_with_workers(6),
        "a two-player world's hash depends on how many threads computed it"
    );
}

/// Each client is told about the other, and never about itself.
///
/// §3.4 splits those deliberately: a client predicts its own player and is
/// corrected, and interpolates everyone else because it does not know their
/// inputs. Echoing someone their own position would be useless now and, once
/// there is latency, actively harmful — it would fight the prediction.
#[test]
fn a_client_hears_about_the_other_player_and_not_itself() {
    let mut s = server();
    let local = s.local.expect("a local client");
    let p = s.sim.player(local).pos;
    let other = add_player(
        &mut s,
        [
            p.x.floor_block() + 3,
            p.y.floor_block(),
            p.z.floor_block() + 3,
        ],
    );

    tick(&mut s, &PlayerInputs::default());

    let mine = s.drain_effects_for(local);
    let moves: Vec<PlayerId> = mine
        .iter()
        .filter_map(|e| match e {
            Effect::PlayerMoved { who, .. } => Some(*who),
            _ => None,
        })
        .collect();

    assert!(
        moves.contains(&other),
        "the local client was never told where the other player is"
    );
    assert!(
        !moves.contains(&local),
        "the client was sent its own position back"
    );
}

// ---------------------------------------------------------------------------
// Criterion 2 — the server never sends terrain.
// ---------------------------------------------------------------------------

/// The join handshake carries the seed and the edits, and nothing else.
///
/// This is the claim the whole player-count target rests on
/// (`PHASE2_MULTIPLAYER.md` §3): terrain is a pure function of the seed, already
/// proven bit-identical on both CI platforms, so the client generates it.
/// Bandwidth then scales with how much players have *changed* the world rather
/// than with how much of it they can see — which for five thousand players is
/// the difference between feasible and not.
///
/// Checked structurally rather than by inspecting bytes: `Effect` has no variant
/// that *can* carry a chunk, so what this really pins is that nobody adds one.
#[test]
fn the_join_handshake_carries_no_terrain() {
    let mut s = server();
    let local = s.local.expect("a local client");

    // Change the world, so the handshake has something real in it and the test
    // cannot pass by the handshake being empty.
    let p = s.sim.player(local).pos;
    let near = [p.x.floor_block(), p.y.floor_block() - 2, p.z.floor_block()];
    s.break_at(near);

    let handshake = s.snapshot_for(local);
    assert!(
        !handshake.is_empty(),
        "the handshake is empty, so this proves nothing"
    );

    for effect in &handshake {
        match effect {
            // The only two things a handshake may contain.
            Effect::Edits { .. } | Effect::BlockEntity { .. } => {}
            other => panic!("the join handshake carried something that is not an edit: {other:?}"),
        }
    }

    // And its size is bounded by what has been edited, not by the world.
    assert_eq!(
        handshake.iter().flat_map(|e| e.edits()).count(),
        s.world.edit_count(),
        "the handshake is not exactly the edits in view"
    );
}

/// A joining client is told about edits it can see, and not about edits it
/// cannot — which is what makes the handshake's size a property of the
/// neighbourhood rather than of how long the server has been up.
#[test]
fn the_handshake_is_filtered_to_what_the_joiner_can_see() {
    let mut s = server();
    let local = s.local.expect("a local client");
    let p = s.sim.player(local).pos;

    let near = [p.x.floor_block(), p.y.floor_block() - 2, p.z.floor_block()];
    let far = [
        p.x.floor_block() + (VIEW_RADIUS + 8) * Chunk::SIZE as i32,
        p.y.floor_block(),
        p.z.floor_block(),
    ];
    s.set_block(near, BlockId::AIR);
    s.set_block(far, BlockId::AIR);

    let handshake = s.snapshot_for(local);
    let carried: Vec<[i32; 3]> = handshake
        .iter()
        .flat_map(|e| e.edits())
        .map(|(pos, _)| pos)
        .collect();

    assert!(carried.contains(&near), "the nearby edit was left out");
    assert!(
        !carried.contains(&far),
        "an edit {} chunks away was sent to a joiner who cannot see it",
        VIEW_RADIUS + 8
    );
}

/// Puts the local player `chunks` chunks east of `from` and lets the views notice.
fn walk_to(s: &mut Server, from: FixedVec3, chunks: i32) {
    let east = cubara_voxel::Fixed::from_blocks(chunks * Chunk::SIZE as i32);
    let local = s.local.expect("a local client");
    s.sim.player_mut(local).pos = FixedVec3::new(from.x + east, from.y, from.z);
    s.refresh_views();
}

/// `docs/WATER_FLOW.md` D21: a chunk that comes into view brings its edits as one
/// batch, all of them, and only once.
#[test]
fn a_flood_that_comes_into_view_arrives_by_the_chunk() {
    let mut s = server();
    let local = s.local.expect("a local client");
    let home = s.sim.player(local).pos;
    let size = Chunk::SIZE as i32;
    // A sheet of 40 by 40 blocks that begins two chunks past what he sees.
    let x0 = (home.x.floor_block().div_euclid(size) + VIEW_RADIUS + 2) * size;
    let z0 = home.z.floor_block().div_euclid(size) * size;
    let sheet = |n: i32| [x0 + n % 40, home.y.floor_block(), z0 + n / 40];
    let flood: BTreeSet<[i32; 3]> = (0..1600).map(sheet).collect();
    for &pos in &flood {
        s.set_block(pos, BlockId::STONE);
    }
    s.drain_effects_for(local);

    let (mut told, mut chunks) = (BTreeSet::new(), BTreeSet::new());
    for step in 1..=6 {
        walk_to(&mut s, home, step);
        for e in s.drain_effects_for(local) {
            let Effect::Edits { chunk, cells } = &e else {
                assert_eq!(e.edits().count(), 0, "a single edit: {e:?}");
                continue;
            };
            assert!(chunks.insert(*chunk), "{chunk:?} was sent twice");
            assert_eq!(cells.len(), e.edits().count());
            for (pos, block) in e.edits() {
                assert_eq!(block, BlockId::STONE);
                assert!(told.insert(pos), "{pos:?} was sent twice");
            }
        }
    }
    assert_eq!(chunks.len(), 9);
    assert!(told == flood, "{} of 1600 blocks", told.len());
}

/// `docs/WATER_FLOW.md` §6.5: what comes into sight is looked up where it lies. The
/// hundred thousand blocks of a flood in another region are not walked through
/// each time a player crosses into the next chunk.
#[test]
fn a_flood_out_of_sight_costs_a_walking_player_nothing() {
    let mut s = server();
    let local = s.local.expect("a local client");
    let home = s.sim.player(local).pos;
    let far = home.x.floor_block() + 4096;
    for n in 0..100_000 {
        s.set_block([far + n % 316, -100, n / 316], BlockId::STONE);
    }
    let shortest = |work: &mut dyn FnMut()| {
        let tries = (0..20).map(|_| {
            let start = std::time::Instant::now();
            work();
            start.elapsed()
        });
        tries.min().expect("twenty tries")
    };
    let world = s.world.clone();
    let walk = shortest(&mut || {
        let near = world.edits().filter(|(pos, _)| pos[0] < far).count();
        assert_eq!(near, 0);
    });
    let mut step = 0;
    let crossing = shortest(&mut || {
        step = 1 - step;
        walk_to(&mut s, home, step);
    });
    assert!(
        crossing * 10 < walk,
        "a crossing took {crossing:?}, and a walk over the whole flood {walk:?}"
    );
}

// ---------------------------------------------------------------------------
// Criterion 3 — bandwidth per client does not grow with player count.
// ---------------------------------------------------------------------------

/// **The criterion that decides whether the player-count target is reachable.**
///
/// With players spread across the world, the bytes owed to *one* client per tick
/// must not grow as other players are added. Measured at two counts an order of
/// magnitude apart.
///
/// This is the honest, testable form of the owner's *"de structuur er is om 5000
/// spelers in 1 wereld aan te kunnen"* (`PHASE2_MULTIPLAYER.md` §6): what decides
/// feasibility is the **scaling shape** — O(what a client can perceive) rather
/// than O(all players) — and a live five-thousand-client demonstration is not
/// something a CI runner can give. A test that showed one would be theatre; this
/// one shows the property that matters.
///
/// # Why the crowded case is measured too
///
/// Spread out, the right answer is **zero** bytes: nobody is near, so nobody is
/// news. That makes `flat` and `disconnected` look identical — a version of this
/// test that only compared 10 against 1,000 would pass just as happily if player
/// replication had never been written, which is the failure mode worth guarding
/// against and not an imaginary one.
///
/// So the crowd is measured in the same test, and the assertion is a *shape*:
/// flat as the world fills up, and strictly larger when people are actually
/// standing next to you. The second half is what proves the first half is
/// measuring something.
#[test]
fn bytes_to_one_client_do_not_grow_with_the_player_count() {
    // Far enough apart that no two are in each other's view. The chunk pitch
    // times more than twice the radius guarantees it.
    let spacing = (2 * VIEW_RADIUS + 4) * Chunk::SIZE as i32;

    // `spread` places each extra player a full view apart; otherwise they all
    // stand on the client's doorstep.
    //
    // **Everyone moves every tick.** They used to stand still, and the crowded
    // measurement leaned on the fact that a motionless player still cost a full
    // message -- which was itself the defect
    // `a_player_who_does_not_move_costs_nothing_to_watch` now forbids. Fixing
    // that turned the crowd's cost to zero and this test failed, correctly, on
    // its own "the pipe is not dead" guard.
    //
    // Moving players is the honest scenario anyway: interest management is about
    // bounding the traffic that *activity* near you generates, and activity is
    // what a moving player is.
    let measure = |others: i32, spread: bool| -> usize {
        let mut s = server();
        let local = s.local.expect("a local client");
        let home = s.sim.player(local).pos;

        let mut added = Vec::new();
        for i in 1..=others {
            let offset = if spread { i * spacing } else { 2 };
            added.push(add_player(
                &mut s,
                [
                    home.x.floor_block() + offset,
                    home.y.floor_block(),
                    home.z.floor_block(),
                ],
            ));
        }

        let shuffle = |s: &mut Server, n: i64| {
            for &id in &added {
                let p = s.sim.player(id).pos;
                s.sim.player_mut(id).pos =
                    FixedVec3::new(p.x + cubara_voxel::Fixed::from_raw(n), p.y, p.z);
            }
        };

        // Settle first: the opening tick backfills, which is a join cost and not
        // a per-tick one. Drain it, then measure the steady state.
        shuffle(&mut s, 64);
        tick(&mut s, &PlayerInputs::default());
        let _ = s.drain_effects_for(local);

        shuffle(&mut s, 64);
        tick(&mut s, &PlayerInputs::default());
        s.drain_effects_for(local)
            .iter()
            .map(Effect::wire_size)
            .sum()
    };

    let few = measure(10, true);
    let many = measure(1_000, true);
    let crowded = measure(10, false);

    assert_eq!(
        few, many,
        "bytes to one client per tick went from {few} with 10 players to {many} with \
         1,000 spread across the world. Interest management is what stops that \
         growing, and if this fires the world cannot hold the player count \
         ROADMAP.md's gate asks for."
    );
    assert!(
        crowded > few,
        "ten players standing next to the client cost {crowded} bytes and ten \
         players spread across the world cost {few}. If those are equal, the flat \
         curve above is flat because nothing is being sent at all -- which would \
         make this whole criterion measure an empty room rather than a filter."
    );
}

/// Every effect costs something, and they do not all cost the same. A
/// `wire_size` that returned a constant would make the scaling test meaningless
/// in a way nothing else would catch.
#[test]
fn wire_size_reflects_what_an_effect_carries() {
    let edit = Effect::Edit {
        pos: [1, 2, 3],
        block: BlockId(4),
    };
    let moved = Effect::PlayerMoved {
        who: PlayerId(1),
        pos: FixedVec3::from_blocks(1, 2, 3),
        yaw: Angle::ZERO,
        pitch: Angle::ZERO,
    };
    let gone = Effect::PlayerGone(PlayerId(1));

    assert!(edit.wire_size() > 0);
    assert!(
        moved.wire_size() > gone.wire_size(),
        "a pose costs more than an id, or the accounting is not accounting"
    );
    assert!(
        moved.wire_size() > edit.wire_size(),
        "a fixed-point pose plus two angles is bigger than a block id"
    );
}

/// A player who sends no input still has a view that tracks them.
#[test]
fn a_view_follows_its_player() {
    let mut s = server();
    let local = s.local.expect("a local client");

    let start = s
        .view(local)
        .and_then(|v| v.centre())
        .expect("the local view is centred once the player is placed");

    // Teleport far enough to change chunk, then let a tick notice.
    let p = s.sim.player(local).pos;
    s.sim.player_mut(local).pos = FixedVec3::from_blocks(
        p.x.floor_block() + 5 * Chunk::SIZE as i32,
        p.y.floor_block(),
        p.z.floor_block(),
    );
    tick(&mut s, &PlayerInputs::one(local, InputFrame::default()));

    let moved = s.view(local).and_then(|v| v.centre()).expect("still there");
    assert_ne!(moved, start, "the view did not follow its player");
}

/// **A player who is not moving costs nothing to watch.**
///
/// The companion the bandwidth criterion was missing. That one measures bytes
/// against *player count* and requires the curve to be flat — which it is, and
/// was, while every standing player still cost a full message every tick. Over a
/// real LAN this showed up as 299 ticks producing 299 byte-identical
/// `PlayerMoved` messages for someone who had not moved at all.
///
/// Flat in player count and wasteful per player are different properties, and
/// only one of them was being checked. For a world meant to hold five thousand
/// people — most of whom, at any instant, are standing still — the difference is
/// most of the bandwidth.
#[test]
fn a_player_who_does_not_move_costs_nothing_to_watch() {
    let mut s = server();
    let local = s.local.expect("a local client");
    let home = s.sim.player(local).pos;

    // Someone standing near enough to be watched, and not moving.
    add_player(
        &mut s,
        [
            home.x.floor_block() + 2,
            home.y.floor_block(),
            home.z.floor_block(),
        ],
    );

    // Let the world settle: joining, backfill and the first physics step are
    // real movement and legitimately cost bytes. What is measured is the steady
    // state afterwards.
    for _ in 0..30 {
        tick(&mut s, &PlayerInputs::default());
        let _ = s.drain_effects_for(local);
    }

    let mut bytes = 0usize;
    for _ in 0..20 {
        tick(&mut s, &PlayerInputs::default());
        bytes += s
            .drain_effects_for(local)
            .iter()
            .map(Effect::wire_size)
            .sum::<usize>();
    }

    assert_eq!(
        bytes, 0,
        "watching a motionless player for 20 ticks cost {bytes} bytes. Nothing          changed in those ticks, so nothing should have been sent."
    );
}

/// The other half, so the test above cannot be satisfied by never sending
/// anything: a player who *does* move must still be reported.
#[test]
fn a_player_who_moves_is_still_reported() {
    let mut s = server();
    let local = s.local.expect("a local client");
    let home = s.sim.player(local).pos;
    let other = add_player(
        &mut s,
        [
            home.x.floor_block() + 2,
            home.y.floor_block(),
            home.z.floor_block(),
        ],
    );

    for _ in 0..30 {
        tick(&mut s, &PlayerInputs::default());
        let _ = s.drain_effects_for(local);
    }

    // Move them, by hand, so this does not depend on physics doing anything.
    let p = s.sim.player(other).pos;
    s.sim.player_mut(other).pos =
        FixedVec3::new(p.x + cubara_voxel::Fixed::from_f32(1.0), p.y, p.z);
    tick(&mut s, &PlayerInputs::default());

    let moves = s
        .drain_effects_for(local)
        .into_iter()
        .filter(|e| matches!(e, Effect::PlayerMoved { who, .. } if *who == other))
        .count();
    assert!(
        moves > 0,
        "a player who moved was not reported, so the idle test above is passing          because nothing is ever sent"
    );
}

/// A player who has been standing still since before you arrived is still
/// somebody you have to be told about.
///
/// The trap in "only send what changed": the change happened before this viewer
/// existed. Without a backfill, walking towards a motionless person means
/// walking towards an empty patch of world — which is a worse bug than the
/// bandwidth one, and the obvious fix introduces it.
#[test]
fn a_motionless_player_is_backfilled_to_someone_who_walks_up() {
    let mut s = server();
    let local = s.local.expect("a local client");
    let home = s.sim.player(local).pos;

    // Far enough that the local client cannot see them at all.
    let far = (VIEW_RADIUS + 4) * Chunk::SIZE as i32;
    let other = add_player(
        &mut s,
        [
            home.x.floor_block() + far,
            home.y.floor_block(),
            home.z.floor_block(),
        ],
    );

    for _ in 0..10 {
        tick(&mut s, &PlayerInputs::default());
        let _ = s.drain_effects_for(local);
    }

    // Walk over to them without either of them having moved a muscle since.
    let there = s.sim.player(other).pos;
    s.sim.player_mut(local).pos = FixedVec3::new(there.x, there.y, there.z);
    tick(&mut s, &PlayerInputs::default());

    let told = s
        .drain_effects_for(local)
        .into_iter()
        .any(|e| matches!(e, Effect::PlayerMoved { who, .. } if who == other));
    assert!(
        told,
        "walked up to a motionless player and was never told they were there"
    );
}

/// Somebody joining is told what the people already standing there look like.
///
/// **Found by running it, not by a test.** Three machines in one world, and a
/// client that joined last saw the two already there in grey. The colour was
/// sent with the pose in `publish_player_states` — which only fires when
/// somebody *moves* — and not in the backfill that introduces the people who
/// were already in view. Since idle players stopped sending poses at all, a
/// person standing still stayed grey indefinitely.
///
/// The two paths are both needed and serve different people: one catches
/// somebody walking into your view, this one catches everybody already there
/// when you arrive.
#[test]
fn a_newcomer_is_told_what_the_people_already_there_are_wearing() {
    let mut s = server();
    let ground = s.sim.player(s.local.expect("a local client")).pos;
    let at = |dx: i32| {
        [
            ground.x.floor_block() + dx,
            ground.y.floor_block(),
            ground.z.floor_block(),
        ]
    };

    // Somebody is already here, standing still, and has said what they wear.
    let resident = add_player(&mut s, at(2));
    s.note_shirt(resident, [204, 41, 41]);
    // Drain whatever that queued for existing views, so the assertion below is
    // about the *newcomer's* backfill and not a leftover.
    let _ = s.drain_effects_for(s.local.expect("a local client"));

    // And now somebody joins.
    let newcomer = add_player(&mut s, at(4));
    s.refresh_views();

    let told = s.drain_effects_for(newcomer);
    let shirt = told.iter().find_map(|e| match e {
        Effect::PlayerShirt { who, shirt } if *who == resident => Some(*shirt),
        _ => None,
    });
    assert_eq!(
        shirt,
        Some([204, 41, 41]),
        "a joining client was told where somebody is but not what colour they \
         are, so it would draw them grey until they happened to move"
    );

    // And the pose, or there is nobody to paint.
    assert!(
        told.iter()
            .any(|e| matches!(e, Effect::PlayerMoved { who, .. } if *who == resident)),
        "the newcomer was not told where the resident is"
    );
}

/// What a client is told about the floor in one drain.
fn floor_news(s: &mut Server, who: PlayerId) -> Vec<Effect> {
    s.drain_effects_for(who)
        .into_iter()
        .filter(|e| matches!(e, Effect::FloorItem { .. } | Effect::FloorGone { .. }))
        .collect()
}

/// A thing on the floor is told once, costs nothing while it lies, and is
/// taken back when it goes or goes out of sight.
#[test]
fn a_thing_on_the_floor_is_told_when_it_changes() {
    let mut s = server();
    let local = s.local.expect("a local client");
    let home = s.sim.player(local).pos;
    let stack = ItemStack::new(ItemId(1), 3, ItemState::None, 64).unwrap();
    tick(&mut s, &PlayerInputs::default());
    assert!(floor_news(&mut s, local).is_empty(), "nothing lies there");

    // Out of the player's reach, or it is picked up at once.
    let mut away = home;
    away.x += Fixed::from_blocks(6);
    let key = s.sim.entities.spawn_item(stack, away, FixedVec3::ZERO);
    tick(&mut s, &PlayerInputs::default());
    let there = |pos| Effect::FloorItem {
        key: key.0,
        item: ItemId(1),
        count: 3,
        pos,
    };
    let lies = s.sim.entities.sorted()[0].1.pos;
    assert_eq!(floor_news(&mut s, local), [there(lies)]);
    // Once it has come to rest it costs nothing.
    for _ in 0..200 {
        tick(&mut s, &PlayerInputs::default());
    }
    floor_news(&mut s, local);
    tick(&mut s, &PlayerInputs::default());
    assert!(
        floor_news(&mut s, local).is_empty(),
        "only what changed is told"
    );

    // Somebody who arrives is told what already lies there.
    let near = [
        home.x.floor_block() - 6,
        home.y.floor_block(),
        home.z.floor_block(),
    ];
    let second = add_player(&mut s, near);
    tick(&mut s, &PlayerInputs::default());
    assert_eq!(floor_news(&mut s, second).len(), 1);
    floor_news(&mut s, local);

    // Carried out of their sight, it is taken back.
    let far = home.x.floor_block() + (VIEW_RADIUS + 3) * Chunk::SIZE as i32;
    let (_, mut d) = s.sim.entities.sorted()[0];
    d.pos = FixedVec3::from_blocks(far, home.y.floor_block(), home.z.floor_block());
    s.sim.entities.despawn(key);
    s.sim.entities.restore_item(key, d);
    tick(&mut s, &PlayerInputs::default());
    assert_eq!(
        floor_news(&mut s, local),
        [Effect::FloorGone { key: key.0 }]
    );
    s.sim.entities.despawn(key);
    tick(&mut s, &PlayerInputs::default());
    assert!(floor_news(&mut s, local).is_empty(), "gone already");
}
