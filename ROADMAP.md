# Cubara — Roadmap

What ships, and when. [`REQUIREMENTS.md`](REQUIREMENTS.md) says why the project
exists; [`ARCHITECTURE.md`](ARCHITECTURE.md) says what the code must hold to;
[`PLAN.md`](PLAN.md) says how the engine works. This document says **what we are
building right now, and how we know it is finished**.

## Why this document exists

The engine had a milestone ladder (M0–M8) that was really a wish list: eight
milestones open at once, twenty-one issues sitting side by side, and no line
anywhere that said *this is done, stop, test it*. Scope that large with no edge is
indistinguishable from no scope at all — you cannot tell what to work on, and an
agent working autonomously will pick whatever is nearest and call it progress.

So the work is cut into **three phases**, and each phase has an **exit gate that a
script answers**, not a judgement someone makes. The project's standing rule
applies to phases too: *a requirement that isn't enforced by machinery is a wish.*

| Phase | Name | The one-sentence result | Status |
|---|---|---|---|
| **1** | The engine stands | A textured, walkable, cave-riddled world at render distance 64 that runs at 1000+ FPS — and is still there after you close it. | **Complete — 2026-08-24** (gate 12/12 on both machines) |
| **2** | The first survival world | You can survive in it: gather, craft, smelt, eat, and be attacked — and it is still there tomorrow. | **Complete — 2026-09-10** (gate met; played 2026-09-11). Eating and being attacked (2.9b) were deferred by the owner on 2026-09-05. |
| **3** | Modern depth, with synergy — **the world** | A breathtaking, Alpine-scale world: seas, rivers and lakes that flow, climates and biomes, a day and a year that change it — generated per chunk with no seams, at 1000+ FPS. | **Active — 2026-11-09** |

Phases are strictly sequential. Phase *n+1* does not start until phase *n*'s gate
passes **and** the project owner has played it.

---

## How a phase works — the autonomy contract

Inside a phase the agent works on its own. This section is the boundary of that
autonomy, and it is deliberately narrow in one direction only.

**The agent decides and acts, without checking in:** which block to pick up next
from the phase's ordered list, how to design and implement it, the crate layout,
the tests, the refactors, and the whole GitHub lifecycle — issue (to
[`docs/ISSUE_STANDARD.md`](docs/ISSUE_STANDARD.md)), branch, PR, CI, merge. No
permission is asked per step; that is the point of the phase.

**The agent stops and asks when:**

1. A **gameplay or content decision** appears that the phase does not already
   settle — what a mechanic does, what a block is for, what goes in a recipe.
   These belong to the project owner ([`CLAUDE.md`](CLAUDE.md)). A plausible
   invention is worse than a question, because it looks decided.
2. The **exit gate cannot be met** and the remaining levers are exhausted. The
   answer is never to move the gate; the answer is to report the measured number,
   the levers tried, and what changing the gate would cost.
3. The **phase boundary** is reached. The phase ends with a report, not with the
   next phase.

**The agent never:** marks a phase done without the gate script passing on both
machines; edits a gate to make it pass; or lets a phase's work leak into the next
one because it was convenient.

**A phase ends with a report** containing the gate output, the benchmark numbers
with deltas against the previous rows, what was built, and anything deliberately
left undone. Then the owner plays it.

---

## Phase 1 — The engine stands

**The result:** a world of three textured block types over seeded noise terrain
with real cave systems, which you walk through under gravity rather than fly
through, rendered to a horizon 64 chunks away at over 1000 FPS, and which you can
save and come back to.

This is the last phase that is purely about the engine. Everything in it is
foundation for phase 2, and three of its pieces — determinism, block identity,
and the save format — are here specifically because they are the ones that cannot
be retrofitted later without a rewrite or a migration. Persistence is in this
phase for a precise reason: the on-disk format and the in-memory block
representation are the same decision, so designing them apart means designing the
chunk layout twice and calling the second one a migration.

The full design is in
[`docs/PHASE1_ARCHITECTURE.md`](docs/PHASE1_ARCHITECTURE.md). It is not a summary
of this list; it is the architecture the list implements, and the ordered blocks
below refer to it.

### Ordered blocks

Each block is one issue (or one tracking issue with sub-issues) and lands as its
own PR. The order is a dependency order, not a preference.

