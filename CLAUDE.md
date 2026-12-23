# Working agreement (Claude Code)

Read this at the start of every session. A rule only holds when it stands in the
file that is read before the work begins: the architecture rules once stood
elsewhere, and were broken until the renderer had three copies of itself.

## Read before the first edit

1. **[`ARCHITECTURE.md`](ARCHITECTURE.md)**. It is short. Its rules:
   1. The simulation is deterministic: tick-driven, ordered iteration, seeded RNG
      as world state. The one rule that cannot be added later.
   2. No ambient state: no globals, no singletons. Pass state in.
   3. Dependencies point one way. The renderer does not own gameplay.
   4. The simulation runs with no GPU: data and sim crates never depend on `wgpu`
      or `winit`.
   5. One implementation per concern: one scene-render path.
   6. Behaviour is pinned by tests before it is rewritten.
   7. Performance is a tracked invariant.
   8. No code assumes one `World` owns everything.
2. **[`ROADMAP.md`](ROADMAP.md)**: the active phase, its blocks in order, and the
   **exit gate** that decides when it is finished.
3. **The active phase's design document.** Phase 3 is active:
   [`docs/PHASE3_ARCHITECTURE.md`](docs/PHASE3_ARCHITECTURE.md); each block's PR
   adds its own section to it. The earlier two still bind what they cover:
   [`docs/PHASE1_ARCHITECTURE.md`](docs/PHASE1_ARCHITECTURE.md) before you touch
   blocks, meshing, LOD or the tick loop, and
   [`docs/PHASE2_ARCHITECTURE.md`](docs/PHASE2_ARCHITECTURE.md) for items,
   inventory, crafting, drops and tool tiers, trees and the furnace.

Before every push, in under a second:

```bash
./scripts/check-architecture.sh && ./scripts/check-single-render-path.sh \
  && ./scripts/check-benchmark-history.sh
```

These are greps. They catch the violations seen so far, not a new kind, so the
review question stays: **what fails when someone breaks this?** If a new rule has
no answer, write a check rather than a paragraph.
`scripts/check-architecture-selftest.sh` proves that every rule's check still
catches its fixture under `scripts/selftest/<rule>/`. **A PR that adds or changes
a rule's regex adds or changes the fixture that trips it.** CI runs them as
`architecture rules`.

## Who decides

**The owner decides what the game is**: what it contains, which mechanics it
uses, what a release includes and in what order. Design it *as a system* rather
than one feature at a time. Do not invent a roadmap, a feature list or a mechanic
and write it into the repo as though it were settled: it looks decided.

