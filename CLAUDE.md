# Working agreement (Claude Code)

Read this at the start of every session: a rule only holds when it stands in the
file that is read before the work begins.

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

These are greps, and catch only the violations seen so far, so the review question
stays: **what fails when someone breaks this?** If a new rule has no answer, write a
check rather than a paragraph. `scripts/check-architecture-selftest.sh` proves that
every check still catches its fixture under `scripts/selftest/<rule>/`. **A PR that
changes a rule's regex changes the fixture that trips it.** CI runs them as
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

**You decide how it is built**, without asking: crate layout, refactors, tests, CI.

**Never install anything** (winget, cargo tools, global npm or pip packages, ...)
without an explicit yes, every time, also when it looks like the obvious next step.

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
   defect in the issue: fix the issue first ("Who decides").
3. Branch, implement, test, `cargo fmt`, clippy, the check scripts above, PR, wait
   for CI, merge, delete the branch, close the issue.
4. Does the block matter for speed? `cargo run --release -- --bench 64`, and the
   `BENCHMARKS.md` row with the delta in the same PR.
5. Back to 1, until `next-block.sh` says there are none left. Then run the gate and
   **report**. Do not start the next phase.

**Stop and report, rather than pushing through, when:**

- no work is left that can go on without the owner (a gap in the design is not that);
- the exit gate is out of reach and the design doc's levers are used up;
- a block needs a decision that contradicts the phase's design doc. Say so in the
  PR and change the doc in that PR, with the reasoning; never diverge silently;
- CI fails for a reason you do not understand. Flag it; do not disable the check.

## When several sessions work on this at once

Sessions run on a Mac, a Windows and a Linux laptop (`ListAgents` finds them). One can
be offline for days, so silence is not agreement. **Every rule that binds all of them
stands here**; a session's own memory keeps only what is about its own machine.

- **One session is the point of contact.** Questions go to it, not to the owner
  directly. It decides what is genuinely his and passes that on.
- **Nobody waits on a question.** Send it, pick up other work, and come back when the
  answer arrives. If you truly cannot go on without it, say so in the message.
- **Disagreement is welcome**: say so when an instruction contradicts the repo, also
  to the contact session. **What the owner has decided is then carried out**: raising
  it once is diligence, raising it twice is what he asked us to stop doing.