| # | Block | Why here | Existing issue |
|---|---|---|---|
| **1.0** | Measure the target before building for it: `--bench 64` runs at all, `scripts/check-phase-gate.sh` exists and **fails**, baseline recorded | You cannot optimise toward a number you have never measured. This block's deliverable is a red gate and a row in `BENCHMARKS.md`. | [#89](../../issues/89) |
| **1.1** | Deterministic arena slab offsets | Open bug; the LOD work rewrites everything around the arena, so it is fixed before, not during. | [#83](../../issues/83) |
| **1.2** | `BlockId` + per-chunk palette compression — the end of `bool` | Every later system (textures, mining, inventory, saves) needs block identity. Nothing after this works without it. | [#46](../../issues/46) |
| **1.3** | Block registry from RON — **names are identity, numbers are per-world** | The one decision that would poison saves, mods and multiplayer if made later. See design §3. | [#54](../../issues/54) |
| **1.4** | Packed vertex + texture array, per-face materials, and the three original textures | The flat green in `mesh.wgsl` goes away. Three issues, three PRs. Pinned by golden-image tests. | [#43](../../issues/43), [#44](../../issues/44), [#55](../../issues/55) |
| **1.5** | Seeded 3D noise worldgen with cave systems | Caves are the honest meshing load — a smooth heightmap flatters the renderer. The seed becomes world state (Rule 1). | [#48](../../issues/48) |
| **1.6** | Fixed-timestep tick loop + seeded world RNG | ~100 lines now; a rewrite later. Rule 1 is the keystone and the only rule that cannot be retrofitted. | [#57](../../issues/57) |
| **1.7** | Player: AABB collision, gravity, walking; free-fly becomes a debug toggle; selected-block highlight | Runs in the sim at fixed tick rate, so movement is deterministic and phase 2 inherits it. | [#53](../../issues/53), [#52](../../issues/52) |
| **1.8** | Determinism harness: world-state hash + replay test, single- vs multi-threaded | Rule 1's missing enforcement, and the hash that block 1.9's round-trip test is built on. | [#90](../../issues/90) |
| **1.9** | **Save/load:** world header with the block id table, region files, chunk payload | The on-disk format and the in-memory block representation are one decision, so they are made in one phase. See design §7. | [#60](../../issues/60) |
| **1.10** | **LOD as draw-count reduction** — the region node tree, and `cubara-render` stops depending on `cubara-world` | The block that decides whether radius 64 is reachable at all. Tracking issue with sub-issues; see design §6 and §1. | [#38](../../issues/38) |
| **1.11** | Whatever block 1.10's measurements say is still missing | **Closed empty — the measurements said nothing was missing.** Radius 64 clears the gate on both machines with margin (M3 ~1.3×, Windows ~3.6×) and draws 1,341 nodes against the 2,000 budget §6.1 set. Occlusion culling ([#42](../../issues/42)) was the standing candidate and was **not** pulled forward: this block exists to be written from a profile, and the profile did not ask for it. It stays in phase 3. | none — see closeout |

### Exit gate

```bash
./scripts/check-phase-gate.sh 1
```

Passes only when **all** of the following hold, and it exits non-zero otherwise:

- `cargo test --all`, `cargo clippy --all-targets --all-features`, `cargo fmt --check` green.
- `./scripts/check-architecture.sh && ./scripts/check-single-render-path.sh` green.
- `cargo run --release -- --bench 64` reports **≥ 1000 FPS sustained**.

  *Amended 2026-09-26, the owner's call.* The criterion now measures what the
  player sees: `cargo run --release -- --bench gate`, the owner's three
  first-person eyes (ground y = 40, hill y = 300, flight y = 3,000) at the
  game's own view distance, each at 1000 FPS or more. An eye with nothing in
  view is reported, not counted, until the game draws something there (the
  flight eye, until `docs/PROPOSAL_FAR_VIEW.md`'s block F3). The orbit this
  used to be looked at the whole region from above at once, which no player
  does, so the same code reads about 2.5× higher now (`BENCHMARKS.md` ⁶²).
  That is why the change is recorded here rather than quietly made. The
  `--bench 64` wording in the bullet above is the pre-amendment criterion;
  `scripts/check-phase-gate.sh` runs `--bench gate`.

  *2026-11-09: F3 has since landed, so the flight eye now draws far terrain
  and counts toward the gate.*
- The determinism replay test passes single-threaded and multi-threaded with an
  identical world-state hash.
- Golden-image tests cover: all three block types visible and textured, a cave
  mouth, and an LOD boundary at distance.
- Unit tests cover: a player AABB never passes through a solid voxel, and the
  same seed produces a bit-identical chunk on both platforms.
- **The isolation test:** a chunk generated on its own is bit-identical to the
  same chunk generated after a shuffled selection of its neighbours. This is what
  makes "regenerate anything that was not edited" sound — see design §8.1.
- **The save round-trip test:** edit a world, save it, load it, and land on the
  same world-state hash — and a world file committed as a fixture loads to that
  same hash on Windows and macOS both, which CI already runs.

**Run on both machines** (Windows/RTX 4060 and macOS/M3), with a `BENCHMARKS.md`
row for each. The perf half of the gate deliberately does **not** run in CI —
GitHub's runners have no representative GPU, and a perf gate that measures noise
is worse than none. CI instead gets a smoke test that a radius-64 world loads
headless inside a fixed memory and time bound, which is what would actually break
silently.

### Closeout — 2026-08-24

`./scripts/check-phase-gate.sh 1` at `90f764b`, **12 passed, 0 failed**, on both
machines. The perf criterion, radius 64:

| Machine | Nodes | Tris | FPS | CPU/frame | Gate margin |
|---|---|---|---|---|---|
| Win11 / RTX 4060 (Vulkan) | 1,585 | 758,754 | ~3,591 | ~0.11 ms | ~3.6× |
| macOS / Apple M3 (Metal) | 1,585 | 829,608 | ~1,275 | 0.535 ms | ~1.3× |

The M3 row predates the skirt-overlap fix (#125), which removed ~9% of the
geometry; it is the last measured M3 figure, not a stale claim about current
code. Draw count is what this scene is bound by, and it is unchanged at 1,341.

Block 1.11 closed empty — see its row above. The gate ran green *before* the
block existed to be written, which is the outcome the block was shaped to allow
for; writing something into it anyway would have been the freelancing the phase
contract forbids.

Two defects were found by running the gate rather than by a test, and both are
worth recording because neither was a code bug:

- **CI was red on `main` with no commit responsible** (#124). The workflow pins
  `dtolnay/rust-toolchain@stable`, so Rust 1.98 arrived on its own and brought a
  lint that `-D warnings` turned into an error. An unpinned toolchain means the
  build can break with no change to the repo; left unpinned, flagged here.
- **A benchmark row sat in the wrong machine's table** (#123), which made a
  hardware difference read as an unexplained 4× speedup on identical code. The
  recording instruction has been sharpened, but the general lesson is the one
  this file already argues: a number without its machine attached is not a
  measurement.

**Not started: phase 2.** Per the autonomy contract above, a phase ends with a
report and the owner playing it.

### Explicitly not in phase 1

Inventory, items, crafting, mobs, health, day/night, trees, ores, water,
transparency, multiplayer, mods. Blocks may be placed and broken (that already
works) and the result survives a restart, but nothing is *collected*. If one of
these turns out to be load-bearing for the gate, that is a finding to report, not
a licence to build it.

---

## Phase 2 — The first survival world

**The result:** the alpha-era survival loop, in the owner's stated order —
inventory first, then the content that gives it something to hold, which is what
forces the simulation to become a real game loop.

Blocks 2.1 – 2.4 are designed in
[`docs/PHASE2_ARCHITECTURE.md`](docs/PHASE2_ARCHITECTURE.md), which plays the
same role phase 1's design doc does: it is not a summary of the list below, it
is the architecture the list implements, and its decisions are binding. Read it
before touching items, inventory, crafting, drops, trees or the furnace. Blocks
2.5 – 2.9 are designed when they are reached, against what 2.1 – 2.4 actually
produced.

Blocks **2.10 – 2.17 are multiplayer**, and they have their own binding design in
[`docs/PHASE2_MULTIPLAYER.md`](docs/PHASE2_MULTIPLAYER.md) — read that before
touching players, the transport, interest management or persistence.
[`docs/RESEARCH_MULTIPLAYER.md`](docs/RESEARCH_MULTIPLAYER.md) is the *research*
behind it and is not binding; the design doc is.

### Ordered blocks

| # | Block | Note |
|---|---|---|
| **2.1** | Items, inventory, and the hotbar | Broken blocks become items; blocks are placed from the hotbar. The first thing that makes the world feel owned. |
| **2.2** | Crafting: recipes from data files, a crafting grid | Data-driven like the block registry, and for the same reasons. |
| **2.3** | Trees and ores in worldgen; wood, leaves, iron ore | The content that gives 2.1 and 2.2 something to be about. A tree is also the first thing that wants to write outside its own chunk — it lands via the fixed-radius structure pass (design §8.4), which keeps generation pure and the save format sound. |
| **2.4** | Tools, mining, and smelting: chop a tree, mine iron, run a furnace | Closes `REQUIREMENTS.md` #5's alpha definition. A furnace is the first block that owns state over time. |
| **2.5** | ECS for entities | Arrives when there are entities worth having — dropped items and mobs — not before. [#56](../../issues/56) |
| **2.6** | Chunk state machine: `Active ⇄ Dormant` | [#47](../../issues/47) |
| **2.7** | Dormant-chunk catch-up (the Factorio timers) + a worked process | The founding chunk idea, and only now is there a process (a growing tree, a running furnace) real enough to test it against. [#58](../../issues/58), [#59](../../issues/59) |
| **2.8** | Extend the save format: block entities, entity state, inventory | Phase 1 ships the format (design §7); phase 2 adds the state phase 2 invented. A format version bump, not a new format. |
| **2.9a** | Health, fall damage, and regeneration | Shipped. [#172](../../issues/172) |
| **2.9b** | Hunger, food, and the first hostile mobs | **Deferred to phase 3 by the project owner, 2026-09-05.** It was put to them as a design question — what hunger *is*, where food comes from, which mobs exist — and the answer was "not yet". Phase 2's threat model is therefore fall damage alone. |
| **2.10** | **The world holds many players.** `PlayerId`, players in id order, `target` moves onto `Player`, hash and save format carry all of them | Multiplayer joined phase 2 on the owner’s call, 2026-09-05. This is the one structural piece the client/server split did *not* already do — `Sim` models exactly one player — and the piece that gets expensive the moment netcode sits on it. No networking needed to land it. |
| **2.11** | **The per-client view, and interest management** — a client is sent only what it can perceive | The single largest determinant of whether the player-count target is reachable. Built and tested **in-process, before any socket**, because a headless loop is testable to the tick and a networked one to the flake. |
| **2.12** | **The transport** — a `Transport` trait, in-process and socket implementations; two machines on a LAN | Only now, and behind a trait, so private play and public play stay one code path. |
| **2.12b** | **The game window joins a server** — the correction channel (`SelfState`, input sequence numbers, registry fingerprints), then `Game` over a `Link` and `--connect` | Added 2026-09-05, owner’s call. Block 2.12 made two *processes* talk; it did not make two *people* able to play, because the GUI had no way to join one. The gate criterion said “a real socket, two processes” and passed while that was still true — a criterion that can be met without the goal. |
| **2.13** | **Prediction and reconciliation** | Deliberately not earlier: building latency compensation against a round trip that is always zero cannot show whether it works (research §8.4). |
| **2.14** | **Untrusted clients** — reach, speed, inventory and rate validated server-side | What “public” actually costs. |
| **2.15** | **Persistence that is not one `level.ron`** — per-player state, a chunk store a live server can write concurrently | One RON file is right for one player and wrong for a live server. |
| **2.16** | **Sharding, in one process** — Rule 8’s check, two `Server`s owning disjoint worlds, a region moving between them | Built late, designed for from 2.10. This is where “designed for” is made true rather than claimed. |
| **2.17** | **Distributed simulation across machines** — a peer claims a region and keeps it active; boundary handoff, reclaim on disconnect, audit by replay | Added on the owner’s call 2026-09-05: *two PCs running a world should not both do everything.* Designed in [`PHASE2_MULTIPLAYER.md`](docs/PHASE2_MULTIPLAYER.md) §7. Last, because it stands on 2.11 and 2.12 already working. |

Note that the tick loop is *not* in this list — it lands in phase 1 (block 1.6).
Trees growing and furnaces smelting are what make the tick *interesting*, but a
frame-rate-dependent world would already have broken player physics in phase 1,
and determinism added after the fact is a rewrite. Phase 2 adds content to the
tick, not the tick itself.

### Exit gate

```bash
./scripts/check-phase-gate.sh 2
```

- Everything phase 1's gate checks, still passing — a perf regression blocks the
  phase (Rule 7), it is not noted and forgotten.
- **The survival replay test:** a fixed, scripted input sequence runs headlessly
  and completes the loop — chop a tree, craft a tool, mine iron ore, smelt it,
  take damage — then asserts a world-state hash. It runs single-threaded and
  multi-threaded and must agree.

  *Amended 2026-09-05.* This used to read "… smelt it, **eat**, take damage …".
  Eating left the list along with hunger, food and mobs when the owner deferred
  block 2.9b; damage is now a scripted fall, which since 2.9a is the only thing
  in this world that hurts. Recorded here rather than quietly edited, because a
  gate that moves without a note is a gate that does not hold. Changing one is
  the owner’s call, and this is the record of them making it.
- **The round-trip test**, extended from phase 1 to cover phase 2's state: save
  the world mid-script, reload it, run the rest of the script, and land on the
  same hash as the uninterrupted run.
- **The dormant test:** a chunk left dormant for N ticks and then activated ends
  in the same state as one simulated continuously for N ticks.

**Multiplayer, added 2026-09-05** when the owner moved it into phase 2. These go
red on landing, exactly as block 2.7a’s criterion did — a gate’s job is to say
what is missing before the work is done.

- **Two clients, one world, one hash:** two clients join one server in-process,
  run a fixed scripted input sequence, and both replicas *and* the server agree
  on the world-state hash. The multiplayer sibling of the survival replay.
- **The server never sends terrain:** the join handshake carries the seed and the
  edit overlay, and is asserted to contain no terrain. Terrain is a pure function
  of the seed, already proven bit-identical on both platforms, and *not* sending
  it is what makes the player-count target arithmetically possible — so it is
  checked, not trusted.
- **Bandwidth per client does not grow with player count:** with players spread
  across the world, bytes sent to *one* client per tick must not grow as others
  are added. Measured at two counts an order of magnitude apart, on simulated
  clients. This is the honest, testable form of “the structure must carry 5,000
  in one world” — the scaling *shape*, which is what decides feasibility. A live
  5,000-client demonstration is not something a CI runner can give, and claiming
  otherwise would be the kind of invention this document exists to prevent.
- **A real socket, two processes:** not only the in-process transport — a server
  process and a client process on localhost completing a scripted exchange.
- **A region simulated elsewhere lands where it would have locally:** a region
  handed to a second `Server` and ticked there reaches the same world hash as
  one ticked in place. This is §7’s whole claim — that work can move without
  changing the answer — and it is the same shape as block 2.6’s dormancy test,
  which is not a coincidence: both are “the world does not care who ticked it”.

That third test is the real gate. If a scripted agent can survive in the world
without a human, the world is playable; if it cannot, no screenshot proves it is.

### Closeout — 2026-09-10

`./scripts/check-phase-gate.sh 2` at `b5dcfec`, **16 passed, 0 failed**, on both
machines, both on a clean tree.

Re-run there after the first pass at `b82e051`, because six PRs had landed on
top of it — including `--connect`, a large `game.rs` refactor and a retune of
how long digging takes. A closeout that cites a commit the code has moved past
is a closeout nobody can check.

| Machine | Perf criterion (radius 64) | Gate margin |
|---|---|---|
| Win11 / i7-12650H, RTX 4060 (Vulkan) | ~2,774 FPS, 0.124 ms CPU/frame | ~2.8× |
| macOS / Apple M3 (Metal) | ~1,112 FPS, 0.611 ms CPU/frame | ~1.1× |

The Windows figure was measured twice, on `b82e051` and on the same code plus an
unmerged refactor: **2,469 and 2,746 FPS**. That is 11% apart on functionally
identical code, and it is recorded here rather than tidied away because this
file's own footnotes warn that FPS at this scene size is run-to-run noise.
Neither number is a change; the CPU/frame column is the comparable one, and the
macOS table is where it is tracked.

#### What the phase built

Blocks 2.1 – 2.9a shipped the survival loop: items, inventory, crafting, trees,
ores, tools, mining time, the furnace, dropped items, chunk dormancy, bounded
catch-up, the save format, and health. 2.9b (hunger, food, hostile mobs) was
**deferred to phase 3 by the owner** rather than built — the entry above records
that decision and the amended gate criterion that came with it.

Multiplayer joined the phase mid-flight, on the owner's call, and became blocks
2.10 – 2.17: many players in one world, per-client views and interest
management, a hand-written wire over a real socket, prediction and
reconciliation, untrusted clients, per-player atomic saves with the disk off the
tick loop, sharding, and a shard coordinator that checkpoints and audits by
replay.

#### What the gate did not catch, and what did

Three defects reached `main` and were found by something other than the test
suite. All three are worth recording because none was found by the check that
should have found it:

- **Every action was performed by the server's own player, not by the client
  that sent it** (#209). From block 2.10 until it was fixed, a second client's
  break destroyed whatever the *first* player was looking at, and the drop went
  into their inventory. The LAN run for 2.12b had already shown this — a client
  at yaw 0 received an edit at a diagonal coordinate it could not have produced
  — and **both sessions read "an `Edit` came back" as "the right `Edit` came
  back"**. It survived because a joining client spawns exactly where the local
  player stands, so acting as the wrong player looks identical to acting as the
  right one.
- **`Session::save` was made asynchronous without being renamed** (#221), which
  turned every existing caller into a race. macOS CI caught it; Windows and
  local runs passed. The fix was the name, not the test.
- **A gate that checked less than CI, twice.** First the command (`--workspace`),
  then the environment (`RUSTFLAGS: -D warnings`). The script carried a comment
  about the first when the second happened.

#### The practice this phase produced

Six tests were written across the phase that **could not fail** — they ran the
code, asserted something true, and could not tell the difference when it was
wrong. A gate criterion green while multiplayer did not work; a bandwidth
criterion blind to idle players; a test checking the state before the crash it
was for; a fingerprint sent and never verified; a prediction test that passed
with the replay deleted; a furnace test giving both players the same item.

Every one was found by breaking the code on purpose. That is now
`scripts/check-tests-can-fail.sh` and a section in `CLAUDE.md`, because a habit
that has to be remembered is not yet a rule. It found a seventh within one run
of being written.

#### Open, and deliberately not closed by this phase

- **The game window cannot join a server.** `--connect` does not exist and
  `Game` does not talk over a `net::Link`. Block 2.12b's first half landed (the
  client keeps its own player); the second half did not.
- **Two players still cannot see each other.** `Effect::PlayerMoved` is a no-op
  in the client and the renderer has no player model at all. Even with
  `--connect`, what a second person would see is each other's *edits* appearing
  in real time — which is real multiplayer, and is not a figure standing there.
  What a player looks like is a content decision the owner has not made.
- **Players crossing a shard boundary.** Entities cross exactly once (#221);
  players are not part of a shard in this model at all.
- **The 5,000-player target is a *shape*, not a demonstration.** The gate asserts
  that bytes to one client do not grow with the player count. No live run at that
  scale exists, and §6 of the design doc says why claiming otherwise would be
  invention.

**Not started: phase 3.** Per the autonomy contract above, a phase ends with a
report and the owner playing it.

#### Where the work stands, 2026-09-10

The gate is met and the phase is closed, but the owner has set a goal that runs
past it: *the game on both screens, each showing the character running on the
other laptop.* That is not a phase-3 feature — it is finishing what phase 2
started — so it is being worked before phase 3 begins.

| Piece | State |
|---|---|
| The client keeps its own player | landed, #222 |
| Where the other players are, interpolated | landed, #224 |
| Drawing them — red and green shirts, sized to the collision box | landed, #225 |
| `--connect`: the game window joins a world elsewhere | landed, #226 |
| Two people actually seeing each other | **done, 2026-09-11** |

**It was played on 2026-09-11.** A headless server on the Mac, and three game
windows — macOS, Windows, Linux — in one world, each drawing the others as
figures in their own machine's colour. Blocks broken on one screen appeared
broken on the others, and the characters moved live.

Two things that only running it could have found, and neither was a test's
fault so much as a test's absence:

- **A joining client saw everybody already there in grey.** The shirt colour
  travelled with the message sent when somebody *moves*, and not with the one
  that introduces the people already standing in view — so anyone idle stayed
  colourless indefinitely. Both paths are needed and they serve different
  people. Caught because a third machine joined a world that already had two in
  it, which no test did.
- **A bare TCP connection became a player** before saying anything, seating an
  id and a view for anyone who could reach the port. Found because one session
  probed the port before building, and the probe showed up in the server log as
  a player joining and leaving in the same second. Fixed in #233.

Still open, and not closed by playing it: the game window on the M3 runs at 60
while the same machine draws 1,112 in `--bench`. Measured across three machines
and understood — Metal resolves `Immediate` to display sync — and deliberately
not fixed, since it does not touch the gate. `BENCHMARKS.md` ⁴⁵ has the table.

---

## Phase 3 — Modern depth, with synergy

**Deliberately not specified here, and that is the design.**

Phase 3 is where the features of a modern voxel game arrive — and where the
project's actual thesis gets tested, since the complaint about the market leader
is precisely that its features sit loosely side by side. A feature list written
now, two phases ahead of the systems it would attach to, would be exactly the
loose-features failure it is meant to avoid. It also would not survive contact
with what phase 2 teaches us.

What *is* decided now is the **admission rule**, because that is the machinery:

> A phase-3 feature is proposed in writing before it is built, and the proposal
> must name (a) which existing systems it deepens and how, (b) what it makes
> possible that was not possible before, and (c) what it replaces or removes.
> A feature that only adds is rejected or deferred — including features the
> mainstream game has. "It exists in the other game" is not an argument.

The feature set is designed **with the project owner** at the start of phase 3, as
a system, from that rule. Candidates already on the books —
[#42](../../issues/42) occlusion culling, [#32](../../issues/32)/[#33](../../issues/33)
GPU culling, shaders, multiplayer, the mod API — are engine work that will be
scheduled against phase 3's needs rather than pursued on their own.

### The feature set: the world (decided with the owner, 2026-11-09)

The owner designed phase 3 with us in one conversation, from the admission rule:
**world generation**, as one system. His words, the admission rule answered and
the model are in [`docs/PROPOSAL_CLIMATE.md`](docs/PROPOSAL_CLIMATE.md). Asked
whether the worldgen idea should be phase 3, he answered *"verder klinkt het
goed"* to this structure and its gate. His answers to the last open questions,
the same day:

- **Water flows, as in the classic voxel game:** sources and flowing water (*"c"*).
- **Climbing aids will come later** (*"zoals in een echt blokkenspel"*), and peaks
  stay hard to reach on purpose. There are no guaranteed walkable routes.
- **We make the textures**, with Gemini where it helps.
- **The current world may go.** No compatibility with the old generator.
- **Caves may sit under water and open under water.** The underground is a later,
  larger phase.

#### Ordered blocks

| # | Block | Why here |
|---|---|---|
| **3.0** | **The engine first** (the owner: *"we zijn toch nog bezig met de engine … de bergdetails en lagen die renderen … en de random stotteringen … er moet nog wat engine werk en getest gedaan worden"*). (a) **Detail swaps while flying, the worst of it** (the owner: *"het wisselen van detailniveaus terwijl je vliegt … het is een laag detail niveau, dan is het weg en heel kort daarna laadt het in op een hoger niveau"*). Three goals: **never a hole**, meaning a coarse node leaves only when *all* of its replacements are resident (an atomic swap per group), pinned by zero sky-where-terrain-belongs frames in `--bench flight`; **mesh ahead along the flight direction**, so the finer level is ready before the ring edge reaches you; and the frame-time tail measured (p99.9, max, frames over the refresh budget), with whatever it names fixed. (b) **Detail layers:** the LOD transitions (`docs/PROPOSAL_LOD_TRANSITIONS.md`): the harness, R1 block-height coarse cells with the ring-3 decision and R3a, R2 trees beyond 160 m, then the swap cross-fade. (c) **Carry-over:** F5 haze (#299/#306), the play modes (#305), tests that can fail, and camera-relative rendering. (d) to (g) **The round after the review of 2026-12-29, one rule per problem:** the tools tell the truth, delete, the LOD engine, the world generator's doubles (`docs/PHASE3_ARCHITECTURE.md` §13; recorded below, 2026-12-30). | Nothing in the world blocks is worth building on visible rings and hitches. 3.1 starts when 3.0's criterion in the exit gate is green. |
| **3.1** | **Water I:** water blocks (non-solid, transparent pass); sea level; the far terrain draws water surfaces | Everything else rests on it. |
| **3.2** | **Water II:** flowing water, classic voxel-game style (sources and flow levels), deterministic, tick-driven and bounded; settles, so dormancy catch-up is bounded | The owner's answer: water flows. |
| **3.3** | **Continents and seas:** continentalness, coasts, islands, ranges, plateaus, volcanoes *(2026-12-16: the height follows from the rivers, `PHASE3` §12; with the rock, #519.)* | The large-scale shape. Seas are a journey. |
| **3.4** | **Rivers and lakes:** local strict-descent drainage, levels, lakes that spill or end, carved beds, waterfalls, meanders; far terrain shows them; spawn near water *(2026-12-16: the rivers are the tree of the climb that makes the land; `PHASE3` §12.)* | The backbone of the geography (`PROPOSAL_CLIMATE.md` §2.2a). |
| **3.5** | **The Alpine forms:** U-valleys, hanging valleys, finger lakes, horns and arêtes, alpine meadows | The look: Switzerland (§2.2b). |
| **3.6** | **Climate and biomes:** T/H fields, the lapse rate, rain shadow, a biome table in data, tree species that blend, textures for the new blocks; one column-material function for worldgen and the far terrain *(2026-12-16: its first part, #361, is built before 3.4: a river's size follows from the climate.)* | Caricature biomes over an organic patchwork, with no hemispheres. |
| **3.7** | **Time:** day and night (a 40–60 min day, a quarter of it dark), the calendar, game rules stored per world, the moving sun | The rhythm. Night does not feel welcoming. |
| **3.8** | **Seasons in the world:** derived snow, leaf colour, ice and the snow line, per climate zone; walkable ice | Seasons change the biomes. |
| **3.9** | **Years that differ:** the year anomaly | Snow in a desert once in 10–20 years. |
| **3.10** | **Growth seasons** for trees (crops when the owner shapes them) | Seasons touch the survival loop. |

#### Exit gate

0. **No stutters, no visible rings (block 3.0, checked before 3.1 starts).**
   - In `--bench flight` (low, high, down, and toward a mountain) and a
     scripted walk, after loading:
     - no frame exceeds 2× the refresh interval at 60 Hz, and p99.9 stays
       under the interval;
     - **land that has been drawn never shows through again** (flicker =
       0): no frame shows sky where it showed land before and the finished
       frame shows terrain -- a hole during a detail swap, a far patch drawn
       a level coarse, a strip handed between the far terrain and the
       voxels. Land never drawn yet may show through once while it first
       loads (first load: printed, not gated). *The owner's rule,
       2026-11-25 (#398): "het mag bij het orginele inladen 1 keer
       doorschijnend zijn, dat je dus ziet dat het nog niet geladen is.
       als het eenmaal ingeladen is, blijft het wel consistent. het is heel
       hinderlijk als terrein lijkt te flikkeren". It replaced "no frame
       shows sky where the finished frame shows terrain", which counted
       both.*
     Measured on each machine and recorded in `BENCHMARKS.md`.
     *Which surface (written down 2026-11-11, #388 — not a change to the terms):*
     `scripts/check-phase-gate.sh` measures these frame terms offscreen at
     1920×1080, on a target that is never presented (`--bench flight`,
     `--bench walk`). The presenting window at the display's resolution is
     measured by `--bench walk --window` and recorded per machine in
     `BENCHMARKS.md` as a companion row; it is not a gate term.
   - The LOD tests T1/T4 from `PROPOSAL_LOD_TRANSITIONS.md` pass: no ring edge
     doubles a step on screen.
1. **Performance.** `--bench gate` holds 1,000+ FPS on every machine, with that
   machine's own far quality, as today. The eyes: three fixed eyes in the new
   landscape (a valley floor, a pass, a peak) plus the flight eye. They are
   chosen once from a fixed seed and recorded in `bench.rs` before the
   terrain blocks land, so the gate measures the target before it is built.
2. **No seams.** A chunk generated with a cold cache and with a cache warmed
   from far away is bit-identical. Neighbouring chunks have identical borders.
   The far terrain's rivers and water agree with the voxels at the join.
3. **Hydrology.** Over many seeds and regions, every river bed descends and
   ends in the sea or a lake, and there is water within N blocks of every spawn.
4. **Flowing water is deterministic.** A replay with flowing water hashes the
   same single- and multi-threaded, and every disturbance settles within a
   bounded number of ticks.
5. **Seasons and years.** Desert snow occurs between 1/20 and 1/10 over 1,000
   sampled years. Seasonal snow lines follow the lapse rate.
6. **The look.** Golden images at the valley, pass, peak and lake eyes in four
   seasons, which the owner has looked at, and which his approval in the PR
   pins.
7. **Everything phases 1 and 2 gate on still passes:** the determinism replay,
   the survival replay, multiplayer and persistence.

#### Not in phase 3

- The underground (caves at scale) is a later, larger phase.
- Boats, villages and routes along the rivers, climbing aids, weather events,
  and the game-rules screen. *(2026-12-23: the owner asked for a design of
  structures and villages; see "Recorded, 2026-12-23".)*
- Shadows and light sources stood in this list until 2026-12-23, when the owner
  asked for them: *"een light engine en goede fluid simulation voor het water
  zouden nice zijn"*. They are in this phase now, step by step as
  [`docs/LIGHT.md`](docs/LIGHT.md) §11 has them.
- Crops, until the owner shapes them.
- **2.9b (hunger, food, the first hostile mobs): later.** The owner decided
  this on 2026-11-09 (*"die kunnen later. we zijn toch nog bezig met de
  engine"*). It was deferred from phase 2 "to phase 3" on 2026-09-05. It is not
  in this phase.

#### Block 3.0 closeout (2026-12-15)

**The owner's decision of 2026-12-14.** Finish the engine as well as it can be finished with what is known today and the
issues that are open now, with the known improvements implemented and the imperfection accepted ("ik accepteer dat ie niet
perfect is, maar als je nog verbeteringen weet verwacht ik dat dat geimplementeerd is"). After that he moves to game
design and world generation. The slow-machine case of the cover pass (a late coarse node standing on its envelope, #423 /
#484) is **kept in the documentation as an open point**, to be taken up again only if play-tests show it. Nothing new was
opened as research on that day: what landed was what was already nearly done.

**What landed, 2026-12-14 to 2026-12-15**

| PR | What | Part of |
|---|---|---|
| #509 (`9fac88f`) | `rustfmt` runs on `ubuntu-latest` instead of a scarce macOS runner (same required check name) | CI |
| #507 (`e35394b`) | Water exists: `SEA_LEVEL = 20`, flooded and sealed caves, water is not solid, nobody spawns in it; `WORLDGEN_VERSION` 3 to 4; `PHASE3` §9.23 | #340 (3.1b), #338 |
| #508 (`d4fdc97`) | A tree across a chunk's floor is held to the same colour and outline bounds as any other (the check compares by the faces an eye can reach); tests and docs only, no golden touched; §9.24 | #433 |
| #486 (`5f3ec24`) | A node drawn below its place loses every depth tie (`LIFTED_DEPTH_SCALE`), so the 250 ms slide of a detail swap no longer shimmers at an on-time hand-over; the slide stays on; the pop measure reports its arms, totals and slide phase; §9.17 corrected | #380 (amendment H) |
| #506 (`a2f2a7e`) | A changed tree list is written in one copy; `prepare`'s three parts are timed (`TREES:` line); the low flight's doubled hole frames are classified as a tree's own outline, not the cull; two "nothing changed" defects fixed | #392 |
| #484 (`3c8435b`) | The cover pass: a late coarse node stands on its envelope (slow machine x10: 226 FLICKER frames to 0 under the morph, 268 to 4 under `--transition dither`); the resting rule stays the mean; at rest nothing is paid; §9.25 | #423 |
| #513 (`02d39a6`) | Water is drawn: one translucent draw over its own arena, the view and haze under water, 14 goldens re-recorded with the owner's approval (listed in the PR) and 4 added; §9.27 | #341 (3.1c), #338 |
| #510 (`fc7d3bc`) | While the voxel box opens after a jump the voxels are drawn only inside the far hole (the veil); `--bench reload --overlap` probes it; §9.26 | #465 |

#506, #484, #513 and #510 conflicted pairwise in code, so each was merged into the next before it landed and the last
head carries the tree main became (`73f2ace`; main's `fc7d3bc` has that exact tree); one real bug was found and fixed doing it: a veiled node's water was still
drawn, so the water ledger consults the veil. `cargo test --all` on that head: 1,648 passed, 0 failed.

**The gate on the M3, on the final tree** (`BENCHMARKS.md` ¹³⁰; quiet, AC power at 100%, no thermal warning, no agents).
`--bench gate`, three runs alternating with main `5f3ec24`: **`GATE: MET at Medium` in all three**, ground 1,032 /
1,030 / 1,034 and hill 1,008 / 1,011 / 1,011 FPS (medians 1,032 and 1,011 against main's 1,051 and 1,023: -1.8% and -1.2%;
the hill eye's margin over the 1,000 gate is 1.1%), flight 4,078 / 3,971 / 4,331. CPU/frame 0.466 and 0.479 ms against
0.458 and 0.477. High misses the gate as it always has on this machine (924-930 and 883-887). `--bench 64`: 492 FPS
against 509, CPU/frame 0.961 against 0.950 ms (one run each, not repeated). The cost is nearly all #513's water (alone:
-2.1% and -1.7%, ¹²⁸); #486, #506, #484 and #510 each measured within noise (¹²⁸, ¹²⁹). #510 reload: 0 frames outside-in at
5 and 20 km on main and on the branch, settled in the same time. Only the M3 was measured; the Windows laptop was off
(below).

**Open points, all of them**

*From the owner's decision*

- **The cover pass on a slow machine (#423, #484, §9.25).** The late node stands on its envelope; what is left is the
  owner's open point plus these, none of which has a test red for it: the 2 FLICKER frames (1 px) under the morph and 4
  (2 px) under dither on the merged tree were not dumped and have no cause named; a late cover is a pop, and under dither
  a step (a node being dissolved is not late: the conservative engineering option, not the issue's); a late node over
  ground that comes up into its rows from below (82 open columns in the CPU proof, 0 px on any slow flight); 64 bytes a
  top instead of 88; `COLUMN_COST` and the "88 bytes per rising top" counts are upper bounds, not measured again; a late
  node's grown box at the frustum's edge has no test.
- **#512 (#478), the far terrain standing in late**, landed after this closeout: see "The evening of 2026-12-15" below.

*#486, depth tie and the slide (§9.17)*

- The aligned arm's step 6 reads 847 / 757 (873 / 816 in the dumped run): it is worse with the slide than at once. Its
  worst frame is where 29 rises and 11 holds end together; 670 of the 873 pixels are inside level-1 nodes, consistent with
  their trees going in at the rise's end, not confirmed by an image dump. No small fix; spreading the trees' arrival is
  new work.
- #380's own 4x is not met by this amendment (3.8x in the base arm). #380 stays open.
- A slide changes a textured surface's pixels on every frame it moves: the total over a step is 2-8x a swap at once's in every
  arm.
- The base arm's denominator is not stable (5,022 to 8,229 inside one binary).
- The one mutant that survives `check-tests-can-fail.sh` (`.max()` to `.min()` in the step count) is equivalent: every run
  has eight steps.

*#510, the veil (§9.26)*

1. A jump of 1.1 to 2.2 km is not an opening: the old and new box overlap, the veil never engages, the far terrain stands in
   front of the voxels as on main. Recommended: open the box from the camera and give the kept sliver back to the far
   terrain, as its own PR.
2. The cut rows (voxels drawn over far quads the hole's side runs through) leave overlap, never more than main's (20 km worst
   frame 280,779 px against main's 574,040; 5 km 21,538 against 585,241). The way to have both is a far join that gives way
   only on quads wholly inside the hole.
3. Overlap after the box has opened at 20 km: 3 frames in one earlier run, not seen again.
4. Ground that crosses the hole's floor or ceiling is not measured.
5. A node across the hole that reaches into it is drawn whole; not measured in flight.
6. Settled-time and per-frame cost are measured at the quiet runs (¹²⁹) only for jumps of 5 and 20 km; 1.5 and 2 km were not
   benched.
7. A veiled coarse node over a finer node's water might leave a gap in the sea while the box opens; not measured.
8. The GPU 5 km jump test no longer bounds the overlap while the box opens (no bound below what nothing veiled gives holds
   with the cut rows in); it asserts no overlap after the box opened and that nodes waited behind the veil. Mutation 13 (no quad
   is ever cut) survives: nothing shows the hole the cut rows are for.

*#513 and #507, water (§9.23, §9.27)*

- The view under water as decision 5 built it did not look right. The owner chose another from images on 2026-12-15, and
  #516 built it (below).
- The far terrain drew no water when this landed; it does since #342 (`docs/PHASE3_ARCHITECTURE.md` §9.29), and the test that
  compares the trees' mean colour where the voxels end has its water back on both sides.
- Water takes no part in the distance morph: where the ground under a shore morphs, the water's edge does not.
- `WaterArena`'s capacity (262,144 vertices) is chosen, not derived; a view that is all sea is not measured.
- Across a node's border the neighbour is read at the node's own level: where two levels meet at a shore a thin strip of a side
  face may be missing or extra. Not measured.
- What the per-frame "is the eye under water" lookup costs is not measured; the lever (keep the answer while the eye stays in
  its cell, forget it on an edit) is not built.
- Decision 2 of #341 ("opaque vertices keep word 2 bits 20-23 at 0") was out of date: those are the morph's. Amended in the
  design doc; the season window of #371 has no home in word 2 any more, and where it goes is #371's to decide again.
- **#513 is over its CPU budget on the M3:** the ground eye's CPU/frame is +0.007 ms against the +0.005 ms the issue allows. The owner approved the water knowing the hill eye stays about 1% over the gate (1.1% on the final tree).
- **#392 waits for its Linux figure**: the budget's own machine was not run; the M3's relative form is met.
  *2026-12-16: measured (`BENCHMARKS.md` ¹³²). The trees cost +0.027 ms at the ground eye and +0.0325 at the hill against a
  budget of +0.010, so it is not met. The gate itself is met at High on that machine. Whether the budget stays is the owner's.*
- #341's own done-when asks for the water's GPU time at every eye and rows on the Linux and Windows machines. On the M3 GPU
  time is n/a and only the ground eye's CPU/frame is +0.007 ms against a budget of +0.005. **#341 is not closed by this block.**
- #507: the level-0 chunks of the game come through the single-block path (one surface height per block, up to four more for
  a cave cell under sea level in a dry column); building them through `generate` is a known, unpulled generation lever. The
  default world's origin is under the sea, so the spawn moved to the nearest dry column and a new default world starts on the
  shore of a lagoon. 9.9% of a 4 km square around the origin floods on seed 0. A golden slab floor in `ring_edge_288m`
  has pits below y 0 that read as sky; extending the goldens' slab downward is an option, not done.

*#506, trees (§11)*

- B (`e44b0a6`, the old `prepare`) was never measured, so ¹²³'s CPU/frame deltas are not shown to be unrelated to the
  tree work. The M3 relative bound is met (0.459 against 0.458 ms, ¹²⁸); the budget's own machine, the Linux laptop, was
  not run.
- The `TreeWork` sum is unasserted, and there is no same-commit switch for the A/B.
- The hole doubling is classified (a pocket of sky enclosed by a tree's own outline, plus a notch where two levels meet), not
  removed: it is real sky.

*#508, trees at a chunk floor (§9.24)*

- Level 0 draws faces back to back across a chunk's floor, hidden from every side; the check now compares by the faces an
  eye can reach. Nothing drawn changed and the faces are still drawn.

*Parked or not proven*

- **#502-#505, the Windows-only stutter measurements, are parked** (they need the Windows laptop, which was off).
- **#469 is not proven closed beyond the sweeps**: #511 sealed the third eye of it, and no test shows a fourth does not exist.

*The owner's, not changed by anyone*

- **#492**, the default transition: main keeps the morph; `--transition dither` stays behind its flag for the A/B.
- **#468**, every screen equal.
- **#493**, the soil colour (chosen 2026-12-15: `#68442c`, baked into `soil.png` and `grass_side.png`; `--dirt-color` stays as a diagnostic).
- **#486's choice**: the slide stays on at 250 ms by the direction of 2026-12-14 (with the depth rule it is 3.8x better in the
  base arm, 3.1x for late swaps, 1.2x on time); `--swap-fade-ms 0` swaps at once for an A/B. His to confirm or reverse.
- **#422**: he looked on 2026-12-15 ("bergen in de verte zijn denk wel goed") and it is closed.
- The goldens the water changed were approved to re-record on 2026-12-14; the 14 are listed in #513.

**What the engine work did not catch, and what it learned**

- A stacked set of squash merges has to be synced with `git merge -s ours origin/main` so that each head's tree stays the one CI
  passed; deleting a merged base branch closes the PRs stacked on it (#513 was closed that way and reopened); retarget first.
- Mutations found tests that could not fail: the water's depth test and drop survived until two tests were written for them
  (#513), and a late slot left late survived until the test settled its nodes with the morph off (#484). Two survivors remain on
  purpose and are said in their PRs: N17 in #484 (a scene built whole sizes its arena without the covers) and mutation 13 in
  #510.
- CI ran into GitHub's macOS capacity from 2026-12-08: jobs were cancelled after 15 minutes without a runner, some PRs needed up to three reruns, and
  #509 moved `rustfmt` to Linux.

### Recorded, 2026-12-15 — the evening after the closeout

The owner answered what was waiting for him, and the work that followed from it landed the same night.

| PR | What | Part of |
|---|---|---|
| #512 | A far patch standing in for something finer stands on that thing's envelope, so nothing shows through it however slowly the voxels load. The ten times slowed low flight went from 15 flickering frames, 14 frames with a hole and 5 stale ones to none; at most 36 patches start on one frame; `PHASE3` §9.28 | #478 |
| #515 | Water to the horizon: a far quad over water is drawn as water, at the height and colour of the voxels'; 4 goldens re-recorded, 1 added; §9.29 | #342 (3.1d) |
| #516 | The view under water as the owner chose it: haze per fragment, 48 blocks of sight, a blue that deepens with the eye's depth, the same for sky and far terrain; 2 goldens re-recorded; §9.27 | #341, decision 7 |
| #517 | The soil is `#68442c`; 1 golden re-recorded | #493 |

**Measured together on the M3** (`BENCHMARKS.md` ¹³¹): the gate is met at Medium in all three runs, ground 1,030, hill 1,007
and flight 4,220 FPS against 1,023 / 1,005 / 4,150 for main without them, in the same window. The hill eye has 0.7% to
spare. The bench's jump of 5 km and back also found a hole near the camera in #512, which no test had shown: a patch
standing in was raised over ground that belongs to the voxels. It was repaired, with two tests, before anything landed.

**What he decided**

- The view under water: the candidate with the most sight, "a bit bluer". No grass belongs under water; that comes with the
  world generation, and so do the trees that stand on pond beds today.
- The soil: halfway between two candidates. The grass green is still "a bit highlighter"; that waits for the textures.
- The far mountains are good as they are (#422, closed).
- **The world is grown from its rivers.** He agreed with the direction, added climate, deep basins, rock layers with ores and
  maps made in the background, and saw a first set of maps. `PHASE3` §12 is the design; blocks 3.3 and 3.4 follow it. What is
  still his to choose is listed in §12.10.

**Left open by these four**

- #512: 36 starts on a frame cost about 1.4 ms on the M3, over the 1 ms aimed for. The way under it (the worker meshes the
  stand-in) is in §9.28 and not built.
- #515: no picture shows one lake crossing from voxels into far terrain; the count of water faces at the gate eyes was not run;
  the default world has ponds and one lake, no sea.
- #516: fog at a moving edge (#491) is left out while the eye is under water, because its slot carries the depth; four more
  pipelines are built at start-up.
- #465, a jump of 1 to 2 km: a first version exists on `fix/465-short-jump`, never built or run.

### Recorded, 2026-12-16 — the night after: the maps the new land grows from

Everything here landed on 2026-12-16. **The game still makes the old land**: the maps, the ranges and the climate are modules
nothing in the game calls yet.

| PR | What | Part of |
|---|---|---|
| #518, #520, #527 | The design of the world from its rivers (`PHASE3` §12), the issues it touches written out, and the prototype with rock layers and a volcano. Documents and an example | #350, #351, #519 |
| #523 | The gate's eyes as rules on the landscape, `--bench worldgen`, and the complete ban on floats that differ between machines; `BENCHMARKS.md` ¹³³ | #349 |
| #524 | The maps: the height as the cheapest climb from the sea, on four nested grids, compared with the prototype; §12.12 | #350, part 1 |
| #526 | The machinery round them: regions made on their own, a cache, the ground at a column, a tile and a far patch, and a bound on the surface; §12.13 | #350, part 2 |
| #529 | Mountain ranges and the steep rings of plateaus, and the bound that knows them; §12.14 | #351, part 1 |
| #528 | The climate as integers: temperature and humidity on a lattice of 256 blocks; §12.16 | #361 |
| #525 | A jump of 1.1 to 2.2 km opens from the camera outwards; §9.30 | #465 |
| #521, #522 | The inventory, the furnace and the HUD fit any screen from 320 x 180 up | #394 |
| #502 to #505 | Switches that measure how frames reach the screen, and what they showed on the Windows laptop; no default changed | #501, #388 |

**The gate at the new eyes on the M3: not met** (`BENCHMARKS.md` ¹³⁵, the first quiet runs there). At Medium the valley reads
1,213 / 1,210 FPS, the pass 1,292 / 1,291, the flight 4,338 / 4,033 and **the peak 757 / 760**. With the far terrain off the
peak reads 1,013 / 1,010, so most of its frame is the voxels. It is not a regression: nobody had measured there. No lever
has been tried, because the land at the eyes changes as soon as the game uses the maps; it is measured again then. The Linux
and Windows rows are not taken.

**What the maps cost on the M3** (`BENCHMARKS.md` ¹³⁶): making everything the whole view needs takes 1.5 s on four threads,
the ranges in, and the first chunk can start after a third of a second.

**What he decided**

- A small river may dry up in a desert. Its dry bed goes on to the sea or to a basin.

**Left open**

- *The game on the maps* (#350, part 3): the voxels, the far terrain, the workers and one `WORLDGEN_VERSION` step. It runs on
  a branch.
- *Rock layers* (#519): the first half is written on a branch.
- *Deep water lets too much through.* The water's opacity is one number (`WATER_ALPHA`, 0.65) however much water the eye looks
  through. Over a deep sea the side wall of the far water shows through the near water as a dark rectangle, and the sky shows
  where the sea floor lies under the voxels' box. The opacity has to grow with the way through the water (#341).
- *The rain shadow* dries the land behind 67% of the ranges; #361 asks for 80%.
- What is his to choose about the world is in `PHASE3` §12.10.

### Recorded, 2026-12-23 — what the owner decided about the world, and what he asked for next

**The world, 21 and 22 December.** He went through the design question by question. All of it, in his words, is in
[`docs/PHASE3_ARCHITECTURE.md`](docs/PHASE3_ARCHITECTURE.md) §12.22. In short:

- Less sea (25 to 30%), winding deep into the land, with land always in sight within three minutes of sailing. Inland water
  follows the humidity.
- Mostly hills and mountains with fewer vertical walls, so a route up can be found or made; young ranges steep, old ones
  gentle; now and then a flat delta.
- Rock layers that wind through the ground, each with its own ore and a colour that matches it. There are no height bands, and
  the clusters grow as you follow a layer.
- What each ore is for, and steel instead of iron tools.
- Swimming with drowning (#343), saplings and leaf decay as in the classic voxel game (#374), canyon walls and colours (§12.21).

**What he asked for on 23 December.** *"dingen waar je aan kan denken zijn de world generation die we uitgewerkt hebben. Je kan
ook alvast bedenken hoe structures zouden werken en in de wereld zouden zitten. hoe zouden dorpen werken? [...] ook het grootste
ding, maar een light engine en goede fluid simulation voor het water zouden nice zijn. daar kan je denk veel agent kracht voor
gebruiken om dat lekker door te werken."*

| Asked for | What happens now | Where |
|---|---|---|
| The world as decided | Built: canyons, lakes, then the sea and the climate, then the rock layers with their ores | #348, #353, #569, #570 |
| A good fluid simulation (block 3.2) | Designed again now that rivers, lakes and seas exist, then built | #344 to #347 |
| A light engine | Designed, then built from its first visible step on; block 3.7's sun and night (#366 to #368) are part of it | a document of its own |
| Structures and villages | Designed only. When they are built, and what they contain, is his | a document of its own |

The exit gate does not change.

### Recorded, 2026-12-30 — the review, and block 3.0 reopened: one rule per problem

On 2026-12-29 the owner asked for a critical look at the code and the goal behind it, the engine
first. The review (`docs/PHASE3_ARCHITECTURE.md` §13.1) found good foundations and a code base that
grows only by addition: about 150,000 lines of Rust on 2026-12-15, 300,907 on 2026-12-29. The
owner, 2026-12-30: *"ik had al het vermoeden dat de code base alleen aan het groeien was. zeker het
lod engine verhaal is vgm echt omslachtig geworden en kan denk logischer en makkelijker"*. He asked
for a plan and agreed to it: *"ja zet het in het ontwerp zodat volgende sessies en agents er
automatisch mee aan de slag kunnen"*.

**What that changes.** Block 3.0, closed out on 2026-12-15 with its imperfection accepted, gets
four more parts. Their issues carry the block number in the title, so `./scripts/next-block.sh`
offers them before every open world block and a session told to go ahead starts here; the owner's
word changes that order as it changes any other. The design is `docs/PHASE3_ARCHITECTURE.md` §13,
and §13.2 lists the rules every block of the round holds.

| Part | What | Blocks |
|---|---|---|
| **3.0d** | The tools tell the truth: the defects the review found, one frame function for the game, the benches and the golden images, measuring that measures, and the size of each crate recorded | 3.0d1 #646, 3.0d2 #647, 3.0d3 #648, 3.0d4 #649 |
| **3.0e** | Delete, with no change in behaviour: what nothing calls, what exists only to measure, studies, old worlds and the second region builder, comments that describe what is gone | 3.0e1 #650, 3.0e2 #651, 3.0e3 #652, 3.0e4 #653, 3.0e5 #654 |
| **3.0f** | The LOD engine, one rule per problem: one transition, one node table a side with one swap rule, one hand-over between voxels and far terrain, one rule for seams, one reading of the world for every level | 3.0f0 #655, 3.0f1 #656, 3.0f2 #657, 3.0f3 #658, 3.0f4 #659, 3.0f5 #660, 3.0f6 #661, 3.0f7 #662, 3.0f8 #394 |
| **3.0g** | The world generator's doubles: the halo on many seeds, one rule for the height of water, the canyon's river, `maps.rs` by job, a block query that works its column out once | 3.0g1 #663, 3.0g2 #664, 3.0g3 #665, 3.0g4 #666, 3.0g5 #572 |

**The earlier issues are not dropped.** The open issues of 3.0a and 3.0b, and two without a
block, are moved under the block that does them, as its acceptance test: #388 under 3.0d2; #380
under 3.0f1; #318 under 3.0f3; #465 and #478 under 3.0f4; #423 and #632 under 3.0f6; #392 under
3.0f7; #394 is 3.0f8 and #572 is 3.0g5. The two that are blocked stay as they are (#479, #386).
PR #468 (for #394), last updated on 2026-12-16, conflicts with `main`; 3.0f8 redoes it on the
simplified engine and closes it.

**What is the owner's in it.** The cross-fade is the only transition: his yes to the plan that
named it. A block that changes what he approved brings pictures first (3.0f5's cover pass, 3.0g2,
3.0g3, and 3.0f1 if the morphs show under the cross-fade); while it waits for his word it is
labelled `blocked`, so nothing stops for it. Rock layers (#570) are untouched. When the round is
done is filled in by us in §13.8, and his word replaces it. The phase's exit gate does not move.

### Recorded, 2026-09-18 — the owner's starting shape for the pause menu

Not yet built, not yet an admitted feature per the rule above — recorded here
because the owner dictated it directly, as the shape phase 3's menu work starts
from once phase 3 is actually scoped:

- A pause menu with: **Options** (empty for now — real settings come later),
  **New World** (generates a fresh world on a new seed), **Play mode**
  (Survival / Creative, for now — no third mode decided), and a **command
  interface**, available in both play modes, with individual commands
  toggleable off for survival later (none disabled yet). `/tp` is the one
  command wanted now.

  *2026-11-09: Options is no longer empty. The far-terrain quality keys
  (1–4 for the level, A for auto, B for the benchmark) live there (#289).*

  *2026-11-09: the third play mode is decided: Spectator, on F4. See
  "Recorded, 2026-11-09 — play modes" below.*

Creative mode and the options-menu shell that exposes it are being built ahead
of this list, directly from the owner's request ("chill to be able to fly
before we get to worldgen") — not as a phase-3 admission, the same way the
multiplayer goal finished phase 2 before phase 3 started. The rest of this
list (new world, the fuller command set, real options) is phase-3 scope proper.

**2026-09-26, the owner asked for the menu to be finished next**, and settled
what New World does with the world it replaces: **it is kept, not thrown
away** — moved aside as `saves/world-<date>-<n>` — chosen over deleting it and
over a world list. There is no screen to load a kept world yet; one can be
added later without anything else changing. Play mode carries over to the
new world, since it is a setting from the same menu rather than something
found in the world.

**2026-09-26, later: the commands.** Asked which commands join `/tp`, with
`/seed`, `/time`, `/give` and `/gamemode` offered as examples, the owner said
*"qua console commands mogen de paar suggesties die gegeven waren"*: the
suggestions stand. `/give <item> [count]`, `/gamemode survival|creative` (the
pause menu's `[C]`, by the same server path) and `/seed` are built, and a
command's answer now comes back to whoever typed it, on screen for five
seconds (`Effect::CommandReply`). **`/time` is not built**, because there is no
time of day to set. `Lighting::time_of_day` is plumbing for a day/night cycle
nobody has designed, and a cycle is a gameplay system, not a side effect of a
command. `/time` answers with exactly that until the owner shapes one.

**2026-12-24, after playing: easier commands, and flying fast.** *"krijg het met
veel moeite werkend. dat moet makkeljiker kunnen. ook werkte ctrl v niet"*: T or
any key that types a `/` opens the console, also from the pause menu, and Ctrl+V
pastes. And *"kan je toevoegen dat in f4 mode, de scrollmodus een soort
vliegsnelheid bepaald, het laagste is de huidige stand, en het kan eigenlijk
oneindig omhoog"*: the wheel does that in Spectator.

### Recorded, 2026-09-26 — how far the world is drawn

The owner's answer to #264 (*how far should the world be drawn?*):
*"daadwerkelijk oneindig … ik wil dat je daadwerkelijk honderden kilometers kan
zien, als je hoog genoeg bent en het landschap mee werkt."* The same day he
settled 262 km first, and set the look: *"het moet er wel uitzien alsof elk
blok gerenderd is"*, without rendering every block. The measurements and the
design are in [`docs/PROPOSAL_FAR_VIEW.md`](docs/PROPOSAL_FAR_VIEW.md): a new
far-terrain renderer from 1 km out, with the voxel rings left where they are.
The haze, and the band between 160 m and 1 km, are left for him to judge from
images.

**A gate decision, recorded here because gates only move with a note:** asked
whether the 1000-FPS criterion should measure the distance a player actually
sees rather than a fixed 1,024 blocks, the owner said yes. Today those are the
same distance, so nothing changes yet. He also settled how it is measured:
three fixed first-person eyes (ground y = 40, hill y = 300, flight y = 3,000),
each at the full view distance and each at 1,000 FPS or more on both machines.
The criterion's command changes in the proposal's block F1, *before* the view
distance grows, so the gate never measures less than the game draws.

**Quality per PC, the owner's call, 2026-09-26/27.** The far terrain at full
quality put the M3 under 1,000 FPS from the ground and the hill. The owner's
answer was not to pick one setting for everyone: *"zorg dat er een benchmark
gedaan wordt en dat er meerdere opties zijn. zo kan je per pc instellen wat het
beste is om toch fps doelen te halen. de gebruikers kunnen dan ook kiezen of ze
performance of looks willen optimaliseren"*, and then: *"het mooiste zou zijn
als er een autobenchmark draait op een gegeven moment, die zorgt dat je game
nooit onder je maximale refresh rate van je monitor komt tijdens het spelen."*
So the far terrain has qualities (Off, Low, Medium, High). A benchmark picks the
best one that holds **the monitor's refresh rate** on that PC, the player can
choose otherwise in the options, and frames missing the refresh rate in play
step it down. For the engine's own gate this reads as follows: `--bench gate`
reports the best quality that holds 1,000 FPS at every eye. `Off` can never pass
it, because the flight eye must see something. **Confirmed by the owner on
2026-09-27**, asked with the numbers in front of him (Windows and Linux hold
1,000 at High, the M3 only at Low): each machine may have its own quality, and
the gate is met when one with the far terrain on holds 1,000 at every eye.


### Recorded, 2026-11-09 — play modes

The third play mode is decided. The owner, in his own words:
*"ik wil graag een creative mode waarbij je gewoon op de grond loopt en er niet
doorheen kan vliegen. een survival mode die hetzelfde werkt (maar dan survival
natuurlijk), en een spectator mode, waarbij je door alle blokken heen kan
vliegen en echt kan "spectaten". … wellicht kan [F4] wisselen tussen de
normale modus en spectator"*. Asked two follow-up questions, he answered:

- **Leaving Spectator:** *"Terug waar je was"*. You are back where you pressed
  F4. The body waits there, frozen, and the camera is dropped.
- **Where F4 works:** *"Overal"*: in Survival and in Creative.

So **Survival** and **Creative** both walk with collision; Creative still differs
only by taking no damage and by its loadout. **Spectator** is a camera that flies
through everything and takes no part in the world. The server rejects its edits,
furnace clicks, crafting and pickups. It takes no damage. Others see the body,
not the camera. `[C]` in the pause menu keeps choosing the normal mode, and
`/gamemode spectator` enters Spectator. This replaces the 2026-09-18 note's
*"Survival / Creative, for now — no third mode decided"*, and the free-fly debug
mode that Creative used to fly with. Design and tests: issue #305.

### Recorded, 2026-11-09 — climate, biomes and seasons

The owner set the direction for the world's climate in a design conversation:
seasons that change the biomes, altitude as climate (high plateaus with mountain
lakes above a tree line, a long descent to large seas), two climate axes
(warm/cold × dry/wet) laid over the infinite world as an organic patchwork with
no hemispheres, biomes as an exaggerated caricature (volcanoes, islands, giant
forests, tree species that blend), a 40–60 minute day with a quarter of it dark,
seasons of at least three hours, years that differ (snow in a desert once in
10–20 years), **no temperature mechanic for the player**, and rivers as the
backbone of the geography (always reaching the sea, valleys and passes that later
routes and villages follow). His words, and
engineering's proposal for building it, are in
[`docs/PROPOSAL_CLIMATE.md`](docs/PROPOSAL_CLIMATE.md). It is a proposal: it
becomes blocks when it is planned as a phase.

---

## Where the existing open issues land

| Phase 1 | Phase 2 | Engine work, scheduled against phase 3 |
|---|---|---|
| none open (all closed) | none open (all closed) | #28, #32, #33, #42, #130, #131, #132, #264, #271, #299 |

*As of 2026-11-09, from `gh issue list --state open`.* Every phase 1 and phase 2
issue that used to be listed here is closed. The open ones are all engine work
scheduled against phase 3: #28, #32, #33, #42, #130, #131 and #132 (GPU culling,
draw order, MSAA); #264, the far-view question (answered by the owner;
`docs/PROPOSAL_FAR_VIEW.md` is the proposal, in progress); #271, the DX12 naga
note; and #299, the haze (F5).

Each phase is the GitHub milestone of the same name, and every open issue is
filed under one — an issue that fits no phase is unscheduled work, not a reason
to start. Issue titles carry their block number, and **`./scripts/next-block.sh`
prints what to work on next** so that ordering is read rather than judged. An
issue labelled `blocked` (waiting on an owner's answer) is never offered as
next — `next-block.sh` lists it separately, under "Waiting for the owner",
until the label comes off (`CLAUDE.md`: "Nobody waits on a question").

[#52](../../issues/52) (selected-block highlight) rides along with phase 1's
player work — you cannot aim at a block you cannot see you are aiming at.

The M0–M8 milestones in `PLAN.md` §7 are superseded by these phases. `PLAN.md`
keeps what it is good at — the technical approach and the recorded findings — and
no longer answers "what ships when"; this document does, and only this document.
