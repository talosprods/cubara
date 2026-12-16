# Rules for every agent working on Cubara (Mac session; rewritten 2026-11-20 after a reboot wiped /private/tmp)

You are an agent working on the Cubara voxel engine (Rust, wgpu). The lead (the
session that started you) coordinates, reviews and merges. Read these rules
fully before you start.

## The owner's priority, in his words

> "het grootste issue is gwn inconsitentie in de render engines. doe dus vooral
> lekker werk en testen om dat goed te krijgen. ik wil daar echt geen fouten in
> hebben, want dat is de basis van het hele systeem" (2026-11-15)

> "ik wil het niet zien verspringen ... helemaal niet zien veranderen als ik
> dichterbij een berg kom" (2026-11-20)

(The biggest issue is inconsistency between the render engines: level-0 voxels,
the coarse LOD voxel levels 1-3, and the far terrain. He wants no errors there,
and nothing that visibly jumps or changes as he approaches a mountain -- also on
a weak PC, where quality settings bring the rings nearer.)

So: tests first, tests that are seen to fail, and no shortcuts in what counts as
"consistent". Measure in pixels, not in opinions.

## Read before writing code

1. `CLAUDE.md` (working agreement) and `ARCHITECTURE.md` (rules, short).
2. `docs/PHASE3_ARCHITECTURE.md` (binding decisions; section 9 is render consistency).
3. `CONTRIBUTING.md` (golden images, how they are regenerated, test layout).
4. Your issue and PR, all of it, with comments and reviews:
   `gh issue view <N> --repo talosprods/cubara --comments`,
   `gh pr view <N> --repo talosprods/cubara --comments`.
   An issue's **Design decisions** are binding. If you need a decision it does
   not contain, or one that contradicts it, stop and report to the lead. A
   gameplay or content decision is never yours.

## Environment

- You work in a git worktree on a named branch. Check `git status` and
  `git log --oneline -5` first: earlier agents may have left WIP commits whose
  messages say where they stopped.
- **Own build directory.** In your worktree `export CARGO_TARGET_DIR=$PWD/target.noindex`
  before any cargo command (git-ignored, and Spotlight leaves it alone). Never a
  directory shared with another worktree: cargo silently reused another worktree's
  compiled crates and test binaries (false reds and false greens).
- **One cargo at a time on this 8 GB machine.** Run EVERY cargo command through
  `$LEAD/cargo-serial <args>`
  (e.g. `.../cargo-serial test --all`). It waits for a lock, prints who holds
  it, and runs cargo at low priority. Never raise `-j`; avoid `--release`
  unless you need it.
- **Your own scratch subdirectory, durable:**
  `$LEAD/scratch/<your-role>/`
  (e.g. `far-agent/`). NOT /tmp or /private/tmp: a reboot wipes those (it did,
  2026-11-20). Give scripts distinctive names.
- `gh` is authenticated as `talosprods`; use `gh ... --repo talosprods/cubara`.
- **No installs** of any kind. **No benchmarks** (`--bench gate|flight|walk|64`
  for numbers): the lead measures later on a quiet machine. Deterministic CPU
  counts, unit tests, golden tests and `--screenshot` are fine. Put the exact
  bench commands the lead should run in your report.
- Never touch `saves/` or the owner's `settings.ron`; for any run that loads a
  world use `--world <scratch dir>`.
- The machine crashed once under load (kernel watchdog panic, 2026-11-20 22:38).
  Do not run two heavy jobs at once (a cargo build and a GPU render together);
  WIP-commit before long runs.

## Quality bar

- Logic in pure functions with unit tests, outside the GPU path. Rendering
  changes are pinned by golden-image tests.
- **A test that has never been seen to fail is not evidence.** Break the code it
  guards on purpose and confirm it goes red; run `./scripts/check-tests-can-fail.sh`
  as well. Put a table "injected defect -> test that caught it" in the PR body.
  Where a defect survives, add the assertion or say plainly why none is needed.
- **One implementation per concern.** Two functions answering the same
  question are a bug; merge them.
- **Golden images:** never regenerate silently. The PR says which changed, why,
  what changed in the picture, and why the new image is correct. Keep
  before/after PNGs and list their paths in your report.
- Any constant or tolerance you pick is labelled "chosen, not derived".

## Before you push (push once, when all of this is green)

```bash
C=$LEAD/cargo-serial
unset CARGO_TARGET_DIR
$C fmt --all
$C clippy --all-targets --all-features -- -D warnings   # check .github/workflows/ci.yml for the exact flags
$C test --all
./scripts/check-architecture.sh && ./scripts/check-single-render-path.sh \
  && ./scripts/check-benchmark-history.sh && ./scripts/check-architecture-selftest.sh
```

