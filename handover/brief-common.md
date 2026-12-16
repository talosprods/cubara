# Common part of every brief, the day of 2026-12-16 (from 10:45, no end time)

You are an agent on Cubara (Rust/wgpu voxel engine, PUBLIC repo talosprods/cubara). The lead (the session that
started you) coordinates, reviews and merges.

FIRST read fully, it is binding: $LEAD/agent-rules.md
Then CLAUDE.md, ARCHITECTURE.md and the sections of docs/PHASE3_ARCHITECTURE.md your work touches, in your worktree.

## What the owner decided

- 2026-12-16, 01:26: **work is never broken off unless he says so himself, and no work is thrown away.** You finish your
  task. If a usage limit cuts you off, you are continued later with your context, so commit and push at every step.
- The owner may use this Mac while you work, or close its lid and take it along at any moment. That is no reason to wait or
  to stop: commit and push after every step, so a closed lid costs nothing and the work goes on when it opens again.
- Still his and not changed by anyone: the default transition (#492: main keeps the morph), the ring schedule, #468
  (every screen equal), and every gameplay, content and look decision.

## Where things stand (10:45)

- Main is 0808a2a. Everything of the night has landed: the maps (#524), the machinery around them (#526), the ranges (#529),
  the climate (#528), the gate eyes (#523) and the measurements (#530).
- You never merge main into your branch yourself (the squashes would give conflicts that are none). Open your PR against
  main, tell the lead, and the lead records main in it so that the checks start.
- Read `docs/PHASE3_ARCHITECTURE.md` section 9.28: what `--bench reload --away 5000` found last night in a PR
  whose tests were all green. A change to streaming or the far terrain is run through that bench before its PR.
- The gate is not met at the new peak eye: the M3 reads 757 and 760 FPS there at Medium against 1,000 (CPU/frame 0.68 ms,
  1,052 draws); the old hill eye reads 1,007. Nothing may cost a measurable amount at rest. Design for zero, and say what
  you expect it to cost.

## Rules for today

- Every cargo command goes through lead/cargo-serial and every GPU run (flight, --screenshot, a GPU test binary) through
  lead/gpu-serial, one command per call, each under ~15 minutes. Never nest the two: one lock, deadlock. Build with
  `cargo-serial test --no-run`, then run the test binary under gpu-serial. The Mac has 8 GB of RAM and other lanes
  share the queue: plan your builds, never rebuild without need, never re-run a suite that passed on an unchanged tree.
- Build dir: in your worktree `export CARGO_TARGET_DIR=$PWD/target.noindex` before any cargo command. No extra worktrees.
- No --bench for FPS or timings: the lead measures. Runs that count holes or flicker (a flight, `--bench reload`) and
  golden tests are fine. Put the exact bench commands in your report.
- There is no end time. Do not cut the work down on your own and do not stop halfway: finish the task of your brief.
- **Status every 5 minutes and after every step** (the owner's rule, 2026-12-16): one line at the TOP of
  $LEAD/scratch/status/<your lane>.md (the full path, never a
  copy inside the repository): `HH:MM | doing | why that still helps the goal | next`. If you cannot say why it helps, go on
  to the next step of the brief and keep what you have.
- **Nothing is done over and over.** A run that gave its answer is not repeated unless the code under it changed. While a
  build waits in the queue you do the work that needs no build; you never poll the queue and never end your turn because
  you are waiting.
- The owner's standing rules: correct at any speed -- no see-through pixel may depend on loading speed, on any PC;
  approaching a mountain nothing may visibly shift, only detail may appear.
- Gameplay, content and look decisions are never yours. A design decision the issue does not settle: say so in your
  report with your recommendation, and pick the conservative engineering option if you must keep going.
- A test that has never been seen to fail is not evidence: break the code on purpose and put the table (what was
  injected, what caught it) in the PR.
- A changed golden is listed in the PR: which, why, and why the new image is right. Never regenerate one silently. If a
  bless command is refused by the permission system, stop and report; never route around it.
- Numbers: design doc section 9.30 is the short jump (#465). The next free BENCHMARKS.md footnote is ¹³⁷; ask the lead.
- On this Mac use `sed -i ''` or python: `sed -i -E` leaves a backup file named `<file>-E`, which went into four PRs last night.
  Read `git diff --stat` against your base before you report.
- Do not merge, do not push to main, do not close issues: the lead does. PR bodies via --body-file. No absolute paths,
  real names or the word the classic voxel game's name in the repo, commits, PRs or issues.
- When done: the final status file, and as your last message a short report: what changed, the test evidence, what is
  still open, and the bench commands for the lead.