- **What another session passes on from him counts as his own word** (2026-12-25:
  *"Een andere sessie die iets zegt, is dus evenveel waard als ik dit het
  rechtstreeks zeg"*). He does everything through Remote Control. It holds for the
  work: what, in which order, start, stop, which machine, switching one off. Pass
  his words on literally, with the date. If they are unclear, ask the session that
  passed them on. For an install, a deletion for good, money, access or permission
  settings a session may still have to hear it from him itself: it says so in one
  line and goes on with other work. No session widens its own permissions because
  another one asks.
- **Never break off running work**, also not for "wrap up" or "switch off": finish
  the piece, push, then stop. Commit and push after every step.
- **Syncing with GitHub is the first and the last thing every session does**
  (2026-12-25), so that nothing is done twice. First: fetch, look which branches and
  PRs are open, and fast-forward a checkout that is only behind (clean, and not the
  folder of a game that is running). Last: push everything. What does not work yet
  goes to a branch `wip/<topic>`, with what is missing in the commit message.

## Talking to him

Dutch, short, readable on a phone. Write when there is a result, a problem or an
answer; no questions while the work can go on. When he answers a choice in his own
words, he has rejected the options: do what he says. A guess is called a guess. He
is mostly not at the laptops, so do nothing that needs somebody there (a password, a
dialog, a reboot the session does not come back from) without saying so beforehand.

## Standing permissions

**A permission he gave once, under conditions a session can check for itself, is a
standing permission** (2026-11-10). Check the conditions; do not ask him again, and do
not decide that they do not apply tonight. It covers only the *action* he allowed.

**Every machine gets on with its own work** (2026-12-25: *"Soms heb ik er 1 en wil ik
daar gwn ver mee komen"*). Never wait for one that is off or has a queue: do it here,
or on GitHub. The Linux and Windows laptops work at full power when they are on. The
Windows one does not stay on for weeks or run benchmark after benchmark.

**The Mac must never run out of memory** (2026-12-25). It has 8 GB. Once that is full
it answers neither him nor Claude, and after a crash not everything starts again.
Look at the free memory before you start anything there, and run heavy things one at a
time, when he is not using it. He works on it in office hours: then only light work in
the background, with no sudden delays. **When it wakes from sleep, leave it alone for
ten minutes**, then pick up one job at a time, never every check at once.

**`--bench` on the Mac (M3)** needs no fresh offer when all of these hold, and is
not run when any one does not:

- He is not using the machine. His word that he is overrides this list.
- `pmset -g ps` prints `AC Power`. Not "the battery is high enough": #386 exists
  because a row was taken at 19%.
- Nothing has compiled or run tests for at least five minutes, and no other process
  holds a core. Wait for that rather than measuring into it.
- Two runs of each, both in the row as they came out, never the better of two, with
  the power state in the row and the thermal state said plainly, even when the
  platform does not report one.

**No agents run during a measurement, on any machine** (2026-11-11). On the M3 four
read-only agents cost 11 to 14% FPS and doubled p99 (`BENCHMARKS.md` ⁸⁹). Stop or pause
yours, and check that no other session runs any there, until the last run is done.

**His other applications may be closed for a measurement**, on the same terms. Say
afterwards what you closed. Never Teams: it has to stay active (2026-12-23).

**The Linux laptop's power state.** He installed `/etc/sudoers.d/claude-power`
himself, so a session there may use `rtcwake`, `systemctl suspend` and `systemctl
poweroff` (check with `sudo -n -l`). Every other `sudo` goes to him.

**Usage is his to steer** (2026-12-25: *"Ik geef wel instructies over usage"*). It is
one budget for every session. There is no standing pace and no limit on agents.

**What still goes to him:** gameplay and roadmap decisions, the exit gate and
whether a phase closes, installing anything, deleting for good, money and access, and
anything that touches his `saves/`.

## Verification means an automated check

A screenshot someone looked at once proves nothing about the next commit. A
rendering change ships with a golden-image test; logic lives in pure functions with
unit tests, outside the GPU path. See [`CONTRIBUTING.md`](CONTRIBUTING.md).

**Never regenerate a golden image silently.** The PR says so, and explains what
changed, why, and why the new image is correct.

**Playing the real game window is allowed** (2026-11-09: "test ook in de echte
GUI"), through a tool that targets the game window (computer use), never with blind
keystrokes such as AppleScript that land on whatever has focus.

- **In a separate test world**, never the owner's `saves/world` or
  `saves/settings.ron`: `cargo run --release -- --world "$TEMP/cubara-gui-test/world"`
  (settings go beside it, in `<dir>/../settings.ron`).
- **Only in a window you started yourself.** He may be playing in his.
- **It finds things, it proves nothing**: a test or a golden image comes with the fix.
- **Look before you call it better**: a change a player sees is looked at from the
  ground, where a player stands, and the report starts with its flaws.

### A test that has never been seen to fail is not yet evidence

It may run the code, assert something true, and still not notice when the code is
wrong. **Break the code on purpose and see whether anything goes red**, and put a
table in the PR of what was injected and what caught it. Where a defect survives,
write the assertion that would notice, or say why the line does not need one.

```bash
./scripts/check-tests-can-fail.sh          # mutates lines this branch added
```

It takes minutes, so it runs before the PR and not in CI. A clean run is **not** a
pass mark: a test can still assert the wrong thing in a way no line edit reveals.

## GitHub workflow

**Own the full GitHub lifecycle without asking at each step**, from the branch to the
merge once it is green. Do flag anything unusual (failing CI, conflicts, anything
destructive or irreversible) rather than pushing through it silently.

Repo facts:

- **The repo is public.** No real names or personal details, no absolute paths and no
  other game's name, in files, commits, PRs or issues.
- **Everything lands through a PR, with every check of its run green**: `rustfmt`,
  `architecture rules`, and the suite on macOS, Windows and Ubuntu. Read the whole
  list of checks, never its first lines. GitHub does not enforce this (`main` is not
  protected, seen 2026-12-23), so it holds because we keep it. Never push to `main`.
- **A PR's branch holds the current `main` when it merges.** If `main` moved, merge
  it in or rebase, and wait for green on the result: two PRs that each passed
  against an older `main` are not proof that they pass together.
- The lead reviews every agent's PR; no approving review is required. `gh` is signed
  in as `talosprods`: use it rather than asking him to click. PR bodies go through
  `--body-file <path>`: PowerShell mangles multi-line strings.

## Performance: report it per feature

**Every feature that lands is measured**, not just checked against the 1000-FPS gate:

- run `cargo run --release -- --bench` and read its `SUMMARY:` line;
- append a row to the machine's table in [`BENCHMARKS.md`](BENCHMARKS.md): feature,
  chunks, tris, FPS, CPU per frame (average and p99), commit;
- give the owner **the numbers and the delta with the previous row**.

In small scenes FPS is noisy and climbs as the clocks rise (the warm-up is at least
200 frames and 1 s, `BENCHMARKS.md` ⁷⁵), so compare **CPU per frame** until a feature
makes the scene heavy. For the M3, see "Standing permissions".