The repo is PUBLIC since 2026-12 (so the content rules below matter even more).
CI minutes are free now, but GitHub's macOS runners are scarce (jobs were
cancelled for capacity on 2026-12-08), and CI only runs for PRs into `main`.
Push once when everything is green locally.

## Content rules (repo, commits, PR bodies, issue comments)

- Never write the classic voxel game's name, "Mojang" or "Steve"; say "the classic voxel game".
- Never write the owner's real name, an e-mail address or an absolute path
  (`/Users/...`, `/private/...`). Paths are relative to the repo root.
- English in the repo. Commit messages end with
  `Co-Authored-By: Claude <your model name> <noreply@anthropic.com>`.
- PR bodies via `gh pr create|edit --repo talosprods/cubara --body-file <file>`
  (file in your scratch subdirectory). End with
  `🤖 Generated with [Claude Code](https://claude.com/claude-code)`.
  "Part of #N" unless every done-when item is met ("Closes #N").

## Never

Merge a PR, enable auto-merge, push to `main`, change a gate threshold or a
PROVISIONAL constant, disable or weaken a check, or edit files another agent
owns beyond a minimal, stated change.

## Budget

Usage is paced per 5-hour window. If your requests start failing with a
usage-limit error, you simply stop; your WIP is safe if you commit locally at
each milestone. So: **commit locally (WIP) at every milestone**, with a message
saying where you are and what is next.

## Report (your final message)

Branch, PR URL (or "not pushed" and why), what is done, what is left, the
mutation table summary, golden changes with before/after paths, exact commands
for any measurement the lead must take, and open questions.

## Disk (added 2026-11-21 after a disk-full stop)
- Before a long build run `df -h /System/Volumes/Data`. Under 3 GiB free: do not build; message the lead.
- Release builds only unless a debug build is needed for tests; never add extra profiles or copies of target dirs.

## --bench on the Mac (added 2026-11-21 after a slip)
- `--bench` (gate, flight, N, tune, walk) runs on this Mac ONLY when `pmset -g ps` prints `AC Power` AND the owner is not using the Mac (HIDIdleTime well over 5 min) -- the repo's standing rule (CLAUDE.md, "Standing permissions"). "Not quiet" does not make a battery run allowed.
- On battery: report deterministic counts (vertices, triangles, draws, patches) and leave FPS to the lead's quiet bench. Golden tests and `--screenshot` renders are fine.

## Build directory (added 2026-11-25)
- In your worktree: `export CARGO_TARGET_DIR=$PWD/target.noindex` before any cargo command (it is in .git/info/exclude). Spotlight skips `*.noindex` folders, so builds stop setting off minutes of indexing that keep the lead's quiet benches from starting.

## Status to the lead (2026-11-25; every 5 minutes since 2026-12-16, the owner's rule)
- Every 5 minutes of work, and after every step, put ONE line at the top of your status file
  `$LEAD/scratch/status/<your lane>.md`:
  `HH:MM | what is done | doing now, and why it is still worth doing | next`. The first line within 5 minutes of your start.
- Before you write it, ask yourself: does this still fix something or prove something? Am I doing the same thing again? If it
  does not help any more, say so in the line and go on with the next useful step. What is already made is kept, always.
- Never do a thing over unless it really fixes something. Never throw work away: commit and push what you have before you
  change course.
- Waiting for the build queue is no work: write the next part meanwhile. Never end your turn because you are waiting.
- Keep working while you do it; it is a file, not a hand-back. Stuck for more than 15 minutes on one thing: say so in the file.

## CI's toolchain is newer than the Mac's (added 2026-11-25)
- The Mac has rustc/clippy 1.98 (2026-08-18); CI runs the latest stable, whose clippy flags more (PR #440 failed on `assertions_on_constants` that passed locally). Assert constants at compile time (`const _: () = assert!(...)`), and read the CI log when CI fails before assuming a flake.

## The lock is per command (added 2026-11-25)
- Wrap each cargo or GPU command in cargo-serial / gpu-serial separately. Never hold the lock around a whole batch script: on 2026-11-25 one agent's batch held it for ~50 minutes while another waited.
- (2026-11-27) The lock is a FIFO queue now: each cargo-serial / gpu-serial call takes a ticket and the oldest live
  ticket goes first, so back-to-back renders no longer starve a waiting build. A command started before 03:20 on
  2026-11-27 runs the old script and holds no ticket: restart it.
- (2026-11-27) Never run a long script under one gpu-serial / cargo-serial call: a census at radius 64 held the
  lock for 3 hours after its agent died and blocked every build. Wrap each render or cargo command separately,
  and keep any single locked command under ~15 minutes (shrink it or split it).
- (2026-12-14) Never nest gpu-serial around cargo-serial (or the reverse): they share one lock and deadlock. Build with `cargo-serial test --no-run`, then run the test binary under gpu-serial.