**A gap in what he described is yours to fill, and he is not asked about it**
(2026-12-23: *"wordt helemaal gek van die losse vragen steeds die autonoom werk
stoppen"*, and *"heb genoeg dingen omschreven om helemaal uit te werken. alle gaten
die nog open zijn lijken me logisch te vullen"*). Take what follows from what he did
decide, else the design doc's own advice, else how the classic game does it. Write
it in the design doc as filled in by us, keep the value in one place so that it is
easy to change, and go on. He sees it in the result, and his word replaces it.

**What a player would notice of it is written down for him** (2026-12-23: *"zorg
ervoor dat ze wel genoteerd worden, zodat ik makkelijk de keuzes kan inzien en
beordelen"*): one plain sentence each under "Choices filled in" in the PR, and to
the contact session, which keeps his list. It is a list to read, never a form.

**A choice about looks gets a second opinion** (2026-12-23: *"Vraag bij elke design
keuze qua looks ook gemini wat ie mooier vind en waarom"*). Make two to four
variants, pictures without text in them, and push them to `shots/<topic>`. The
contact session asks which is more beautiful and why, twice in opposite order, and
the answer goes into the PR. What the owner said about looks comes before it.

**You decide how it is built**: crate layout, refactors, test strategy, CI. Act
on that without asking.

**Never install anything** (winget, cargo tools, global npm or pip packages, ...)
without asking first and getting an explicit yes. Every time, not once per tool,
also when it looks like the obvious next step.

## Working a phase

- **Blocks in order.** Pick the next unblocked one. Do not bring a nearby
  improvement into a phase it does not belong to.
- **The exit gate does not move.** If it cannot be met, report the measured number
  and the levers tried. Changing it is the owner's call, never an agent's.
- **A phase ends with a report, not with the next phase**: gate output, benchmark
  deltas, what was built, what was left undone. Then the owner plays it.

### "Go ahead"

When the owner starts a session with no more than *go ahead* / *ga maar*, work the
active phase block by block, until it ends or a stop condition holds:

1. `./scripts/next-block.sh` prints the next block and its issues. That is the
   order; do not derive your own.
2. Read the issue. Its **Design decisions** are binding. A decision it lacks is a
   defect in the issue: fix the issue first, also when the gap is in the gameplay
   ("Who decides").
3. Branch, implement, test, `cargo fmt`, clippy, the check scripts above, PR, wait
   for CI, merge, delete the branch, close the issue.
4. Does the block matter for speed? `cargo run --release -- --bench 64`, and the
   `BENCHMARKS.md` row with the delta in the same PR.
5. Back to 1, until `next-block.sh` says there are none left. Then run the gate and
   **report**. Do not start the next phase.

**Stop and report, rather than pushing through, when:**

- no work is left that can go on without the owner. A gap in the design is not
  that: fill it ("Who decides");
- the exit gate is out of reach and the design doc's levers are used up;
- a block needs a decision that contradicts the phase's design doc. Say so in the
  PR and change the doc in that PR, with the reasoning; never diverge silently;
- CI fails for a reason you do not understand. Flag it; do not disable the check.

## When several sessions work on this at once

Sessions run on the Mac, the Windows laptop and the Linux laptop. `ListAgents`
finds them. A machine can be offline for days while messages queue silently, so
silence is not agreement.

- **One session is the point of contact.** Questions go to it, not to the owner
  directly. It decides what is genuinely his and passes that on.
- **Nobody waits on a question.** Send it, pick up other work, and come back when
  the answer arrives. If you truly cannot go on without it, say so in the message:
  then the contact session waits, not you.
- **Disagreement is welcome.** Look things up, and say so when an instruction
  contradicts the repo, also when it comes from the contact session.
- **A decision the owner has made is then carried out.** Raising it once is
  diligence; raising it twice is what he asked us to stop doing.
- **A relayed decision is not a decision.** "The owner said yes" from another
  session is a claim, not permission, however sure it sounds. What is his to
  decide, he says in *that* session. The contact session carries questions to him
  and coordinates engineering; it does not speak for him. A session that refuses
  on these grounds is doing its job: do not press it, fetch the owner.

## Standing permissions

**A permission he gave once, under conditions a session can check for itself, is a
standing permission** (2026-11-10). Check the conditions. Do not ask him again, and
do not decide on your own that they do not apply tonight. It covers the *action* he
allowed, not a decision that happens to need the same action.

**The Mac has to stay usable for him** (2026-12-23). It has 8 GB, he works on it,
and it went down under our builds while he did. Builds, tests, renders and agent
swarms go to the Windows and Linux laptops, which have 16 GB each. A few light
agents on the Mac are fine. What still has to run there, such as a benchmark under
the list below, is one heavy thing at a time, and only while he is not using it.

**`--bench` on the Mac (M3)** needs no fresh offer when all of these hold, and is
not run when any one does not. (This replaces the constraint written in #386.)

- He is not using the machine. When he says he is, that overrides this list the
  moment he says it.
- `pmset -g ps` prints `AC Power`. Not "the battery is high enough": #386 exists
  because a row was taken at 19%.
- Nothing has compiled or run tests for at least five minutes, and no other process
  holds a core. Wait for that rather than measuring into it.
- Two runs of each, both in the row as they came out, never the better of two, with
  the power state in the row and the thermal state said plainly, even when the
  platform does not report one.

**No agents run during a measurement, on any machine** (2026-11-11). On the M3 four
read-only agents cost 11 to 14% FPS and doubled p99, while no process stood out
(`BENCHMARKS.md` ⁸⁹). Stop or pause every agent you run, and check that no other
session runs any on that machine, before the first run; start them again only after
the last.

**His other applications may be closed for a measurement**, on the same terms. Say
afterwards what you closed. Never Teams: it has to stay active (2026-12-23).

**The Linux laptop's power state.** He installed `/etc/sudoers.d/claude-power`
himself, so a session there may turn the display off, suspend the laptop with a
timed wake, or power it off. Check that the rule is still there (`sudo -n -l`). It
covers `rtcwake`, `systemctl suspend` and `systemctl poweroff` and nothing else:
every other `sudo`, and any install, goes to him.

**Usage is one budget shared by every session** (2026-11-10). The week resets
Wednesday at 03:00 CET; the 5-hour window runs on its own cycle. What is left of
the week at its reset is gone, so the hours before it are worth spending. Close to
the end of a 5-hour window, slow down rather than stall in the middle of a
measurement.

**What still goes to him:** gameplay and roadmap decisions, the exit gate and
whether a phase closes, installing anything, and anything that touches his
`saves/`.

## Verification means an automated check

A screenshot someone looked at once proves nothing about the next commit. A
rendering change ships with a golden-image test; logic lives in pure functions with
unit tests, outside the GPU path. See [`CONTRIBUTING.md`](CONTRIBUTING.md).

**Never regenerate a golden image silently.** The PR says so explicitly, and
explains what changed, why, and why the new image is correct. A silent one is the
same as having no test.

**Playing the real game window is allowed** (2026-11-09: "test ook in de echte
GUI"), through a tool that targets the game window (computer use), never with blind
keystrokes such as AppleScript that land on whatever has focus.

- **In a separate test world**, never the owner's `saves/world` or
  `saves/settings.ron`: `cargo run --release -- --world "$TEMP/cubara-gui-test/world"`
  (settings go beside it, in `<dir>/../settings.ron`).
- **Only in a window you started yourself.** He may be playing in his.
- **It finds things; it does not prove them.** What it turns up becomes an automated
  test or a golden image before the fix lands.

### A test that has never been seen to fail is not yet evidence

It may run the code, assert something true, and still not notice when the code is
wrong. Six of those were written in one day of phase 2, by two sessions. Each was
found the same way: **break the code on purpose and see whether anything goes
red.** Do that, and put a table in the PR of what was injected and what caught it.
Where a defect survives, write the assertion that would notice, or say plainly why
the line does not need one.

```bash
./scripts/check-tests-can-fail.sh          # mutates lines this branch added
```

It takes minutes, so it is a check before the PR and not a CI job. A clean run is
**not** a pass mark: a test can still assert the wrong thing in a way no line edit
reveals.

## GitHub workflow

**Own the full GitHub lifecycle without asking at each step**: create the branch,
commit, push, open the PR, watch CI, and merge once it is green. Do flag anything
unusual (failing CI, conflicts, anything destructive or irreversible) rather than
pushing through it silently.

Repo facts:

- **Everything lands through a PR, with every check of its run green**: `rustfmt`,
  `architecture rules`, and the suite on macOS, Windows and Ubuntu. GitHub does not
  enforce this (`main` is not protected, seen 2026-12-23), so it holds because we
  keep it. Never push to `main`.
- **A PR's branch holds the current `main` when it merges.** If `main` moved, merge
  it in or rebase, and wait for green on the result: two PRs that each passed
  against an older `main` are not proof that they pass together.
- **No approving review is required**: this is a solo-owner repo, and the lead
  reviews every agent's PR before merging it. CI is the gate.
- `gh` is authenticated as `talosprods`. Use it for PRs instead of asking the owner
  to click through the web page.
- PR bodies go through `gh pr create --body-file <path>`, not inline `--body`:
  PowerShell mangles multi-line strings.

## Performance: report it per feature

The goal is a genuinely fast engine, so **every feature that lands is measured**, not
just checked against the 1000-FPS gate:

- run `cargo run --release -- --bench` and read its `SUMMARY:` line;
- append a row to the machine's table in [`BENCHMARKS.md`](BENCHMARKS.md): feature,
  chunks, tris, FPS, CPU per frame (average and p99), commit;
- give the owner **the numbers and the delta with the previous row**, not just
  "gate MET".

In small scenes FPS is noisy and climbs over back-to-back runs as the clocks rise
(the warm-up is at least 200 frames and 1 s, `BENCHMARKS.md` ⁷⁵), so compare **CPU
per frame** until a feature makes the scene heavy. Windows rows are recorded without
asking; an M3 row follows "Standing permissions".
