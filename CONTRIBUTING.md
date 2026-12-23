# Contributing to Cubara

Cubara is built with a deliberately professional process (PLAN.md §9): every change
lands through an issue and a reviewed, CI-green PR. This document is the short
version of how that works.

## The one rule behind the rules

**A requirement that isn't enforced by machinery is a wish.**

This project has proof. Every rule wired to something that says *no* — branch
protection, the three required checks, the PR template — has held without
exception. The rule that lived only in prose (REQUIREMENTS.md #3, "features must
not sit loosely side by side") was violated until the renderer had three divergent
copies of itself, because a paragraph has never blocked a merge.

So: when you want a new rule, your first question is *what fails when someone
breaks it?* If the answer is "nothing, but the docs say not to", write a check
instead — a test, a CI job, or a structure that makes the wrong thing impossible
to express. Prose is for explaining the check, not for replacing it.

## Workflow

1. **An issue first.** Features and tasks are tracked as GitHub issues (use the
   *Feature / task* template). Bugs use the *Bug report* template. Larger efforts
   are a tracking issue with linked sub-issues.

   Issues must meet [`docs/ISSUE_STANDARD.md`](docs/ISSUE_STANDARD.md): a reader
   who has never seen this repo should be able to implement it without asking a
   question. Cubara is built largely by AI agents, which cannot ask — faced with
   an ambiguity they guess, and a plausible wrong guess is expensive. **An issue
   missing its Design decisions or Out of scope section is not ready to assign.**
2. **A feature branch.** Never commit to `main` directly; GitHub does not stop you. Branch
   off `main` (`feat/…`, `perf/…`, `fix/…`, `docs/…`, `chore/…`).
3. **A PR.** Open a pull request against `main` using the PR template. Reference the
   issue it closes (`Closes #123`).
4. **Green CI, then merge.** A PR merges only once all **required status checks**
   pass, then squash-merges and deletes the branch.

## Commits & PR titles

[Conventional Commits](https://www.conventionalcommits.org/): `feat:`, `fix:`,
`perf:`, `docs:`, `chore:`, `refactor:`, `test:`, optionally scoped
(`feat(render): …`). The PR title follows the same convention (it becomes the squash
commit).

## Required checks

Every check of a PR is green before it merges (GitHub Actions,
`.github/workflows/ci.yml`):

- `rustfmt` and `architecture rules`
- the whole suite, once, on `ubuntu-latest` (lavapipe), as four jobs:
  - `clippy + build + test (ubuntu-latest)` — Clippy, the build of the whole
    workspace, and the tests of every package but the two below
  - `test, world (ubuntu-latest)` — the `cubara-world` package
  - `test, game (ubuntu-latest)` and `test, game-alone (ubuntu-latest)` — the
    game's own tests; the second runs the few the workflow's `GAME_ALONE`
    names, which need a runner to themselves
- what can differ on another system, in one job each:
  `clippy + build + test (windows-latest)` (DX12/Vulkan backend) and
  `clippy + build + test (macos-latest)` (Metal backend) — Clippy, the build,
  the drawing, the network, the pinned results of the simulation and of the
  generated world, and the game's saves

  The code is the same on all three. A test that draws nothing and touches no
  file and no socket proves nothing new on the second system, so it runs on
  Linux only; the workflow has the numbers behind this. A new test whose result
  can differ per system belongs in a package those two jobs run. A recorded
  result of the generated world (`PINNED`, in `cubara-world`) goes in a test with
  `every_system`, `pinned` or `bit_identical` in its name: those two jobs run
  these, since every player's machine makes the land itself.

  Which tests a job runs is cargo's package selection and a few names;
  `scripts/check-ci-test-parts.sh` holds the workflow's lists to each other.

  After a merge the same jobs build `main` for the cache and run no test: its
  tree is the one the pull request's round tested.

A branch that has no machine to build on can borrow one of GitHub's before there
is a pull request: `.github/workflows/try.yml` runs the cargo commands you name on
it, from `main`'s cache, in about three minutes:

```bash
gh workflow run try.yml --ref <branch> -f cargo='test -p cubara-sim ;; clippy --workspace'
```

It judges nothing. Nothing lands by it, and no speed measured there means anything:
its graphics card is software.

  GitHub often has no Mac to give. Then that job's tests may run on a Mac of our
  own, on exactly the tree that merges, and the PR says so.

Run them locally before pushing:

```bash
cargo fmt --all
cargo clippy --all-targets --all-features
cargo test --all
```

## Verify behaviour automatically

The engine values *observing* a change working, not only that tests pass. But
"observing" means **a check that runs in CI**, not a human looking at a window
once. A screenshot someone eyeballed proves nothing about the next commit.

- **Rendering changes** ship with a golden-image test: render a fixed scene
  headlessly, compare against a committed reference within tolerance, write a diff
  image on failure. Reference images are regenerated deliberately, never silently.
- **Logic** belongs in pure functions with unit tests, outside the GPU path.
  Anything that *can* be tested without a GPU must be.
- **Performance** is a `--bench` run and a `BENCHMARKS.md` row.

Manual driving is for exploration, not for evidence. If the only way to know a
feature works is to launch it and look, the feature is not finished.

### Waiting for a socket is not the same as waiting for a tick

A test that drives the tick loop is deterministic and should spin: ticks are the
project's unit of time and nothing about them depends on a clock. A test that
waits for a **connection to be accepted** is not that, and treating it as though
it were produces a test that fails on a fast machine.

Both sessions working on multiplayer hit this within a day of each other, which
is why it is here rather than in one file's comments. The shape: a helper ticked
a fixed 200 times waiting for a client to appear, completed in microseconds, and
failed — the operating system's accept thread had not been scheduled yet.
**Ticking faster does not make the kernel hurry.**

So: wait for the *condition*, in wall-clock time, with a budget
(`crates/server/tests/handshake.rs` and `crates/server/tests/two_processes.rs`
both do). Rule 1 is not weakened by this — the world still advances one tick at
a time and no game state reads the clock. What is being waited for is the
socket, which was never part of the simulation.

### One scene, one render path

There is exactly **one** function that renders the scene. The window, `--bench`,
and `--screenshot` are thin callers of it, and a CI check enforces that they stay
that way. This is not a style preference: when those paths forked, features landed
in one and were invisible to the others, and `--screenshot` silently stopped
proving anything. Adding a fourth caller is fine; adding a second scene-render
implementation is not.

## Performance discipline

Cubara targets a genuinely fast engine, so **every performance-relevant feature is
measured**, not just checked against the 1000-FPS gate:

- Run `cargo run --release -- --bench [radius]` and read the `SUMMARY:` line.
- Append a row to the machine's table in [`BENCHMARKS.md`](BENCHMARKS.md) (feature,
  chunks, tris, FPS, CPU/frame avg + p99, commit).
- Report the numbers **and the delta vs the previous row**, not just "gate met".

FPS is noisy at small/submit-bound scenes; lean on **CPU/frame** as the comparable
metric until a feature makes the scene genuinely CPU- or GPU-bound. See the notes at
the top of `BENCHMARKS.md`.

## Phases and milestones

Work is cut into three phases with machine-checkable exit gates — see
[`ROADMAP.md`](ROADMAP.md). Each phase is a GitHub milestone, and every issue is
filed under the phase it belongs to; an issue that fits no phase is a sign the
work is not scheduled yet, not a reason to start it. `platform:` labels mark
whether work is cross-platform (one wgpu code path) or specific to a backend.

A phase is finished when `./scripts/check-phase-gate.sh <n>` passes on both
machines — not when the issues happen to be closed.

## Playing it together

```bash
./scripts/play-together.sh          # starts the world, prints how to join
cargo run --release -- --connect <address>
```

The server it starts is **headless** — no window, no GPU (`ARCHITECTURE.md`
Rule 4). Both game windows are clients, including the one on the machine
running the server, which is the arrangement `docs/PHASE2_MULTIPLAYER.md` §3.3
describes and the reason a local player and a remote one are the same thing
here.

Shirts go by player id: first to join is red, second is green. By id rather than
per screen, so both people agree about who is who.

### When the build fails and the code is fine

`ld: tapi error: malformed file` naming a path under
`/Library/Developer/CommandLineTools/SDKs/` means macOS Command Line Tools
updated and left an SDK half-written. **Nothing links** until it is fixed —
not the game, not the crates that never touch graphics — and it looks exactly
like a build error in this repo.

Point one command at the previous SDK to confirm that is what it is:

```bash
SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX26.5.sdk cargo test --all
```

If that works, the repo is fine and the toolchain is not. Fixing it properly
means reinstalling the Command Line Tools, which is a decision for whoever owns
the machine rather than something to do on their behalf.

## Copyright

Cubara is an original project. Do not copy assets, names, code, or branding from
existing games (PLAN.md §1). Mechanics may be inspired; content is our own.
