# Cubara — Performance History

A per-feature record of `cargo run --release -- --bench` (see [`README.md`](README.md)),
so we can **keep optimizing**: every feature that lands gets a row, and we watch
how FPS and CPU-per-frame move as the scene grows. The M1 gate from
[`PLAN.md`](PLAN.md) (**1000+ FPS** in the benchmark scene) is now just a
trailing tag on each run — the point of this file is the *trend*, not a pass/fail.

**Reading the numbers.** At small scenes the frame is *submit-bound* (dominated
by pipeline/submit overhead, not the GPU), so **FPS is noisy** — repeated runs on
the same build can swing by several thousand. Until scenes get heavy enough to be
CPU- or GPU-bound, **`CPU/frame` is the more reliable signal to optimize against**;
raw FPS becomes meaningful once a feature makes the scene genuinely heavier. Chunk
and triangle counts are recorded per row because they drift as worldgen changes.

## How to record a run

```bash
cargo run --release -- --bench
```

The run ends with a `SUMMARY:` line (FPS, CPU/frame avg + p99, chunks, gate).
Add a row to the history table **for the machine it actually ran on**, with the
milestone/feature and the commit (`git rev-parse --short HEAD`) — the two tables
are different hardware, so a row in the wrong one turns a machine difference into
a phantom regression or speedup (this happened once; see footnote ³⁰). A session
records a row for whichever machine it is on; the other machine's row lands when
the work is next run there.

**Measure on an idle machine, and do not trust a number taken straight after a
build.** On the 8 GB M3 the same binary on the same commit reads **1,540-1,587
FPS cold and 623-861 FPS within a minute of `cargo test --all`** -- a factor of
2.3 on identical geometry, with CPU/frame moving 0.441 -> 0.674 ms alongside it.
That is throttling plus memory pressure, not work; footnote ⁵⁵ has the table.
It matters because `check-phase-gate.sh` runs `--bench 64` immediately after the
test suite, so on this machine the gate's perf line can report a failure the
engine does not have.

**On Windows, `--bench` refuses the efficiency cores itself** (since 2026-12-24).
With the screens off, Windows runs a program without a window on them: the same
binary that worked 4 ms a frame at 03:36 worked 20 ms at 10:50, on an idle laptop
on AC power. For a binary from before that date the screens stay on.

Footnotes carry the detail, and each one is **numbered once** — take the next
unused number rather than the next one in reading order, because two notes under
one number make a row cite someone else's measurement. This file is also the one
a merge is most likely to duplicate rather than combine, so:

```bash
./scripts/check-benchmark-history.sh
```

It is a grep, it runs in CI as part of `architecture rules`, and its header
comment records the merge that made it necessary — this file was briefly two
contradictory copies of itself.

## Performance history

FPS is the sustained pipelined throughput; CPU/frame is the per-frame CPU submit
cost (the stabler metric — see above). All runs are 1920×1080, 2000 measured
frames after a warm-up: 200 frames until 2026-11-09, and since then at least 200
frames **and** at least 1 s, so clocks have settled (⁷⁵). Rows before that date
read CPU/frame high and FPS low by about the amounts in ⁷⁵.

### Windows 11 — i7-12650H / RTX 4060 Laptop GPU (Vulkan)

| Date | Milestone / feature | Chunks | Tris | FPS | CPU/frame avg | CPU/frame p99 | Commit |
|---|---|---|---|---|---|---|---|
| 2026-07-18 | M2 — frustum culling (baseline) | 137 | 22,788 | 8097 | 0.083 ms | 0.350 ms | `0ab6034` |
| 2026-07-18 | M3 — streaming foundation (no scene change) | 137 | 22,788 | ~11,100¹ | 0.077 ms | ~0.29 ms | `7a249d2` |
| 2026-07-19 | M3 — streaming renderer (heavy scene) | 1,349 | 217,550 | ~1,980² | ~0.49 ms | ~1.16 ms | `ae0ebea` |
| 2026-08-13 | Block 1.10 complete — node-tree closeout / phase-gate verification [#38], radius 64³⁰ | 1,585 | 829,608 | ~3,300 | 0.126 ms | ~0.49 ms | `851e639` |
| 2026-08-24 | **Phase 1 exit gate — 12/12 on Windows** [#38], radius 12³¹ | 957 | 367,026 | ~4,888 | **0.088 ms** | ~0.39 ms | `e60e9c2` |
| 2026-08-24 | **Phase 1 exit gate — 12/12 on Windows** [#38], radius 64³¹ | **1,585** | 829,608 | **~3,579** | **0.102 ms** | ~0.38 ms | `e60e9c2` |
| 2026-08-24 | Skirt no longer overlaps a real face [#125], radius 12³² | 957 | **331,510** | ~4,771 | 0.089 ms | ~0.42 ms | `3af8d3b` |
| 2026-08-24 | **Skirt no longer overlaps a real face** [#125], radius 64³² | 1,585 | **758,754** | ~3,665 | 0.112 ms | ~0.45 ms | `3af8d3b` |
| 2026-08-24 | Reversed-Z depth [#129], radius 64³³ | 1,585 | 758,754 | ~3,952 | 0.100 ms | ~0.40 ms | `5277ddf` |
| 2026-08-24 | Texture mip chain [#128], radius 64³⁴ | 1,585 | 758,754 | ~3,990 | 0.100 ms | ~0.38 ms | *(this PR)* |
| 2026-09-10 | Windows caught up to `main` — phase 2 complete, radius 64, band ±2⁴⁴ | 3,138 | 912,964 | ~2,506 | 0.136 ms | ~0.43 ms | `b82e051` |
| 2026-09-11 | Gate re-run after six PRs, radius 64, band ±2⁴⁵ | 3,138 | 912,964 | ~2,774 | 0.124 ms | ~0.385 ms | `9dee4a6` |
| 2026-09-13 | Seven play-test PRs (#240–#246), radius 64, band ±2⁴⁶ | 3,138 | 912,964 | ~2,674 | 0.131 ms | ~0.48 ms | `4002754` |
| 2026-09-13 | **Covered border faces left out** — nodes meshed against their neighbours, radius 64, band ±2⁴⁷ | **1,969** | **674,484** | **~4,160** | **0.102 ms** | ~0.44 ms | *(this PR)* |
| 2026-09-13 | LOD rings tile exactly (octree) — the gaps are drawn now, radius 64, band ±2⁴⁸ | 2,174 | 738,078 | ~3,890 | 0.107 ms | ~0.35 ms | *(this PR)* |
| 2026-09-13 | **No vertical band** — 3D octree, vertical LOD squash 2, radius 64 (orbit)⁴⁹ | 4,377 | 1,015,554 | ~2,950 | 0.125 ms | ~0.41 ms | *(this PR)* |
| 2026-09-13 | **Visibility culling** — only what a line of sight can reach is generated, meshed and drawn; eye at y=40⁵⁰ | 1,555 | 615,408 | ~7,310 | 0.069 ms | — | *(this PR)* |
| 2026-09-13 | **Caves near the surface at every level of detail**; coarse cells take the majority of their blocks; visibility in sub-blocks, off-thread; radius 64 (orbit)⁵¹ | 2,219 | 901,932 (480,547 drawn) | ~3,920 | 0.125 ms | ~0.41 ms | *(this PR)* |
| 2026-09-13 | **Faces turned away from the camera left out** — meshes grouped by direction, radius 64 (orbit)⁵² | 4,377 | 1,015,554 (573,298 drawn) | ~3,592 | 0.168 ms | ~0.48 ms | *(this PR)* |
| 2026-09-13 | **Mountains** — ridged ranges up to ~y 240, radius 64 (orbit)⁵³ | 4,506 | 1,110,830 (592,540 drawn) | ~3,451 | 0.169 ms | ~0.43 ms | *(this PR)* |
| 2026-09-27 | `main` after wgpu 30, creative mode, New World, F1 and F3a/b, radius 64 (orbit)⁶⁴ | 2,219 | 901,932 (595,323 drawn) | ~3,146 | 0.264 ms | 0.734 ms | `da21d01` |
| 2026-09-27 | **Gate eye: ground** (y = 40), full view distance⁶⁴ | 1,940 | 819,928 | ~5,084 | 0.156 ms | 0.540 ms | `da21d01` |
| 2026-09-27 | **Gate eye: hill** (y = 300), full view distance⁶⁴ | 869 | 436,690 | ~4,520 | 0.180 ms | 0.732 ms | `da21d01` |
| 2026-09-27 | **Gate eye: flight** (y = 3,000) — nothing in view yet⁶⁴ | 0 | 0 | -- | -- | -- | `da21d01` |
| 2026-09-27 | **Gate eye: ground + far terrain (High, 262 km)** — F3c⁶⁶ | 1,940 | 819,928 voxel + 720,819 far drawn | ~3,620 | 0.199 ms | 0.550 ms | `41bdab0` |
| 2026-09-27 | **Gate eye: hill + far terrain (High)**⁶⁶ | 869 | 436,690 voxel + 727,521 far drawn | ~3,669 | 0.194 ms | 0.573 ms | `41bdab0` |
| 2026-09-27 | **Gate eye: flight + far terrain (High)** — sees something now⁶⁶ | 0 | 547,649 far drawn | ~4,089 | 0.171 ms | 0.528 ms | `41bdab0` |
| 2026-09-27 | **No indirect-call validation in release** — wgpu 30's default, 17% of CPU/frame; radius 64 (orbit)⁶⁸ | 2,219 | 901,932 (595,323 drawn) | ~3,245 | **0.213 ms** | 0.686 ms | *(this PR)* |
| 2026-09-27 | No indirect-call validation in release — gate eye: ground + far terrain (High)⁶⁸ | 1,940 | 819,928 voxel + 720,819 far drawn | ~3,672 | **0.179 ms** | 0.445 ms | *(this PR)* |
| 2026-09-27 | No indirect-call validation in release — gate eye: hill + far terrain (High)⁶⁸ | 869 | 436,690 voxel + 727,521 far drawn | ~3,792 | **0.177 ms** | 0.454 ms | *(this PR)* |
| 2026-09-27 | No indirect-call validation in release — gate eye: flight + far terrain (High)⁶⁸ | 0 | 547,649 far drawn | ~4,569 | 0.154 ms | 0.453 ms | *(this PR)* |
| 2026-09-27 | *Experiment, not the gate's setting:* gate eye ground, **2,000** warm-up frames instead of 200⁶⁹ | 1,940 | 819,928 voxel + far | ~4,136 | 0.109 ms | 0.359 ms | `b533a70` |
| 2026-09-27 | *Experiment:* gate eye hill, 2,000 warm-up frames⁶⁹ | 869 | 436,690 voxel + far | ~4,324 | 0.096 ms | 0.305 ms | `b533a70` |
| 2026-09-27 | *Experiment:* gate eye flight, 2,000 warm-up frames⁶⁹ | 0 | far only | ~5,439 | 0.084 ms | 0.371 ms | `b533a70` |
| 2026-09-27 | *Experiment:* radius 64 (orbit), 2,000 warm-up frames⁶⁹ | 2,219 | 901,932 (595,323 drawn) | ~3,641 | 0.141 ms | 0.402 ms | `b533a70` |
| 2026-11-09 | `main` before the change: gate eye ground + far terrain (High), 200 warm-up frames⁷⁵ | 1,940 | 819,928 voxel + far | ~3,443 | 0.189 ms | 0.555 ms | `b8a8550` |
| 2026-11-09 | `main` before: gate eye hill + far terrain (High)⁷⁵ | 869 | 436,690 voxel + far | ~3,426 | 0.187 ms | 0.537 ms | `b8a8550` |
| 2026-11-09 | `main` before: gate eye flight + far terrain (High)⁷⁵ | 0 | far only | ~4,892 | 0.143 ms | 0.444 ms | `b8a8550` |
| 2026-11-09 | **The warm-up waits for steady clocks** (at least 200 frames and 1 s) — gate eye ground (High)⁷⁵ | 1,940 | 819,928 voxel + far | **~3,650** | **0.104 ms** | 0.253 ms | *(this PR)* |
| 2026-11-09 | The warm-up waits for steady clocks — gate eye hill (High)⁷⁵ | 869 | 436,690 voxel + far | **~3,617** | **0.088 ms** | 0.230 ms | *(this PR)* |
| 2026-11-09 | The warm-up waits for steady clocks — gate eye flight (High)⁷⁵ | 0 | far only | **~5,427** | **0.067 ms** | 0.191 ms | *(this PR)* |
| 2026-11-09 | **Haze replaces the edge fog (F5)** — gate eye ground (High)⁷⁶ | 1,940 | 819,928 voxel + far | ~3,478 | within noise | within noise | *(this PR)* |
| 2026-11-09 | Haze (F5) — gate eye hill (High)⁷⁶ | 869 | 436,690 voxel + far | ~3,601 | within noise | within noise | *(this PR)* |
| 2026-11-09 | Haze (F5) — gate eye flight (High)⁷⁶ | 0 | far only | ~5,389 | within noise | within noise | *(this PR)* |
| 2026-11-15 | `main` before: **cave eye** (16.5, −24.4, 16.5), far terrain Off⁹¹ | 10 of 28 | 4,409 voxel | ~13,426 | 0.073 ms | 0.165 ms | `4cd962d` |
| 2026-11-15 | `main` before: cave eye, far terrain High — all of it drawn, none of it seen⁹¹ | 10 of 28 | 4,409 voxel + 716,736 far drawn | ~5,228 | 0.150 ms | 0.481 ms | `4cd962d` |
| 2026-11-15 | `main` before: eye in solid rock (8, −40, 8), far terrain High⁹¹ | 1 of 9 | 78 voxel + 718,771 far drawn | ~5,332 | 0.162 ms | 0.416 ms | `4cd962d` |
| 2026-11-15 | `main` before: gate eye ground (8, 40, 8), far terrain High, `--bench 64 --eye`⁹¹ | 464 of 1,568 | 213,381 voxel + 720,819 far drawn | ~3,241 | 0.197 ms | 0.489 ms | `4cd962d` |
| 2026-11-15 | **Underground the far terrain is not drawn (#424)** — cave eye, far terrain High⁹¹ | 10 of 28 | 4,409 voxel + **0** far drawn | **~13,347** | 0.047 ms | 0.146 ms | *(this PR)* |
| 2026-11-15 | Underground the far terrain is not drawn — cave eye, far terrain Off⁹¹ | 10 of 28 | 4,409 voxel | ~12,760 | 0.053 ms | 0.205 ms | *(this PR)* |
| 2026-11-15 | Underground the far terrain is not drawn — eye in solid rock, far terrain High⁹¹ | 1 of 9 | 78 voxel + **0** far drawn | **~29,145** | 0.034 ms | 0.125 ms | *(this PR)* |
| 2026-11-15 | Underground the far terrain is not drawn — gate eye ground, far terrain High: unchanged⁹¹ | 464 of 1,568 | 213,381 voxel + 720,819 far drawn | ~3,249 | 0.108 ms | 0.279 ms | *(this PR)* |
| 2026-12-08 | **Gate eye: ground** at #481 (#477: no per-frame work that draws nothing), `--bench gate`, 2 runs alternating with main `45b50d0` (main: 3,091 / 3,046 FPS, GPU 0.269 / 0.280 ms)¹¹⁷ | 452 of 1,509 | 295,165 drawn | 2,999 / 3,041 (−1.6%) | 0.192 / 0.171 ms | 0.324 / 0.292 ms | *(this PR)* |
| 2026-12-08 | Gate eye: hill at #481, the same runs (main: 3,018 / 3,016 FPS, GPU 0.280 / 0.281 ms)¹¹⁷ | 223 of 790 | 215,183 drawn | 3,044 / 2,780 (run 2 disturbed¹¹⁷) | 0.189 / 0.216 ms | 0.343 / 0.490 ms | *(this PR)* |
| 2026-12-08 | Gate eye: flight at #481, the same runs; 0 draws (main: 6,690 / 6,634 FPS, GPU 0.124 / 0.124 ms)¹¹⁷ | 0 | far only | 6,588 / 6,196 (run 2 disturbed¹¹⁷) | 0.107 / 0.117 ms | 0.212 / 0.274 ms | *(this PR)* |
| 2026-12-08 | **Gate eye: ground** at #500 (#491: the edge fog follows the drawn land), `--bench gate`, 2 runs alternating with main `45b50d0` (main: 3,091 / 3,046 FPS, GPU 0.269 / 0.280 ms)¹¹⁸ | 452 of 1,509 | 295,165 drawn | 2,922 / 3,031 (−2.9%) | 0.179 / 0.183 ms | 0.325 / 0.303 ms | *(this PR)* |
| 2026-12-08 | Gate eye: hill at #500, the same runs (main: 3,018 / 3,016 FPS, GPU 0.280 / 0.281 ms)¹¹⁸ | 223 of 790 | 215,183 drawn | 3,045 / 3,025 (+0.6%) | 0.188 / 0.167 ms | 0.349 / 0.330 ms | *(this PR)* |
| 2026-12-08 | Gate eye: flight at #500, the same runs; 0 draws (main: 6,690 / 6,634 FPS, GPU 0.124 / 0.124 ms)¹¹⁸ | 0 | far only | 6,604 / 6,553 (−1.2%) | 0.116 / 0.110 ms | 0.245 / 0.216 ms | *(this PR)* |
| 2026-12-08 | **Cold start** at #500, `--bench walk --world <fresh>`, 2 fresh worlds: far terrain drawn to the horizon after 8.99 / 9.09 s, everything loaded and the fog at rest after 12.85 / 12.98 s¹¹⁸ | -- | -- | -- | -- | -- | *(this PR)* |
| 2026-12-08 | #388's windowed walk (`--bench walk --window`, 60 s from process start) at main `3185739`: seven configurations, 3 runs each, round-robin with a fresh world per run. Fullscreen is 2560x1440 at 120 Hz, windowed is the default 800x600. Verdicts: (a) tune child and (c) rebuild at 30 s refuted, (b) Fifo refuted in fullscreen and **confirmed windowed**. AC power, 100%¹¹⁹ | -- | -- | -- | -- | -- | `3185739` |
| 2026-12-08 | #501's levers for the windowed Fifo that #388 confirmed (`--bench walk --window`, 60 s, 3 runs per configuration). No lever is confirmed for frame latency 1, FifoRelaxed or a 1920x1080 window. **DX12 is confirmed better windowed** (median 2 gaps over 33.3 ms per run against Vulkan's 6) **and worse fullscreen** (median 12 over 25.0 ms against 1). No default changed. AC power, 100%¹²⁰ | -- | -- | -- | -- | -- | `4c2a80d` |
| 2026-12-08 | #501: where windowed Fifo's missed refreshes go, measured with #504's split (`--bench walk --window --present fifo`, 3 runs per configuration). **About 85% of the gaps over 25 ms in a Vulkan window came after a frame whose own work was under one 8.3 ms interval**, so the time was in acquire or present. That holds for 100% of fullscreen gaps on both backends. AC power, 100%¹²¹ | -- | -- | -- | -- | -- | `49ae839` |
| 2026-12-08 | #501: Mailbox paced to the refresh on the CPU (`--pace`, #505) against the default game's Fifo, Vulkan, 3 runs per configuration. **Windowed, over 25 ms falls from 70 / 62 / 54 to 19 / 30 / 11 per run (confirmed better).** Fullscreen counts are equal, and after 10 s p99.9 is 8.9-9.6 ms against Fifo's 16.7-22.4. No default changed. AC power, 100%¹²² | -- | -- | -- | -- | -- | `14150d4` |
| 2026-12-08 | **Gate eye: ground** at #506 (#392: a changed tree list written in one copy), `--bench gate`, 3 runs alternating with main `cef14d7` (main: 3,021 / 3,060 / 3,032 FPS, CPU 0.193 / 0.201 / 0.201 ms, GPU 0.276 / 0.274 / 0.276 ms); trees 5.49 / 5.55 / 6.03 µs a frame¹²³ | 452 of 1,509 | 295,165 drawn | 3,021 / 3,030 / 3,008 (−0.4%) | 0.184 / 0.182 / 0.196 ms | 0.410 / 0.283 / 0.346 ms | *(this PR)* |
| 2026-12-08 | Gate eye: hill at #506, the same runs (main: 3,067 / 3,033 / 2,994 FPS, CPU 0.171 / 0.168 / 0.167 ms, GPU 0.273 / 0.278 / 0.284 ms); trees 5.85 / 6.32 / 6.18 µs a frame¹²³ | 223 of 790 | 215,183 drawn | 3,040 / 3,065 / 3,049 (+0.5%) | 0.181 / 0.183 / 0.187 ms | 0.347 / 0.348 / 0.361 ms | *(this PR)* |
| 2026-12-08 | Gate eye: flight at #506, the same runs; 0 draws (main: 6,498 / 6,700 / 6,679 FPS, CPU 0.109 / 0.113 / 0.103 ms)¹²³ | 0 | far only | 6,638 / 6,500 / 6,661 (−0.6%) | 0.111 / 0.129 / 0.112 ms | 0.213 / 0.276 / 0.197 ms | *(this PR)* |
| 2026-12-08 | **Gate eye: ground** at #484 (#423: late voxel nodes stand on their envelope, the cover pass), `--bench gate`, 3 runs alternating with main `cef14d7` (main: 3,021 / 3,060 / 3,032 FPS, GPU 0.276 / 0.274 / 0.276 ms; this PR's GPU 0.280 / 0.282 / 0.284 ms, +2.2%)¹²⁴ | 452 of 1,509 | 295,165 drawn | 2,974 / 2,962 / 2,965 (−2.2%) | 0.218 / 0.193 / 0.203 ms | 0.415 / 0.356 / 0.349 ms | *(this PR)* |
| 2026-12-08 | Gate eye: hill at #484, the same runs (main: 3,067 / 3,033 / 2,994 FPS, GPU 0.273 / 0.278 / 0.284 ms; this PR's GPU 0.284 / 0.287 / 0.282 ms)¹²⁴ | 223 of 790 | 215,183 drawn | 2,976 / 2,925 / 3,000 (−1.9%) | 0.195 / 0.176 / 0.207 ms | 0.356 / 0.339 / 0.360 ms | *(this PR)* |
| 2026-12-08 | Gate eye: flight at #484, the same runs; 0 draws (main: 6,498 / 6,700 / 6,679 FPS)¹²⁴ | 0 | far only | 6,611 / 6,594 / 6,644 (−1.0%) | 0.104 / 0.108 / 0.114 ms | 0.224 / 0.250 / 0.245 ms | *(this PR)* |
| 2026-12-08 | `--bench 64` at #484, 2 runs alternating with main (main: 1,479 / 1,507 FPS, CPU 0.096 / 0.091 ms, GPU 0.615 / 0.615 ms; this PR's GPU 0.627 / 0.632 ms, +2.4%)¹²⁴ | 1,695 | 989,450 drawn | 1,447 / 1,445 (−3.1%) | 0.102 / 0.107 ms | 0.255 / 0.234 ms | *(this PR)* |
| 2026-12-08 | **Slow machine** (×10) at #484, `a_slow_machine_shows_no_land_drawn_before_as_nothing`, 1 run each: FLICKER 68 frames, worst 2 px (main: 293 frames, worst 13 px)¹²⁴ | -- | -- | -- | -- | -- | *(this PR)* |
| 2026-12-08 | **Gate eye: ground** at #507 (#340: water exists -- sea level 20, flooded and sealed caves, not solid; nothing draws it yet), `--bench gate`, 2 runs alternating with main `cef14d7` (main: 3,021 / 3,060 / 3,032 FPS, CPU 0.193 / 0.201 / 0.201 ms, GPU 0.276 / 0.274 / 0.276 ms)¹²⁵ | 449 of 1,497 | 296,219 drawn | 3,022 / 3,023 (−0.3%) | 0.189 / 0.184 ms | 0.355 / 0.327 ms | *(this PR)* |
| 2026-12-08 | Gate eye: hill at #507, the same runs (main: 3,067 / 3,033 / 2,994 FPS, CPU 0.171 / 0.168 / 0.167 ms)¹²⁵ | 221 of 779 | 214,730 drawn | 3,019 / 3,117 (+1.2%) | 0.187 / 0.181 ms | 0.338 / 0.314 ms | *(this PR)* |
| 2026-12-08 | Gate eye: flight at #507, the same runs; 0 draws (main: 6,498 / 6,700 / 6,679 FPS)¹²⁵ | 0 | far only | 6,754 / 6,810 (+1.5%) | 0.121 / 0.103 ms | 0.250 / 0.159 ms | *(this PR)* |
| 2026-12-08 | **Generation** at #507: `radius_64_smoke` scan 4.20 / 4.02 s (main 3.46 / 3.57 s, +17%); cold start (`--bench walk`, no `--world`) far terrain drawn after 11.37 / 11.30 s (main 10.31 / 10.37 s, +9.5%), everything loaded after 14.59 / 14.53 s (main 13.34 / 13.41 s, +9.0%); low flight swap lag p90 226 / 225 ms (main 190 / 189 ms)¹²⁵ | -- | -- | -- | -- | -- | *(this PR)* |
| 2026-12-21 | **Gate eye: valley** on the game's new land (#537, #538, #540), `--bench gate`, 2 runs, GPU 0.175 / 0.175 ms; no delta, the eye looks at other land than any row before¹³⁸ | 328 of 1300 | 174,673 drawn | 4,540 / 4,800 | 0.148 / 0.140 ms | 0.314 / 0.239 ms | `22ae428` |
| 2026-12-21 | **Gate eye: pass** on the game's new land (#537, #538, #540), `--bench gate`, 2 runs, GPU 0.225 / 0.223 ms; no delta, the eye looks at other land than any row before¹³⁸ | 429 of 1267 | 238,376 drawn | 3,732 / 3,985 | 0.142 / 0.144 ms | 0.300 / 0.266 ms | `22ae428` |
| 2026-12-21 | **Gate eye: peak** on the game's new land (#537, #538, #540), `--bench gate`, 2 runs, GPU 0.256 / 0.255 ms; no delta, the eye looks at other land than any row before¹³⁸ | 446 of 1536 | 241,641 drawn | 3,293 / 3,531 | 0.148 / 0.133 ms | 0.341 / 0.237 ms | `22ae428` |
| 2026-12-21 | **Gate eye: flight** on the game's new land (#537, #538, #540), `--bench gate`, 2 runs, GPU 0.092 / 0.092 ms; no delta, the eye looks at other land than any row before¹³⁸ | 0 | far only | 7,936 / 8,410 | 0.096 / 0.095 ms | 0.245 / 0.193 ms | `22ae428` |
| 2026-12-21 | `--bench 64` on the new land, 2 runs, GPU 0.655 / 0.651 ms (2026-12-08 on the old land: 1,447 / 1,445 FPS, GPU 0.627 / 0.632 ms)¹³⁸ | 1,713 | 1,099,393 drawn | 1,430 / 1,433 (−1.0%) | 0.090 / 0.095 ms | 0.158 / 0.183 ms | `22ae428` |
| 2026-12-21 | **Cold start** on the new land (`--bench walk`, no `--world`), 2 runs: far terrain drawn after 5.16 / 5.18 s (at #507, on the old land: 11.37 / 11.30 s), everything loaded after 7.76 / 7.85 s (14.59 / 14.53 s); walk p99 5.5 / 6.2 ms, 3 and 1 frames over 16.7 ms¹³⁸ | -- | -- | -- | -- | -- | `22ae428` |
| 2026-12-23 | **Gate eye: valley** with the canyons (#348, PR 4c), `--bench gate`, 2 runs, GPU 0.175 / 0.176 ms (main `aaef30c` in turn: 4,848 / 4,868 FPS, GPU 0.175 / 0.174, CPU 0.141 / 0.150)¹⁴⁰ | 328 of 1300 | as main | 4,822 / 4,810 (−0.9%) | 0.151 / 0.145 ms | 0.241 / 0.261 ms | `53ceb2c` |
| 2026-12-23 | **Gate eye: pass** with the canyons (#348, PR 4c), `--bench gate`, 2 runs, GPU 0.223 / 0.218 ms (main `aaef30c` in turn: 3,997 / 4,027 FPS, GPU 0.217 / 0.216, CPU 0.131 / 0.137)¹⁴⁰ | 429 of 1267 | as main | 3,853 / 4,011 (−2.0%) | 0.134 / 0.144 ms | 0.253 / 0.237 ms | `53ceb2c` |
| 2026-12-23 | **Gate eye: peak** with the canyons (#348, PR 4c), `--bench gate`, 2 runs, GPU 0.245 / 0.257 ms (main `aaef30c` in turn: 3,551 / 3,585 FPS, GPU 0.250 / 0.244, CPU 0.138 / 0.150)¹⁴⁰ | 446 of 1536 | as main | 3,552 / 3,499 (−1.2%) | 0.141 / 0.132 ms | 0.259 / 0.191 ms | `53ceb2c` |
| 2026-12-23 | **Gate eye: flight** with the canyons (#348, PR 4c), `--bench gate`, 2 runs, GPU 0.090 / 0.090 ms (main `aaef30c` in turn: 8,540 / 8,489 FPS, GPU 0.088 / 0.089, CPU 0.091 / 0.079)¹⁴⁰ | 0 | far only | 8,467 / 8,389 (−1.0%) | 0.095 / 0.092 ms | 0.192 / 0.181 ms | `53ceb2c` |
| 2026-12-23 | **Gate eye: valley** with one colour for sky and haze (#368), no hour, `--bench gate`, 2 runs, GPU 0.183 / 0.183 ms (the light before it, `db99b0d`, in turn: 4,761 / 4,788 FPS, GPU 0.175 / 0.176, CPU 0.151 / 0.163)¹⁴¹ | 328 of 1300 | as main | 4,609 / 4,618 (−3.4%) | 0.175 / 0.169 ms | 0.346 / 0.330 ms | `768e9ae` |
| 2026-12-23 | **Gate eye: pass** with one colour for sky and haze (#368), no hour, `--bench gate`, 2 runs, GPU 0.230 / 0.229 ms (the light before it, `db99b0d`, in turn: 3,923 / 3,821 FPS, GPU 0.217 / 0.222, CPU 0.152 / 0.144)¹⁴¹ | 429 of 1267 | as main | 3,690 / 3,763 (−3.8%) | 0.125 / 0.142 ms | 0.192 / 0.275 ms | `768e9ae` |
| 2026-12-23 | **Gate eye: peak** with one colour for sky and haze (#368), no hour, `--bench gate`, 2 runs, GPU 0.258 / 0.259 ms (the light before it, `db99b0d`, in turn: 3,339 / 3,506 FPS, GPU 0.258 / 0.251, CPU 0.156 / 0.153)¹⁴¹ | 446 of 1536 | as main | 3,265 / 3,352 (−3.3%) | 0.138 / 0.139 ms | 0.280 / 0.268 ms | `768e9ae` |
| 2026-12-23 | **Gate eye: flight** with one colour for sky and haze (#368), no hour, `--bench gate`, 2 runs, GPU 0.090 / 0.090 ms (the light before it, `db99b0d`, in turn: 8,331 / 8,305 FPS, GPU 0.090 / 0.090, CPU 0.096 / 0.091)¹⁴¹ | 0 | far only | 8,282 / 8,367 (+0.1%) | 0.095 / 0.101 ms | 0.221 / 0.235 ms | `768e9ae` |
| 2026-12-24 | **Gate eye: valley** with the canyon's bound from a pyramid (#348), `--bench gate`, 2 runs, GPU 0.183 / 0.183 ms (main `6f9054c` in turn: 4,612 / 4,642 FPS, GPU 0.183 / 0.183, CPU 0.149 / 0.157)¹⁴² | 328 of 1300 | as main | 4,628 / 4,642 (+0.2%) | 0.151 / 0.144 ms | 0.236 / 0.260 ms | `d628774` |
| 2026-12-24 | **Gate eye: pass** with the canyon's bound from a pyramid (#348), `--bench gate`, 2 runs, GPU 0.225 / 0.226 ms (main `6f9054c` in turn: 3,841 / 3,794 FPS, GPU 0.225 / 0.229, CPU 0.149 / 0.139)¹⁴² | 429 of 1267 | as main | 3,849 / 3,848 (+0.8%) | 0.137 / 0.131 ms | 0.259 / 0.245 ms | `d628774` |
| 2026-12-24 | **Gate eye: peak** with the canyon's bound from a pyramid (#348), `--bench gate`, 2 runs, GPU 0.256 / 0.264 ms (main `6f9054c` in turn: 3,314 / 3,382 FPS, GPU 0.271 / 0.258, CPU 0.129 / 0.132)¹⁴² | 446 of 1536 | as main | 3,404 / 3,386 (+1.4%) | 0.155 / 0.129 ms | 0.305 / 0.202 ms | `d628774` |
| 2026-12-24 | **Gate eye: flight** with the canyon's bound from a pyramid (#348), `--bench gate`, 2 runs, GPU 0.090 / 0.090 ms (main `6f9054c` in turn: 8,422 / 8,417 FPS, GPU 0.090 / 0.090, CPU 0.096 / 0.086)¹⁴² | 0 | far only | 8,369 / 8,528 (+0.3%) | 0.090 / 0.091 ms | 0.175 / 0.155 ms | `d628774` |
| 2026-12-24 | **Gate eye: valley** without the long frames of far patches that stand in (#589), `--bench gate`, 2 runs, GPU 0.183 / 0.183 ms (before it, `60ec5d7`, in turn: 4,647 / 4,645 FPS, GPU 0.183 / 0.183, CPU 0.164 / 0.150)¹⁴⁴ | 328 of 1300 | as main | 4,676 / 4,660 (+0.5%) | 0.173 / 0.144 ms | 0.315 / 0.206 ms | `8660a8e` |
| 2026-12-24 | **Gate eye: pass** without the long frames of far patches that stand in (#589), `--bench gate`, 2 runs, GPU 0.230 / 0.227 ms (before it, `60ec5d7`, in turn: 3,827 / 3,844 FPS, GPU 0.229 / 0.228, CPU 0.139 / 0.135)¹⁴⁴ | 429 of 1267 | as main | 3,803 / 3,864 (0.0%) | 0.128 / 0.139 ms | 0.220 / 0.236 ms | `8660a8e` |
| 2026-12-24 | **Gate eye: peak** without the long frames of far patches that stand in (#589), `--bench gate`, 2 runs, GPU 0.261 / 0.255 ms (before it, `60ec5d7`, in turn: 3,379 / 3,389 FPS, GPU 0.260 / 0.262, CPU 0.145 / 0.130)¹⁴⁴ | 446 of 1536 | as main | 3,395 / 3,458 (+1.3%) | 0.151 / 0.135 ms | 0.284 / 0.233 ms | `8660a8e` |
| 2026-12-24 | **Gate eye: flight** without the long frames of far patches that stand in (#589), `--bench gate`, 2 runs, GPU 0.090 / 0.090 ms (before it, `60ec5d7`, in turn: 8,424 / 8,419 FPS, GPU 0.090 / 0.090, CPU 0.094 / 0.081)¹⁴⁴ | 0 | far only | 8,386 / 8,522 (+0.4%) | 0.083 / 0.091 ms | 0.132 / 0.176 ms | `8660a8e` |

### macOS — Apple M3, 8 GB (integrated GPU, Metal)

| Date | Milestone / feature | Chunks | Tris | FPS | CPU/frame avg | CPU/frame p99 | Commit |
|---|---|---|---|---|---|---|---|
| 2026-07-18 | M2 — frustum culling (baseline) | 137 | 22,788 | 9242 | 0.070 ms | 0.246 ms | `c6921e9` |
| 2026-07-19 | M3 — streaming renderer (heavy scene) | 1,349 | 217,550 | ~2,860³ | 0.317 ms | 0.599 ms | `8b5467e` |
| 2026-07-19 | **M3.5 — chunk arena + `multi_draw_indirect`** [#27] | 1,349 | 217,550 | ~3,330³ | **0.199 ms** | 0.535 ms | `41e38f5` |
| 2026-07-19 | M4 — ambient occlusion [#45] | 1,349 | 361,326 | ~1,900⁴ | 0.363 ms | ~0.78 ms | `4086db1` |
| 2026-07-19 | **M4 — distance LOD streaming** [#39] | 1,182 | 46,920 | ~8,500⁵ | 0.083 ms | 0.23 ms | `4229513` |
| 2026-07-20 | M4 — LOD retuned: 12-chunk full-res core, radius 28⁶ | 6,561 | 538,846 | ~1,450 | 0.49 ms | ~1.0 ms | `0f65a49` |
| 2026-07-21 | Rule 2 — world state owned, not global⁷ | 1,349 | 361,326 | ~1,780 | 0.388 ms | ~1.0 ms | `refactor/world-owned-state` |
| 2026-07-21 | Rule 5 — one scene-render path⁸ | 1,349 | 361,326 | ~1,875 | 0.372 ms | ~0.87 ms | `refactor/single-scene-render-path` |
| 2026-07-21 | **Rule 3 — renderer renders only; all rules green**⁹ | 1,349 | 361,326 | ~1,920 | **0.361 ms** | ~0.90 ms | `refactor/renderer-renders-only` |
| 2026-07-22 | Deterministic draw order (BTreeMap) [#81]¹⁰ | 1,349 | 361,326 | ~1,865 | 0.364 ms | ~0.92 ms | `fix/deterministic-draw-order` |
| 2026-08-10 | **Radius-64 baseline — the phase 1 gate, first measured** [#89]¹¹ | 25,131 | 762,516 | ~996¹¹ | 0.715 ms | ~1.14 ms | `49146ef` |
| 2026-08-10 | `BlockId` + per-chunk palette compression [#46]¹² | 25,131 | 762,516 | ~991 | 0.720 ms | ~1.23 ms | `174a2ce` |
| 2026-08-10 | Packed vertex + texture array [#43], radius 12 — `first_instance` mechanism, superseded¹³ | 1,349 | 361,326 | ~2,050 | 0.328 ms | ~0.96 ms | *(superseded, not merged)* |
| 2026-08-10 | Packed vertex + texture array [#43], radius 64 — `first_instance` mechanism, superseded¹³ | 25,131 | 762,516 | ~728 | 1.317 ms | ~1.49 ms | *(superseded, not merged)* |
| 2026-08-11 | **Packed vertex + texture array, node_index-in-vertex (final)** [#43], radius 12¹⁴ | 1,349 | 361,326 | ~2,460 | **0.273 ms** | ~0.57 ms | `218eb41` |
| 2026-08-11 | **Packed vertex + texture array, node_index-in-vertex (final)** [#43], radius 64¹⁴ | 25,131 | 762,516 | ~1,016 | **0.697 ms** | ~1.05 ms | `218eb41` |
| 2026-08-11 | Per-face material appearance [#44], radius 12¹⁵ | 1,349 | 361,326 | ~2,452 | 0.275 ms | ~0.56 ms | `a13200d` |
| 2026-08-11 | Per-face material appearance [#44], radius 64¹⁵ | 25,131 | 762,516 | ~1,016 | 0.707 ms | ~1.31 ms | `a13200d` |
| 2026-08-11 | **The three phase-1 materials + textures, depth-layered terrain** [#55], radius 12¹⁶ | 1,349 | 439,816 | ~2,012 | 0.329 ms | ~0.81 ms | `9174d84` |
| 2026-08-11 | **The three phase-1 materials + textures, depth-layered terrain** [#55], radius 64¹⁶ | 25,131 | 899,840 | ~877 | 0.821 ms | ~2.06 ms | `9174d84` |
| 2026-08-11 | **Seeded noise terrain with caves** [#48], radius 12¹⁷ | 1,282 | 424,352 | ~2,224 | 0.302 ms | ~0.72 ms | `c67086c` |
| 2026-08-11 | **Seeded noise terrain with caves** [#48], radius 64¹⁷ | 26,789 | 890,774 | ~891 | 0.780 ms | ~1.51 ms | `c67086c` |
| 2026-08-11 | Fixed-timestep tick loop + world RNG [#57], radius 12¹⁸ | 1,282 | 424,352 | ~2,014 | 0.313 ms | ~1.54 ms | `1283002` |
| 2026-08-11 | Fixed-timestep tick loop + world RNG [#57], radius 64¹⁸ | 26,789 | 890,774 | ~903 | 0.783 ms | ~1.61 ms | `1283002` |
| 2026-08-11 | Player AABB collision, gravity and walking [#53], radius 12¹⁹ | 1,282 | 424,352 | ~2,221 | 0.301 ms | ~0.71 ms | `3ba4c2d` |
| 2026-08-11 | Player AABB collision, gravity and walking [#53], radius 64¹⁹ | 26,789 | 890,774 | ~898 | 0.785 ms | ~1.43 ms | `3ba4c2d` |
| 2026-08-11 | Selected-block outline [#52], radius 12²⁰ | 1,282 | 424,352 | ~2,194 | 0.304 ms | ~0.81 ms | `1d16c5d` |
| 2026-08-11 | Selected-block outline [#52], radius 64²⁰ | 26,789 | 890,774 | ~905 | 0.774 ms | ~1.55 ms | `1d16c5d` |
| 2026-08-11 | Determinism harness [#90], radius 12²¹ | 1,282 | 424,352 | ~2,173 | 0.307 ms | ~0.96 ms | `71d739d` |
| 2026-08-11 | Determinism harness [#90], radius 64²¹ | 26,789 | 890,774 | ~903 | 0.771 ms | ~1.82 ms | `71d739d` |
| 2026-08-11 | Save/load — regions + world header [#60], radius 12²² | 1,282 | 424,352 | ~2,215 | 0.303 ms | ~0.69 ms | `41a1152` |
| 2026-08-11 | Save/load — regions + world header [#60], radius 64²² | 26,789 | 890,774 | ~896 | 0.785 ms | ~1.60 ms | `41a1152` |
| 2026-08-11 | Node addressing + streaming policy [#105], radius 12²³ | 1,282 | 424,352 | ~2,249 | 0.300 ms | ~0.66 ms | `44070c1` |
| 2026-08-11 | LOD-native node generation [#106], radius 12²⁴ | 1,282 | 424,352 | ~2,211 | 0.303 ms | ~0.75 ms | `a463f2a` |
| 2026-08-11 | **Node meshing on the worker pool, one mesh per node** [#107], radius 12²⁵ | 690 | 250,982 | ~3,217 | **0.192 ms** | ~0.73 ms | `444045a` |
| 2026-08-11 | **Node meshing on the worker pool, one mesh per node** [#107], radius 64²⁵ | 1,238 | 625,258 | **~1,673** | **0.408 ms** | ~1.01 ms | `444045a` |
| 2026-08-11 | Skirts to hide LOD seams [#108], radius 12²⁶ | 690 | 281,274 | ~2,920 | 0.214 ms | ~0.90 ms | `d518f53` |
| 2026-08-11 | Skirts to hide LOD seams [#108], radius 64²⁶ | 1,238 | 689,436 | ~1,558 | 0.444 ms | ~0.89 ms | `d518f53` |
| 2026-08-11 | **Ring schedule tuned to the <2,000-draw budget** [#109], radius 12²⁷ | 957 | 367,026 | ~2,357 | 0.280 ms | ~0.88 ms | `1e84478` |
| 2026-08-11 | **Ring schedule tuned to the <2,000-draw budget** [#109], radius 64²⁷ | **1,585** | 829,608 | ~1,295 | 0.526 ms | ~1.12 ms | `1e84478` |
| 2026-08-11 | `cubara-render` drops its `cubara-world` dependency [#110], radius 12²⁸ | 957 | 367,026 | ~2,402 | 0.265 ms | ~1.10 ms | `0fe7e7d` |
| 2026-08-11 | `cubara-render` drops its `cubara-world` dependency [#110], radius 64²⁸ | 1,585 | 829,608 | ~1,291 | 0.531 ms | ~1.11 ms | `0fe7e7d` |
| 2026-08-11 | Arena capacity re-sized for the node tree [#111], radius 12²⁹ | 957 | 367,026 | ~2,474 | 0.270 ms | ~0.92 ms | `da55704` |
| 2026-08-11 | Arena capacity re-sized for the node tree [#111], radius 64²⁹ | 1,585 | 829,608 | ~1,275 | 0.535 ms | ~1.50 ms | `da55704` |
| 2026-08-30 | macOS baseline caught up to `main` — skirt fix, reversed-Z, mips, blocks 2.1–2.2, radius 64³⁵ | 1,585 | 758,754 | ~1,462 | **0.483 ms** | ~0.89 ms | `f9080f7` |
| 2026-08-30 | **Oak trees via the structure pass** [#154], radius 64³⁵ | **1,600** | **766,476** | ~1,442 | **0.484 ms** | ~0.89 ms | `89ca231` |
| 2026-08-31 | **Iron ore as a density-pass threshold** [#156], radius 64³⁶ | 1,600 | **822,420** | ~1,381 | 0.509 ms | ~0.86 ms | `a0b8108` |
| 2026-08-31 | Drops and tool tiers from data [#158], radius 64³⁷ | 1,600 | 822,420 | ~1,385 | 0.509 ms | ~0.86 ms | `b78ab56` |
| 2026-08-31 | Mining takes time [#159], radius 64³⁷ | 1,600 | 822,420 | ~1,380 | 0.502 ms | ~0.92 ms | `d4ee268` |
| 2026-08-31 | The furnace: block entities, wood fuel, smelting [#160], radius 64³⁷ | 1,600 | 822,420 | ~1,381 | 0.499 ms | ~0.90 ms | `19f0fa9` |
| 2026-08-31 | ECS + dropped items [#56], radius 64³⁷ | 1,600 | 822,420 | ~1,381 | 0.505 ms | ~0.86 ms | `9ec31bb` |
| 2026-08-31 | Chunk state machine + dormancy [#47], radius 64³⁷ | 1,600 | 822,420 | ~1,375 | 0.498 ms | ~0.87 ms | `511f58e` |
| 2026-08-31 | Bounded dormant catch-up [#58], radius 64³⁷ | 1,600 | 822,420 | ~1,367 | 0.496 ms | ~0.95 ms | `55ce3e5` |
| 2026-08-31 | Save format covers phase 2 state [#170], radius 64³⁷ | 1,600 | 822,420 | ~1,387 | 0.513 ms | ~0.85 ms | `4b4b131` |
| 2026-08-31 | Health, fall damage, regeneration [#172], radius 64³⁷ | 1,600 | 822,420 | ~1,379 | 0.496 ms | ~0.93 ms | `3df7b28` |
| 2026-08-31 | Caves at level 0 only [#175], radius 64, **old 3-layer slab**³⁸ | 1,600 | **675,962** | **~1,553** | **0.447 ms** | ~0.78 ms | *(this PR)* |
| 2026-08-31 | **World with no height limit** [#175], radius 64, band ±2³⁸ | **3,138** | 912,964 | ~1,115 | 0.613 ms | ~1.08 ms | `4da25da` |
| 2026-08-31 | Fixed-point positions, radius 64, band ±2³⁹ | 3,138 | 912,964 | ~1,109 | 0.622 ms | ~1.04 ms | `24e4789` |
| 2026-09-01 | Client-side replica world, radius 64, band ±2⁴⁰ | 3,138 | 912,964 | ~1,101 | 0.628 ms | ~1.22 ms | `a9f238e` |
| 2026-09-01 | Fixed-point angles, radius 64, band ±2⁴¹ | 3,138 | 912,964 | ~1,096 | 0.630 ms | ~1.38 ms | `bbb09c2` |
| 2026-09-05 | macOS caught up to `main` — many players, per-client views, the transport [#199, #201, #203], radius 64, band ±2⁴² | 3,138 | 912,964 | ~1,108 | 0.628 ms | ~0.98 ms | `01aa32e` |
| 2026-09-07 | Prediction, untrusted clients, server-side mining, persistence, sharding [#207, #211, #212, #216, #217, #218], radius 64, band ±2⁴³ | 3,138 | 912,964 | ~1,109 | 0.623 ms | ~1.19 ms | `397a653` |
| 2026-09-11 | Multiplayer played: --connect, player figures, per-machine shirts, mining retuned, radius 64, band ±2⁴⁵ | 3,138 | 912,964 | ~1,112 | 0.611 ms | ~1.08 ms | `b5dcfec` |
| 2026-09-14 | **macOS caught up to `main`** — covered borders, 3D octree LOD, visibility culling, faces turned away left out, distant caves, mountains [#250–#259], radius 64 (orbit)⁵⁵ | **2,219** | 901,932 (480,547 drawn) | **~1,568** | **0.441 ms** | ~0.94 ms | `3b52c49` |
| 2026-09-15 | Bench measures GPU/frame, draws, its own timed window (cross-session review, package 1), radius 64 (orbit)⁵⁷ | 2,219 | 901,932 (480,547 drawn) | ~1,585 | 0.468 ms | 0.777 ms | `a539938` |
| 2026-09-16 | One FrameUniform, distance fog, one sun instead of two (cross-session review, package 2), radius 64 (orbit)⁵⁸ | 2,219 | 901,932 (480,547 drawn) | ~1,762 | 0.289 ms | 1.056 ms | `c34101e` |
| 2026-09-16 | Mesh fog from a plain 1/w varying + flat face index, not a `world_pos` varying (fixes ⁵⁸'s regression), radius 64 (orbit)⁵⁹ | 2,219 | 901,932 (480,547 drawn) | **~1,126** | **0.656 ms** | -- | `28564f8` |
| 2026-09-16 | Fog depth from `clip_pos.z`, zero varyings (recovers ⁵⁹'s M3 varying cost), radius 64 (orbit)⁶⁰ | 2,219 | 901,932 (480,547 drawn) | **~1,157** | **0.638 ms** | -- | `dad0dd6` |
| 2026-09-26 | `main` after wgpu 30, creative mode and New World, radius 64 (orbit)⁶² | 2,219 | 901,932 (480,547 drawn) | ~1,341 | 0.478 ms | 1.975 ms | `feac659` |
| 2026-09-26 | **Gate eye: ground** (y = 40), full view distance — the owner's criterion since today⁶² | 1,940 | 819,928 (167,988 drawn) | ~3,121 | 0.266 ms | 1.574 ms | `feac659` |
| 2026-09-26 | **Gate eye: hill** (y = 300), full view distance⁶² | 869 | 436,690 (102,664 drawn) | ~3,530 | 0.189 ms | 0.875 ms | `feac659` |
| 2026-09-26 | **Gate eye: flight** (y = 3,000) — nothing in view yet⁶² | 0 | 0 | -- | -- | -- | `feac659` |
| 2026-09-27 | **Gate eye: ground + far terrain** — High / Medium / **Low** (F3c)⁶⁷ | 1,940 | 819,928 voxel + far | 597 / 907 / **1,090** | -- | -- | `44c62b0` |
| 2026-09-27 | **Gate eye: hill + far terrain** — High / Medium / **Low**⁶⁷ | 869 | 436,690 voxel + far | 809 / 1,225 / **1,563** | -- | -- | `44c62b0` |
| 2026-09-27 | **Gate eye: flight + far terrain** — High / Medium / **Low**⁶⁷ | 0 | far only | 1,542 / 2,175 / **4,039** | -- | -- | `44c62b0` |
| 2026-11-10 | **Gate eye: ground — `GATE: MET at Medium`**, 2 runs, AC power (67→71%, charging), no thermal warning recorded, machine idle since the build; 836 draws (464/1,568 nodes)⁸⁸ | -- | -- | **1,118 / 1,148** | **0.444 / 0.424 ms** | 1.350 / 1.223 ms | `874c771` |
| 2026-11-10 | Gate eye: hill — `MET at Medium`, 2 runs, AC power, no thermal warning recorded; 446 draws (230/779 nodes)⁸⁸ | -- | -- | 1,113 / 1,130 | 0.429 / 0.422 ms | 1.478 / 1.256 ms | `874c771` |
| 2026-11-10 | Gate eye: flight — `MET at Medium`, 2 runs, AC power, no thermal warning recorded; 0 draws⁸⁸ | 0 | far only | 3,269 / 3,404 | 0.149 / 0.145 ms | 0.543 / 0.400 ms | `874c771` |
| 2026-11-11 | **Gate eye: ground — `GATE: MET at Medium`**, 2 runs, AC power, battery 100% and charged, lid open, display on; run 1 under agent load, run 2 quiet; 836 draws (464/1,568 nodes)⁸⁹ | -- | -- | **1,018 / 1,155** | **0.476 / 0.423 ms** | 2.021 / 0.974 ms | `0ab0cc3` |
| 2026-11-11 | Gate eye: hill — `MET at Medium`, 2 runs, same conditions, run 1 under agent load; 446 draws (230/779 nodes)⁸⁹ | -- | -- | 1,010 / 1,135 | 0.475 / 0.422 ms | 2.078 / 0.988 ms | `0ab0cc3` |
| 2026-11-11 | Gate eye: flight — `MET at Medium`, 2 runs, same conditions, run 1 under agent load; 0 draws⁸⁹ | 0 | far only | 2,968 / 3,461 | 0.167 / 0.144 ms | 1.070 / 0.382 ms | `0ab0cc3` |
| 2026-11-11 | **Gate eye: ground** at main, A of the A/B for #398 PR A, 3 runs (`GATE: MET at Medium` each), same conditions: AC power, battery 100% and charged, lid open, display on, quiet machine, 3 runs each, alternating A, B, A, B, A, B; 836 draws⁹⁰ | -- | -- | 1,157 / 1,154 / 1,157 | 0.421 / 0.422 / 0.421 ms | 0.988 / 0.973 / 0.990 ms | `16d153f` |
| 2026-11-11 | Gate eye: ground at PR A, B of the A/B, 3 runs, same conditions⁹⁰ | -- | -- | 1,155 / 1,156 / 1,157 | 0.421 / 0.422 / 0.421 ms | 0.961 / 0.991 / 0.992 ms | `cdc1d08` |
| 2026-11-11 | Gate eye: hill at main (A), 3 runs, same conditions; 446 draws⁹⁰ | -- | -- | 1,140 / 1,140 / 1,140 | 0.423 / 0.423 / 0.420 ms | 1.011 / 1.017 / 0.980 ms | `16d153f` |
| 2026-11-11 | Gate eye: hill at PR A (B), 3 runs, same conditions⁹⁰ | -- | -- | 1,139 / 1,140 / 1,141 | 0.422 / 0.422 / 0.422 ms | 1.009 / 1.004 / 1.004 ms | `cdc1d08` |
| 2026-11-11 | Gate eye: flight at main (A), 3 runs, same conditions; 0 draws⁹⁰ | 0 | far only | 3,491 / 3,489 / 3,489 | 0.142 / 0.142 / 0.142 ms | 0.369 / 0.365 / 0.369 ms | `16d153f` |
| 2026-11-11 | Gate eye: flight at PR A (B), 3 runs, same conditions⁹⁰ | 0 | far only | 3,489 / 3,484 / 3,491 | 0.142 / 0.142 / 0.142 ms | 0.370 / 0.371 / 0.367 ms | `cdc1d08` |
| 2026-11-21 | **Gate eye: ground** at main, A of the A/B for #432 (one ground rule, #423), 2 runs (`GATE: MET at Medium` each), alternating A, B, A, B; AC power (charger attached, battery 80% and not charging), no thermal or performance warning recorded, built-in display only at brightness 0, external monitor unplugged, no agents running, 5 quiet minutes before the first run; 836 draws (464/1,568 nodes)⁹² | -- | -- | 1,163 / 1,162 | 0.417 / 0.419 ms | 0.965 / 0.990 ms | `df1aaf3` |
| 2026-11-21 | Gate eye: ground at #432 (B), 2 runs, same conditions; 778 draws (437/1,439 nodes)⁹² | -- | -- | 1,150 / 1,150 (−1.1%) | 0.420 / 0.420 ms | 0.990 / 0.985 ms | `28f541a` |
| 2026-11-21 | Gate eye: hill at main (A), 2 runs, same conditions; 446 draws (230/779 nodes)⁹² | -- | -- | 1,143 / 1,135 | 0.421 / 0.421 ms | 1.010 / 1.011 ms | `df1aaf3` |
| 2026-11-21 | Gate eye: hill at #432 (B), 2 runs, same conditions; 388 draws (203/674 nodes)⁹² | -- | -- | 1,088 / 1,084 (−4.6%) | 0.442 / 0.442 ms | 1.042 / 1.034 ms | `28f541a` |
| 2026-11-21 | Gate eye: flight at main (A), 2 runs, same conditions; 0 draws⁹² | 0 | far only | 3,485 / 3,483 | 0.143 / 0.143 ms | 0.369 / 0.367 ms | `df1aaf3` |
| 2026-11-21 | Gate eye: flight at #432 (B), 2 runs, same conditions; 0 draws⁹² | 0 | far only | 3,485 / 3,450 | 0.143 / 0.142 ms | 0.369 / 0.368 ms | `28f541a` |
| 2026-11-21 | **Gate eye: ground** at main, A of the A/B/C for #437 (summits at the highest half's mean) and #436 (levels 0-2 morph), 2 runs (`GATE: MET at Medium` each), alternating A, B, C, A, B, C; AC power, battery 100% and charged, no thermal or performance warning recorded, built-in display only at brightness 0, external monitor unplugged, no agents running, 5 quiet minutes before the first run; 778 draws (437/1,439 nodes)⁹³ | -- | -- | 1,151 / 1,150 | 0.420 / 0.420 ms | 0.995 / 0.999 ms | `c3c862d` |
| 2026-11-21 | Gate eye: ground at #437, 2 runs, same conditions; 778 draws⁹³ | -- | -- | 1,156 / 1,154 (+0.4%) | 0.419 / 0.418 ms | 0.990 / 0.988 ms | `bf1dd42` |
| 2026-11-21 | Gate eye: hill at main (A), 2 runs, same conditions; 388 draws (203/674 nodes)⁹³ | -- | -- | 1,090 / 1,085 | 0.442 / 0.442 ms | 1.042 / 1.081 ms | `c3c862d` |
| 2026-11-21 | Gate eye: hill at #437, 2 runs, same conditions; 388 draws⁹³ | -- | -- | 1,092 / 1,092 (+0.4%) | 0.441 / 0.441 ms | 1.032 / 1.037 ms | `bf1dd42` |
| 2026-11-21 | Gate eye: flight at main (A), 2 runs, same conditions; 0 draws⁹³ | 0 | far only | 3,486 / 3,485 | 0.143 / 0.143 ms | 0.371 / 0.373 ms | `c3c862d` |
| 2026-11-21 | Gate eye: flight at #437, 2 runs, same conditions; 0 draws⁹³ | 0 | far only | 3,488 / 3,487 | 0.142 / 0.142 ms | 0.367 / 0.361 ms | `bf1dd42` |
| 2026-11-21 | **Gate eye: ground** at #436 (levels 0-2 morph their heights across the ring edge), C of the A/B/C in footnote 93, 2 runs (`GATE: MET at Medium` each), same conditions; 792 draws (437/1,439 nodes), 12.8% more triangles than main (1,559,548 against 1,382,520)⁹³ ⁹⁴ | -- | -- | 1,122 / 1,124 (−2.5%) | 0.433 / 0.431 ms | 1.020 / 0.998 ms | `35bc349` |
| 2026-11-21 | Gate eye: hill at #436, 2 runs, same conditions; 390 draws⁹³ | -- | -- | 1,080 / 1,080 (−0.7%) | 0.448 / 0.448 ms | 1.051 / 1.049 ms | `35bc349` |
| 2026-11-21 | Gate eye: flight at #436, 2 runs, same conditions; 0 draws⁹³ | 0 | far only | 3,487 / 3,482 | 0.142 / 0.143 ms | 0.367 / 0.369 ms | `35bc349` |
| 2026-11-21 | **Gate eye: ground** at main (#436 merged), A of the A/B for #438 (the colour morph), 2 runs (`GATE: MET at Medium` each), alternating A, B, A, B; AC power, battery 100% and charged, no thermal or performance warning recorded, screen locked with no input for 10 hours, no agents running, 5 quiet minutes before the first run; 792 draws (437/1,439 nodes)⁹⁵ | -- | -- | 1,125 / 1,126 | 0.431 / 0.430 ms | 1.021 / 1.008 ms | `b2fc847` |
| 2026-11-21 | **Gate eye: ground** at #438 (a morphing node draws its parent's colours and shade; coarse tops show pit floors; 16-byte vertex), B, 2 runs (`GATE: MET at Medium` each), same conditions; 792 draws⁹⁵ | -- | -- | 1,078 / 1,078 (−4.2%) | 0.450 / 0.449 ms | 1.030 / 1.034 ms | `cf9a623` |
| 2026-11-21 | Gate eye: hill at main (A), 2 runs, same conditions; 390 draws (203/674 nodes)⁹⁵ | -- | -- | 1,083 / 1,084 | 0.446 / 0.446 ms | 1.052 / 1.050 ms | `b2fc847` |
| 2026-11-21 | Gate eye: hill at #438, 2 runs, same conditions; 390 draws⁹⁵ | -- | -- | 1,059 / 1,059 (−2.2%) | 0.456 / 0.457 ms | 1.070 / 1.066 ms | `cf9a623` |
| 2026-11-21 | Gate eye: flight at main (A), 2 runs, same conditions; 0 draws⁹⁵ | 0 | far only | 3,489 / 3,488 | 0.142 / 0.143 ms | 0.370 / 0.377 ms | `b2fc847` |
| 2026-11-21 | Gate eye: flight at #438, 2 runs, same conditions; 0 draws⁹⁵ | 0 | far only | 3,487 / 3,489 | 0.142 / 0.142 ms | 0.367 / 0.371 ms | `cf9a623` |
| 2026-11-21 | **Gate eye: ground** at main (#438 merged), A of the A/B/C for #435 (the far terrain as blocks), 2 runs (`GATE: MET at Medium` each; the gate tried High first and missed it: 941 / 946); alternating with #435 at far quads x2.5 and x3 and three builds of other branches (footnote 96); AC power, charging from 93% to 100%, no thermal or performance warning recorded, no input for over an hour, no agents running, 5 quiet minutes before the first run (a first attempt waited 40 minutes for Spotlight indexing and gave up); 792 draws⁹⁶ | -- | -- | 1,052 / 1,074 | 0.452 / 0.450 ms | 1.799 / 1.129 ms | `c5b37e6` |
| 2026-11-21 | **Gate eye: ground** at #435, far quads x2.5, B, 2 runs (`GATE: MET at Medium` each), same conditions; 792 draws⁹⁶ | -- | -- | 1,070 / 1,081 (+1.2%) | 0.444 / 0.443 ms | 1.081 / 1.069 ms | `098f81e` |
| 2026-11-21 | **Gate eye: ground** at #435, far quads x3 (the default it ships), C, 2 runs (`GATE: MET at Medium` each), same conditions; 792 draws⁹⁶ | -- | -- | 1,153 / 1,161 (+8.8%) | 0.415 / 0.415 ms | 1.658 / 1.017 ms | `098f81e` at x3 |
| 2026-11-21 | Gate eye: hill at main (A), 2 runs, same conditions⁹⁶ | -- | -- | 1,049 / 1,055 | 0.460 / 0.457 ms | 1.489 / 1.205 ms | `c5b37e6` |
| 2026-11-21 | Gate eye: hill at #435 x2.5, 2 runs, same conditions⁹⁶ | -- | -- | 1,036 / 1,034 (−1.6%) | 0.461 / 0.462 ms | 1.124 / 1.257 ms | `098f81e` |
| 2026-11-21 | Gate eye: hill at #435 x3, 2 runs, same conditions⁹⁶ | -- | -- | 1,121 / 1,130 (+7.0%) | 0.426 / 0.425 ms | 1.876 / 1.046 ms | `098f81e` at x3 |
| 2026-11-21 | Gate eye: flight at main (A), 2 runs, same conditions; 0 draws⁹⁶ | 0 | far only | 3,353 / 3,465 | 0.148 / 0.143 ms | 0.884 / 0.373 ms | `c5b37e6` |
| 2026-11-21 | Gate eye: flight at #435 x2.5, 2 runs, same conditions; 0 draws⁹⁶ | 0 | far only | 4,161 / 4,339 (+24.7%) | 0.097 / 0.099 ms | 0.232 / 0.282 ms | `098f81e` |
| 2026-11-21 | Gate eye: flight at #435 x3, 2 runs, same conditions; 0 draws⁹⁶ | 0 | far only | 4,642 / 4,206 (+29.8%) | 0.119 / 0.097 ms | 0.808 / 0.236 ms | `098f81e` at x3 |
| 2026-11-21 | **Gate eye: ground** at main (#435 merged: the far terrain as blocks, quads x3), A of the A/B for #439 (a tree looks the same at every distance), 2 runs (`GATE: MET at Medium` each; High missed: 1,030 / 1,032), alternating A, B, A, B; AC power, battery 100% and charged, no thermal or performance warning recorded, no input for over two hours, no agents running, 5 quiet minutes before the first run; 792 draws⁹⁷ | -- | -- | 1,139 / 1,160 | 0.421 / 0.415 ms | 1.990 / 1.016 ms | `5f6cf5c` |
| 2026-11-21 | **Gate eye: ground** at #439 (tree instances with their own height, level 0's occlusion, a silhouette instead of the box canopy at level 3), B, 2 runs (`GATE: MET at Medium` each), same conditions⁹⁷ | -- | -- | 1,083 / 1,095 (−5.3%) | 0.437 / 0.436 ms | 1.310 / 1.077 ms | `5e772aa` |
| 2026-11-21 | Gate eye: hill at main (A), 2 runs, same conditions⁹⁷ | -- | -- | 1,115 / 1,132 | 0.427 / 0.426 ms | 1.686 / 1.053 ms | `5f6cf5c` |
| 2026-11-21 | Gate eye: hill at #439, 2 runs, same conditions⁹⁷ | -- | -- | 1,053 / 1,020 (−7.7%) | 0.453 / 0.453 ms | 1.194 / 1.123 ms | `5e772aa` |
| 2026-11-21 | Gate eye: flight at main (A), 2 runs, same conditions; 0 draws⁹⁷ | 0 | far only | 4,716 / 4,269 | 0.110 / 0.099 ms | 0.614 / 0.341 ms | `5f6cf5c` |
| 2026-11-21 | Gate eye: flight at #439, 2 runs, same conditions; 0 draws⁹⁷ | 0 | far only | 4,163 / 4,304 (−5.8%) | 0.097 / 0.098 ms | 0.246 / 0.345 ms | `5e772aa` |
| 2026-11-26 | **Gate eye: ground** at main (#440 merged: level 0 exact near the eye), A of the A/B for #441 (a pit at every distance), 2 runs (`GATE: MET at Medium` each; High missed: 989 / 991), alternating with #441 and two other builds (footnote 99); AC power, battery 100% and charged, no thermal or performance warning recorded, no input for hours, no agents running, 5 quiet minutes before the first run; 792 draws⁹⁹ | -- | -- | 1,101 / 1,105 | 0.435 / 0.434 ms | 1.022 / 1.014 ms | `ca3f5bc` |
| 2026-11-26 | **Gate eye: ground** at #441 (a column stands where the sky sees it: coarse cells and far quads sink by pit share x depth), B, 2 runs (`GATE: MET at Medium` each), same conditions⁹⁹ | -- | -- | 1,072 / 1,072 (−2.8%) | 0.445 / 0.447 ms | 1.103 / 1.025 ms | `e89e5c9` |
| 2026-11-26 | Gate eye: hill at main (A), 2 runs, same conditions⁹⁹ | -- | -- | 1,061 / 1,055 | 0.451 / 0.451 ms | 1.066 / 1.050 ms | `ca3f5bc` |
| 2026-11-26 | Gate eye: hill at #441, 2 runs, same conditions⁹⁹ | -- | -- | 1,040 / 1,042 (−1.6%) | 0.461 / 0.461 ms | 1.099 / 1.142 ms | `e89e5c9` |
| 2026-11-26 | Gate eye: flight at main (A), 2 runs, same conditions; 0 draws⁹⁹ | 0 | far only | 3,996 / 3,974 | 0.109 / 0.109 ms | 0.282 / 0.262 ms | `ca3f5bc` |
| 2026-11-26 | Gate eye: flight at #441, 2 runs, same conditions; 0 draws⁹⁹ | 0 | far only | 3,965 / 3,946 (−0.7%) | 0.109 / 0.115 ms | 0.254 / 0.314 ms | `e89e5c9` |
| 2026-11-26 | **Gate eye: ground** at main (#441 merged: pits at every distance), A of the A/B for #442 (the far terrain culled by tiles of 4 x 4 quads, quads x3), 2 runs (`GATE: MET at Medium` each; High missed: 950 / 952), alternating A, B, A, B; AC power, battery 100% and charged, no thermal or performance warning recorded, no input for hours, no agents running, 5 quiet minutes before the first run; 792 draws¹⁰⁰ | -- | -- | 1,057 / 1,058 | 0.453 / 0.453 ms | 1.174 / 1.670 ms | `2715b30` |
| 2026-11-26 | **Gate eye: ground** at #442 (tiles, `FAR_QUAD_SCALE` 3), B, 2 runs (`GATE: MET at Medium` each; High missed: 1,028 / 1,027), same conditions¹⁰⁰ | -- | -- | 1,129 / 1,128 (+6.7%) | 0.424 / 0.425 ms | 1.035 / 1.032 ms | `458a2be` |
| 2026-11-26 | Gate eye: hill at main (A), 2 runs, same conditions¹⁰⁰ | -- | -- | 1,024 / 1,026 | 0.468 / 0.470 ms | 1.457 / 1.331 ms | `2715b30` |
| 2026-11-26 | Gate eye: hill at #442, 2 runs, same conditions¹⁰⁰ | -- | -- | 1,094 / 1,094 (+6.7%) | 0.439 / 0.439 ms | 1.303 / 1.237 ms | `458a2be` |
| 2026-11-26 | Gate eye: flight at main (A), 2 runs, same conditions; 0 draws¹⁰⁰ | 0 | far only | 3,910 / 3,860 | 0.114 / 0.116 ms | 0.330 / 0.307 ms | `2715b30` |
| 2026-11-26 | Gate eye: flight at #442, 2 runs, same conditions; 0 draws¹⁰⁰ | 0 | far only | 4,154 / 4,086 (+6.0%) | 0.109 / 0.106 ms | 0.261 / 0.238 ms | `458a2be` |
| 2026-11-26 | **Gate eye: ground** at main (#442 merged: far tiles at x3), A of the A/B for #444 (flicker = 0: the far selection's slack and prefetch, the measure split into FLICKER and FIRST LOAD, far quads back to x2.7), 2 runs (`GATE: MET at Medium` each; High missed: 1,044 / 1,046), alternating with #444 and #444+#445 (footnote 101); AC power, charging 98-100%, no thermal or performance warning recorded, no input for half an hour, no agents running here or in the other sessions on this Mac (they held still for the hour), 5 quiet minutes before the first run¹⁰¹ | -- | -- | 1,149 / 1,146 | 0.417 / 0.418 ms | 0.963 / 0.976 ms | `5f5fea7` |
| 2026-11-26 | **Gate eye: ground** at #444 (x2.7), B, 2 runs (`GATE: MET at Medium` each; High missed: 1,009 / 1,010), same conditions¹⁰¹ | -- | -- | 1,134 / 1,135 (−1.1%) | 0.427 / 0.427 ms | 0.981 / 0.969 ms | `4831a0f` |
| 2026-11-26 | Gate eye: hill at main (A), 2 runs, same conditions¹⁰¹ | -- | -- | 1,113 / 1,112 | 0.432 / 0.433 ms | 0.983 / 1.003 ms | `5f5fea7` |
| 2026-11-26 | Gate eye: hill at #444, 2 runs, same conditions¹⁰¹ | -- | -- | 1,091 / 1,088 (−2.1%) | 0.450 / 0.448 ms | 1.033 / 1.015 ms | `4831a0f` |
| 2026-11-26 | Gate eye: flight at main (A), 2 runs, same conditions; 0 draws¹⁰¹ | 0 | far only | 4,251 / 4,211 | 0.106 / 0.106 ms | 0.259 / 0.257 ms | `5f5fea7` |
| 2026-11-26 | Gate eye: flight at #444, 2 runs, same conditions; 0 draws¹⁰¹ | 0 | far only | 4,287 / 4,152 (−0.3%) | 0.106 / 0.103 ms | 0.258 / 0.244 ms | `4831a0f` |
| 2026-11-26 | **Gate eye: ground** at #445 (level-0 AO across chunk borders, coarse AO retuned to it) on top of #444, C of the A/B/C in footnote 101 (B = #444, the main it lands on), 2 runs (`GATE: MET at Medium` each; High missed: 990 / 992), same conditions¹⁰² | -- | -- | 1,108 / 1,105 (−2.5%) | 0.437 / 0.436 ms | 1.010 / 1.011 ms | `64db509` |
| 2026-11-26 | Gate eye: hill at #445 on #444, 2 runs, same conditions¹⁰² | -- | -- | 1,070 / 1,055 (−2.5%) | 0.454 / 0.465 ms | 1.194 / 1.293 ms | `64db509` |
| 2026-11-26 | Gate eye: flight at #445 on #444, 2 runs, same conditions; 0 draws¹⁰² | 0 | far only | 4,197 / 4,060 (−2.2%) | 0.103 / 0.107 ms | 0.238 / 0.215 ms | `64db509` |
| 2026-11-27 | **Gate eye: ground** at main (#445 merged), A of the A/B/C for #446 (the chunk arena sized from the selection) and #447 (the strip stand-in), 2 runs (`GATE: MET at Medium` each), alternating A, B, C; AC power, battery 100% and charged, no thermal or performance warning recorded, no input for over three hours, no agents running here or in the other sessions on this Mac (they held still), 5 quiet minutes before the first run¹⁰³ | -- | -- | 1,108 / 1,107 | 0.437 / 0.437 ms | 1.001 / 0.996 ms | `13b2138` |
| 2026-11-27 | **Gate eye: ground** at #446, B, 2 runs (`GATE: MET at Medium` each), same conditions¹⁰³ | -- | -- | 1,099 / 1,109 (−0.3%) | 0.440 / 0.437 ms | 1.047 / 0.989 ms | `49dad53` |
| 2026-11-27 | Gate eye: hill at main (A), 2 runs, same conditions¹⁰³ | -- | -- | 1,067 / 1,054 | 0.456 / 0.459 ms | 1.102 / 1.077 ms | `13b2138` |
| 2026-11-27 | Gate eye: hill at #446, 2 runs, same conditions¹⁰³ | -- | -- | 1,063 / 1,072 (+0.7%) | 0.460 / 0.455 ms | 1.170 / 1.098 ms | `49dad53` |
| 2026-11-27 | Gate eye: flight at main (A), 2 runs, same conditions; 0 draws¹⁰³ | 0 | far only | 4,282 / 4,283 | 0.128 / 0.107 ms | 0.454 / 0.267 ms | `13b2138` |
| 2026-11-27 | Gate eye: flight at #446, 2 runs, same conditions; 0 draws¹⁰³ | 0 | far only | 4,249 / 4,273 (−0.5%) | 0.105 / 0.106 ms | 0.241 / 0.245 ms | `49dad53` |
| 2026-11-27 | **Gate eye: ground** at #447 (a level-3 stand-in for a voxels' strip while its nodes load), C of footnote 103's A/B/C, 2 runs (`GATE: MET at Medium` each), same conditions¹⁰⁴ | -- | -- | 1,111 / 1,108 (+0.2%) | 0.436 / 0.437 ms | 0.981 / 0.989 ms | `5aa559c` |
| 2026-11-27 | Gate eye: hill at #447, 2 runs, same conditions¹⁰⁴ | -- | -- | 1,067 / 1,069 (+0.7%) | 0.457 / 0.457 ms | 1.020 / 1.073 ms | `5aa559c` |
| 2026-11-27 | Gate eye: flight at #447, 2 runs, same conditions; 0 draws¹⁰⁴ | 0 | far only | 4,126 / 4,257 (−2.1%) | 0.105 / 0.108 ms | 0.230 / 0.241 ms | `5aa559c` |
| 2026-11-27 | **Gate eye: ground** at main `a2dc3b6` (#446's arena and #447's stand-in merged), 2 runs (`GATE: MET at Medium` each; High missed: 989 / 989), the delta against the previous main row (footnote 103's A, `13b2138`); AC power, battery 100% and charged, no thermal or performance warning recorded, no input for over five hours, no agents running (one paused at 03:36, quiet from 03:49), 5 quiet minutes before the first run¹⁰⁵ | -- | -- | 1,099 / 1,109 (−0.3%) | 0.446 / 0.436 ms | 1.140 / 0.983 ms | `a2dc3b6` |
| 2026-11-27 | Gate eye: hill at main `a2dc3b6`, 2 runs, same conditions¹⁰⁵ | -- | -- | 1,069 / 1,067 (+0.7%) | 0.456 / 0.457 ms | 1.084 / 1.035 ms | `a2dc3b6` |
| 2026-11-27 | Gate eye: flight at main `a2dc3b6`, 2 runs, same conditions; 0 draws¹⁰⁵ | 0 | far only | 4,395 / 4,196 (+0.3%) | 0.104 / 0.108 ms | 0.240 / 0.218 ms | `a2dc3b6` |
| 2026-11-27 | #388's windowed walk (`--bench walk --window`, 60 s from process start) at main `a2dc3b6`: six rows, three suspects on and off, 3 runs each, with the verdicts (all three refuted); AC power, 100% and charged, no thermal level reported on Apple Silicon¹⁰⁶ | -- | -- | -- | -- | -- | `a2dc3b6` |
| 2026-11-27 | **Gate eye: ground** at #452 (a coarse level never opens a cave through ground level 0 draws), 2 runs (`GATE: MET at Medium` each), the delta against main `401aaad` in the same window (1,102 / 1,106); AC power, 100%, no thermal level reported, no input for over 25 minutes, no agents running¹⁰⁷ | -- | -- | 1,104 / 1,106 (+0.1%) | 0.438 / 0.438 ms | 1.050 / 1.021 ms | `4c32d83` |
| 2026-11-27 | Gate eye: hill at #452, 2 runs, same conditions (main 1,062 / 1,070)¹⁰⁷ | -- | -- | 1,068 / 1,066 (+0.1%) | 0.458 / 0.457 ms | 1.185 / 1.153 ms | `4c32d83` |
| 2026-11-27 | Gate eye: flight at #452, 2 runs, same conditions; 0 draws (main 4,272 / 4,287)¹⁰⁷ | 0 | far only | 4,167 / 4,270 (-1.4%) | 0.105 / 0.105 ms | 0.241 / 0.238 ms | `4c32d83` |
| 2026-11-28 | **Gate eye: ground** at #453 (the voxel/far seam closed at the box's corners), 2 runs (`GATE: MET at Medium` each), the delta against main `f9a83f1` in the same window (1,085 / 1,106); AC power, 100%, no thermal level reported, no input for over five hours, no agents running¹⁰⁸ | -- | -- | 1,105 / 1,099 (+0.6%) | 0.437 / 0.438 ms | 1.055 / 1.008 ms | `bbf2314` |
| 2026-11-28 | Gate eye: hill at #453, 2 runs, same conditions (main 1,070 / 1,069)¹⁰⁸ | -- | -- | 1,068 / 1,064 (-0.3%) | 0.458 / 0.456 ms | 1.053 / 1.060 ms | `bbf2314` |
| 2026-11-28 | Gate eye: flight at #453, 2 runs, same conditions; 0 draws (main 4,282 / 4,274)¹⁰⁸ | 0 | far only | 4,241 / 4,231 (-1.0%) | 0.106 / 0.106 ms | 0.214 / 0.250 ms | `bbf2314` |
| 2026-11-28 | **Gate eye: ground** at #451 (the near field is level 0 in every direction; the morph opens no crack), 2 runs (`GATE: MET at Medium` each), the delta against main `f9a83f1` in the same window (1,085 / 1,106); conditions as footnote 108¹⁰⁹ | -- | -- | 1,092 / 1,106 (+0.3%) | 0.446 / 0.437 ms | 1.031 / 0.998 ms | `dc3baae` |
| 2026-11-28 | Gate eye: hill at #451, 2 runs, same conditions (main 1,070 / 1,069)¹⁰⁹ | -- | -- | 1,053 / 1,072 (-0.7%) | 0.472 / 0.457 ms | 1.058 / 1.077 ms | `dc3baae` |
| 2026-11-28 | Gate eye: flight at #451, 2 runs, same conditions; 0 draws (main 4,282 / 4,274)¹⁰⁹ | 0 | far only | 4,198 / 4,248 (-1.3%) | 0.104 / 0.106 ms | 0.242 / 0.225 ms | `dc3baae` |
| 2026-11-30 | **Gate eye: ground** at #458 (#454: one thread budget for every pool; the main thread's streaming work bounded per frame; drawn land stays until what replaces it is drawn, wherever the search cannot be sure it is hidden), 2 runs (`GATE: MET at Medium` each; High missed: 987 / 984), the delta against main `933c3fa` in the same window (1,105 / 1,103); AC power, 100% and charged, no thermal or performance warning recorded, no input for over five hours, no agents running¹¹⁰ | -- | -- | 1,100 / 1,102 (-0.3%) | 0.439 / 0.438 ms | 1.000 / 0.991 ms | `889546d` |
| 2026-11-30 | Gate eye: hill at #458, 2 runs, same conditions (main 1,070 / 1,071)¹¹⁰ | -- | -- | 1,070 / 1,068 (-0.1%) | 0.455 / 0.456 ms | 1.037 / 1.135 ms | `889546d` |
| 2026-11-30 | Gate eye: flight at #458, 2 runs, same conditions; 0 draws (main 4,333 / 4,204)¹¹⁰ | 0 | far only | 4,194 / 4,322 (-0.2%) | 0.106 / 0.104 ms | 0.227 / 0.238 ms | `889546d` |
| 2026-12-01 | **Gate eye: ground** at #460 (the morph metric's vertical part is the slab's: no wall turns over, no see-through pit floor), 2 runs (`GATE: MET at Medium` each; High missed: 989 / 985), the delta against main `f04cf85` in the same window (1,105 / 1,106); AC power, no thermal or performance warning recorded, no input for over 100 minutes, no agents running¹¹¹ | -- | -- | 1,105 / 1,099 (-0.3%) | 0.437 / 0.438 ms | 1.003 / 0.976 ms | `0b4027b` |
| 2026-12-01 | Gate eye: hill at #460, 2 runs, same conditions (main 1,068 / 1,072)¹¹¹ | -- | -- | 1,066 / 1,068 (-0.3%) | 0.454 / 0.455 ms | 1.031 / 1.021 ms | `0b4027b` |
| 2026-12-01 | Gate eye: flight at #460, 2 runs, same conditions; 0 draws (main 4,151 / 4,236)¹¹¹ | 0 | far only | 4,234 / 4,196 (+0.5%) | 0.103 / 0.103 ms | 0.239 / 0.239 ms | `0b4027b` |
| 2026-12-01 | **Gate eye: ground** at #459 (the stand-in draws the strip's trees as its level-3 nodes will), 2 runs (`GATE: MET at Medium` each; High missed: 988 / 987), the delta against main `f04cf85` in the window of footnote 111 (1,105 / 1,106)¹¹² | -- | -- | 1,103 / 1,101 (-0.3%) | 0.438 / 0.437 ms | 0.985 / 0.997 ms | `7e7c91d` |
| 2026-12-01 | Gate eye: hill at #459, 2 runs, same window (main 1,068 / 1,072)¹¹² | -- | -- | 1,068 / 1,069 (-0.1%) | 0.454 / 0.455 ms | 1.017 / 1.024 ms | `7e7c91d` |
| 2026-12-01 | Gate eye: flight at #459, 2 runs, same window; 0 draws (main 4,151 / 4,236)¹¹² | 0 | far only | 4,250 / 4,103 (-0.4%) | 0.106 / 0.105 ms | 0.260 / 0.257 ms | `7e7c91d` |
| 2026-12-01 | **Gate eye: ground** at #449 (trees past the voxel rings, variant B: they fade out under 3 px), 2 runs (`GATE: MET at Medium` each; High missed: 950 / 955), the delta against main `fc3d8ba` in the same window (1,099 / 1,100); AC power, no thermal or performance warning recorded, no agents running¹¹³ | -- | -- | 1,066 / 1,059 (-3.4%) | 0.453 / 0.454 ms | 1.020 / 1.031 ms | `f89d597` |
| 2026-12-01 | Gate eye: hill at #449, 2 runs, same window (main 1,070 / 1,069)¹¹³ | -- | -- | 1,032 / 1,030 (-3.6%) | 0.472 / 0.471 ms | 1.057 / 1.076 ms | `f89d597` |
| 2026-12-01 | Gate eye: flight at #449, 2 runs, same window (main 4,195 / 4,105); 0 draws¹¹³ | 0 | far only | 4,241 / 4,097 (+0.5%) | 0.106 / 0.104 ms | 0.259 / 0.262 ms | `f89d597` |
| 2026-12-01 | **Gate eye: ground** at #470 (#380 R6: a detail swap can slide over 125 ms; the slide is off by default), 2 runs (`GATE: MET at Medium` each; High missed: 987 / 986), the delta against main `fc3d8ba` in the same window (1,099 / 1,100); AC power, no thermal or performance warning recorded, no agents running¹¹⁴ | -- | -- | 1,101 / 1,100 (+0.1%) | 0.437 / 0.437 ms | 0.981 / 0.985 ms | `c5c5658` |
| 2026-12-01 | Gate eye: hill at #470, 2 runs, same window (main 1,070 / 1,069)¹¹⁴ | -- | -- | 1,068 / 1,068 (-0.1%) | 0.453 / 0.455 ms | 1.054 / 1.027 ms | `c5c5658` |
| 2026-12-01 | Gate eye: flight at #470, 2 runs, same window (main 4,195 / 4,105); 0 draws¹¹⁴ | 0 | far only | 4,117 / 4,101 (-1.0%) | 0.103 / 0.105 ms | 0.242 / 0.258 ms | `c5c5658` |
| 2026-12-09 | **Gate eye: ground** at #511 (#469: every copy of a coarse plane vertex sealed one way in a node at rest), 2 runs (`GATE: MET at Medium` each; High missed: 945 / 940, main 946 / 948), the delta against main `cef14d7` in the same window (1,056 / 1,059); AC power, no thermal or performance warning recorded, no agents running¹²⁶ | -- | -- | 1,055 / 1,051 (-0.4%) | 0.458 / 0.459 ms | 1.070 / 1.145 ms | `a1c4d41` |
| 2026-12-09 | Gate eye: hill at #511, 2 runs, same window (main 1,026 / 1,025)¹²⁶ | -- | -- | 1,023 / 1,021 (-0.3%) | 0.477 / 0.478 ms | 1.075 / 1.089 ms | `a1c4d41` |
| 2026-12-09 | Gate eye: flight at #511, 2 runs, same window (main 4,240 / 4,048); 0 draws¹²⁶ | 0 | far only | 4,136 / 4,255 (+1.2%) | 0.105 / 0.105 ms | 0.261 / 0.267 ms | `a1c4d41` |
| 2026-12-09 | **Gate eye: ground** at #513 (#341: the water drawn -- its own mesh, one draw after everything opaque), 2 runs (`GATE: MET at Medium` each; High missed: 933 / 932, #507 944 / 947), the delta against #507 `825a65f` (water exists, not drawn) in the same window (1,053 / 1,056); AC power, no thermal or performance warning recorded, no agents running¹²⁷ | -- | -- | 1,036 / 1,036 (-1.8%) | 0.463 / 0.462 ms | 1.045 / 1.102 ms | `78930e5` |
| 2026-12-09 | Gate eye: hill at #513, 2 runs, same window (#507 1,021 / 1,027)¹²⁷ | -- | -- | 1,008 / 1,011 (-1.4%) | 0.479 / 0.478 ms | 1.249 / 1.075 ms | `78930e5` |
| 2026-12-09 | Gate eye: flight at #513, 2 runs, same window (#507 4,269 / 4,060); 0 draws¹²⁷ | 0 | far only | 4,339 / 4,364 (+4.5%) | 0.107 / 0.107 ms | 0.268 / 0.262 ms | `78930e5` |
| 2026-12-14 | **Gate eye: ground** at #513 (water is drawn, #341), 3 runs alternating with main `e35394b`'s, the delta against main `e35394b` in the same window (1,052 / 1,053 / 1,053; `GATE: MET at Medium` each; High missed: 928 / 929 / 934, main `e35394b` 945 / 946 / 944); AC power, battery 100% and charged, no thermal warning recorded, no agents running¹²⁸ | -- | -- | 1,031 / 1,031 / 1,032 (-2.1%) | 0.465 / 0.465 / 0.465 ms | 1.030 / 1.037 / 1.020 ms | `4e987d6` |
| 2026-12-14 | Gate eye: hill at #513, 3 runs, same window (main `e35394b` 1,025 / 1,026 / 1,022; High 888 / 883 / 883, main `e35394b` 900 / 899 / 897)¹²⁸ | -- | -- | 1,008 / 1,007 / 1,014 (-1.7%) | 0.481 / 0.479 / 0.480 ms | 1.076 / 1.063 / 1.092 ms | `4e987d6` |
| 2026-12-14 | Gate eye: flight at #513, 3 runs, same window (main `e35394b` 3,654 / 3,681 / 3,742); 0 draws (High 3,271 / 3,284 / 3,234, main `e35394b` 2,853 / 2,824 / 2,869)¹²⁸ | 0 | far only | 4,326 / 3,983 / 4,118 (+11.9%) | 0.108 / 0.108 / 0.107 ms | 0.259 / 0.299 / 0.316 ms | `4e987d6` |
| 2026-12-14 | **Gate eye: ground** at #486 (a node below its place loses every depth tie, #380 amendment H), 3 runs alternating with main `e35394b`'s, the delta against main `e35394b` in the same window (1,052 / 1,053 / 1,053; `GATE: MET at Medium` each; High missed: 945 / 946 / 946, main `e35394b` 945 / 946 / 944); AC power, battery 100% and charged, no thermal warning recorded, no agents running¹²⁸ | -- | -- | 1,054 / 1,051 / 1,052 (-0.1%) | 0.459 / 0.459 / 0.459 ms | 1.043 / 1.062 / 1.065 ms | `b629141` |
| 2026-12-14 | Gate eye: hill at #486, 3 runs, same window (main `e35394b` 1,025 / 1,026 / 1,022; High 900 / 893 / 902, main `e35394b` 900 / 899 / 897)¹²⁸ | -- | -- | 1,023 / 1,023 / 1,022 (-0.2%) | 0.477 / 0.475 / 0.477 ms | 1.073 / 1.209 / 1.101 ms | `b629141` |
| 2026-12-14 | Gate eye: flight at #486, 3 runs, same window (main `e35394b` 3,654 / 3,681 / 3,742); 0 draws (High 2,880 / 2,837 / 2,845, main `e35394b` 2,853 / 2,824 / 2,869)¹²⁸ | 0 | far only | 3,628 / 3,708 / 3,750 (+0.7%) | 0.107 / 0.104 / 0.108 ms | 0.293 / 0.243 / 0.275 ms | `b629141` |
| 2026-12-14 | **Gate eye: ground** at #506 (a changed tree list is written in one copy, #392), 3 runs alternating with main `e35394b`'s, the delta against main `e35394b` in the same window (1,052 / 1,053 / 1,053; `GATE: MET at Medium` each; High missed: 948 / 946 / 947, main `e35394b` 945 / 946 / 944); AC power, battery 100% and charged, no thermal warning recorded, no agents running¹²⁸ | -- | -- | 1,051 / 1,055 / 1,051 (-0.2%) | 0.459 / 0.457 / 0.459 ms | 1.078 / 1.028 / 1.105 ms | `4f12a4d` |
| 2026-12-14 | Gate eye: hill at #506, 3 runs, same window (main `e35394b` 1,025 / 1,026 / 1,022; High 901 / 896 / 895, main `e35394b` 900 / 899 / 897)¹²⁸ | -- | -- | 1,025 / 1,026 / 1,024 (0.0%) | 0.475 / 0.476 / 0.474 ms | 1.094 / 1.088 / 1.071 ms | `4f12a4d` |
| 2026-12-14 | Gate eye: flight at #506, 3 runs, same window (main `e35394b` 3,654 / 3,681 / 3,742); 0 draws (High 2,813 / 2,838 / 2,897, main `e35394b` 2,853 / 2,824 / 2,869)¹²⁸ | 0 | far only | 3,772 / 3,666 / 3,717 (+1.0%) | 0.104 / 0.105 / 0.106 ms | 0.250 / 0.237 / 0.258 ms | `4f12a4d` |
| 2026-12-14 | **Gate eye: ground** at #484 (the cover pass, #423), 3 runs alternating with main `e35394b`'s, the delta against main `e35394b` in the same window (1,052 / 1,053 / 1,053; `GATE: MET at Medium` each; High missed: 945 / 944 / 945, main `e35394b` 945 / 946 / 944); AC power, battery 100% and charged, no thermal warning recorded, no agents running¹²⁸ | -- | -- | 1,051 / 1,042 / 1,049 (-0.4%) | 0.461 / 0.468 / 0.459 ms | 1.026 / 1.128 / 1.083 ms | `3f2b0f5` |
| 2026-12-14 | Gate eye: hill at #484, 3 runs, same window (main `e35394b` 1,025 / 1,026 / 1,022; High 898 / 898 / 896, main `e35394b` 900 / 899 / 897)¹²⁸ | -- | -- | 1,019 / 1,025 / 1,020 (-0.5%) | 0.478 / 0.474 / 0.477 ms | 1.091 / 1.125 / 1.083 ms | `3f2b0f5` |
| 2026-12-14 | Gate eye: flight at #484, 3 runs, same window (main `e35394b` 3,654 / 3,681 / 3,742); 0 draws (High 2,829 / 2,838 / 2,852, main `e35394b` 2,853 / 2,824 / 2,869)¹²⁸ | 0 | far only | 3,749 / 3,701 / 3,649 (+0.5%) | 0.106 / 0.104 / 0.106 ms | 0.261 / 0.242 / 0.261 ms | `3f2b0f5` |
| 2026-12-14 | **Gate eye: ground** at #510 (the far hole opens behind the voxels, #465), 3 runs alternating with main `5f3ec24`'s, the delta against main `5f3ec24` in the same window (1,051 / 1,052 / 1,050; `GATE: MET at Medium` each; High missed: 945 / 945 / 945, main `5f3ec24` 941 / 947 / 943); AC power, battery 100% and charged, no thermal warning recorded, no agents running¹²⁹ | -- | -- | 1,051 / 1,054 / 1,013 (0.0%) | 0.458 / 0.458 / 0.492 ms | 1.099 / 1.080 / 1.237 ms | `6a10fe6` |
| 2026-12-14 | Gate eye: hill at #510, 3 runs, same window (main `5f3ec24` 1,024 / 1,025 / 1,026; High 900 / 895 / 899, main `5f3ec24` 886 / 895 / 901)¹²⁹ | -- | -- | 1,023 / 1,022 / 1,024 (-0.2%) | 0.476 / 0.473 / 0.475 ms | 1.123 / 1.084 / 1.160 ms | `6a10fe6` |
| 2026-12-14 | Gate eye: flight at #510, 3 runs, same window (main `5f3ec24` 3,779 / 3,572 / 3,573); 0 draws (High 2,916 / 2,855 / 2,870, main `5f3ec24` 2,878 / 2,883 / 2,804)¹²⁹ | 0 | far only | 3,646 / 3,755 / 3,501 (+2.0%) | 0.104 / 0.105 / 0.103 ms | 0.238 / 0.252 / 0.247 ms | `6a10fe6` |
| 2026-12-15 | **Gate eye: ground** at the final tree (**block 3.0 wrap-up, all merged**, tree = `73f2ace`'s, the measured one: main with #506, #484, #513 and #510 together), 3 runs alternating with main `5f3ec24`'s, the delta against main `5f3ec24` in the same window (1,055 / 1,049 / 1,051; `GATE: MET at Medium` each; High missed: 924 / 927 / 930, main `5f3ec24` 943 / 947 / 945); AC power, battery 100% and charged, no thermal warning recorded, no agents running¹³⁰ | -- | -- | 1,032 / 1,030 / 1,034 (-1.8%) | 0.466 / 0.466 / 0.466 ms | 1.052 / 1.028 / 1.042 ms | `fc7d3bc` |
| 2026-12-15 | Gate eye: hill at the final tree, 3 runs, same window (main `5f3ec24` 1,022 / 1,025 / 1,023; High 886 / 883 / 887, main `5f3ec24` 898 / 899 / 898)¹³⁰ | -- | -- | 1,008 / 1,011 / 1,011 (-1.2%) | 0.478 / 0.481 / 0.479 ms | 1.081 / 1.080 / 1.208 ms | `fc7d3bc` |
| 2026-12-15 | Gate eye: flight at the final tree, 3 runs, same window (main `5f3ec24` 3,463 / 3,749 / 3,742); 0 draws (High 3,311 / 3,323 / 3,329, main `5f3ec24` 2,833 / 2,828 / 2,810)¹³⁰ | 0 | far only | 4,078 / 3,971 / 4,331 (+9.0%) | 0.106 / 0.111 / 0.107 ms | 0.311 / 0.278 / 0.258 ms | `fc7d3bc` |
| 2026-12-16 | **Gate eye: ground** with #512, #515, #516 and #517 together (a patch standing in, water to the horizon, the view under water, the soil's colour), 3 runs alternating with main `928d216`'s, the delta against main in the same window (1,020 / 1,023 / 1,028; `GATE: MET at Medium` each; High 927 / 928 / 928, main 926 / 925 / 927)¹³¹ | -- | -- | 1,030 / 1,031 / 1,030 (+0.7%) | 0.466 / 0.465 / 0.464 ms | 1.057 / 1.069 / 1.027 ms | `1408b7e` |
| 2026-12-16 | Gate eye: hill, the same build, 3 runs, same window (main `928d216` 1,007 / 1,005 / 1,005; High 882 / 881 / 882, main 883 / 879 / 886)¹³¹ | -- | -- | 1,007 / 1,005 / 1,009 (+0.2%) | 0.480 / 0.481 / 0.481 ms | 1.131 / 1.168 / 1.094 ms | `1408b7e` |
| 2026-12-16 | Gate eye: flight, the same build, 3 runs, same window (main `928d216` 4,130 / 4,150 / 4,243); 0 draws (High 3,270 / 3,303 / 3,283, main 3,332 / 3,254 / 3,291)¹³¹ | 0 | far only | 4,272 / 4,139 / 4,220 (+1.7%) | 0.106 / 0.106 / 0.108 ms | 0.250 / 0.292 / 0.262 ms | `1408b7e` |
| 2026-12-16 | **Gate eye: valley**, the first quiet runs at the eyes of ¹³³, 2 runs (**`GATE: NOT MET`** each, because of the peak; High 1,134 / 1,129, Low 1,303 / 1,301); AC power, battery 100% and charged, no thermal warning recorded, no agents running¹³⁵ | -- | -- | 1,213 / 1,210 | 0.390 / 0.391 ms | 0.888 / 0.847 ms | `09e1f41` |
| 2026-12-16 | Gate eye: pass, the same 2 runs (High 1,211 / 1,204, Low 1,476 / 1,470)¹³⁵ | -- | -- | 1,292 / 1,291 | 0.291 / 0.293 ms | 0.740 / 0.734 ms | `09e1f41` |
| 2026-12-16 | **Gate eye: peak, under the gate at every quality with the far terrain on**, the same 2 runs (High 735 / 731, Low 854 / 847; far terrain off 1,013 / 1,010)¹³⁵ | -- | -- | **757 / 760** | 0.677 / 0.678 ms | 1.533 / 1.507 ms | `09e1f41` |
| 2026-12-16 | Gate eye: flight, the same 2 runs; 0 draws (High 3,227 / 3,207, Low 4,175 / 4,140)¹³⁵ | 0 | far only | 4,338 / 4,033 | 0.112 / 0.108 ms | 0.195 / 0.165 ms | `09e1f41` |
| 2026-12-22 | #343, a player in water (swimming, drowning, the breath's bubbles): no row of its own; the rows of 2026-12-24 at `55d3730e` hold it. What a tick gains per player: at most 12 water queries for the box and 1 for the eye; nothing more is drawn while the breath is full, which is every frame of this bench | -- | -- | -- | -- | -- | `55d3730e` |
| 2026-12-24 | #347, running water in the renderer (`WATER_FLOW.md` L1 and L2), an eye over open sea: `cargo run --release -- --bench 64 --eye 2512,40,-2176 --gpu-timing on`, beside main (`64926875`) on the same machine, in turn, 2 runs each: **-1.1%**¹⁴³. No gate eye holds voxel water. A water fragment does some 18 scalar operations more and no sample more; a world where nothing runs still draws its water in one draw | 400/1380 nodes | -- | 1,296 / 1,292 (main 1,307 / 1,309) | 0.492 / 0.492 ms (main 0.483 / 0.483) | 0.839 / 0.846 ms (main 0.848 / 0.844) | `55d3730e` |
| 2026-12-24 | **Gate eye: valley**, the new land with its canyons and the hours of the day, 2 runs at noon and 2 at midnight in turn (**`GATE: MET at Low`** all four; at Medium the peak misses)¹⁴³ | -- | -- | noon 1,541 / 1,533, midnight 1,509 / 1,513 (**-1.7%**) | 0.421 / 0.425, 0.430 / 0.429 ms | 0.737 / 0.770, 0.790 / 0.746 ms | `55d3730e` |
| 2026-12-24 | Gate eye: pass, the same 4 runs¹⁴³ | -- | -- | noon 1,045 / 1,046, midnight 1,035 / 1,036 (-1.0%) | 0.492 / 0.493, 0.496 / 0.496 ms | 1.092 / 1.100, 1.092 / 1.096 ms | `55d3730e` |
| 2026-12-24 | **Gate eye: peak**, the same 4 runs: the tightest of the four, 0.9% over the gate¹⁴³ | -- | -- | noon 1,017 / 1,015, midnight 1,009 / 1,009 (-0.7%) | 0.491 / 0.493, 0.495 / 0.494 ms | 1.078 / 1.083, 1.098 / 1.079 ms | `55d3730e` |
| 2026-12-24 | Gate eye: flight, the same 4 runs; 0 draws¹⁴³ | 0 | far only | noon 4,197 / 4,148, midnight 4,011 / 4,007 (-3.9%) | 0.105 / 0.108, 0.110 / 0.110 ms | 0.285 / 0.354, 0.313 / 0.301 ms | `55d3730e` |
| 2026-12-24 | `--bench 64`, the whole region from above on the new land, 2 runs¹⁴³ | 1712/1714 nodes | -- | 438 / 438 | 1.486 / 1.485 ms | 3.115 / 3.177 ms | `55d3730e` |
| 2026-12-24 | #368, the gate itself: `cargo run --release -- --bench gate`, beside main (`58e1b241`) on the same machine: **no pair of its own was taken**; what main costs with this in it stands in the rows of 2026-12-26¹⁴⁸. It has no hour and so no sky; a corner that carries haze no longer works a colour out by its direction then, and a corner of a block reads its light from the frame's uniform where it worked it out | -- | -- | see ¹⁴⁸ | -- | -- | *(this PR)* |
| 2026-12-24 | #368, the sky at Low, by day and by night: `cargo run --release -- --bench gate --time 12:00 --far-quality low` and the same with `--time 00:00`, beside main (`58e1b241`) on the same machine: **pending (lead)**, because the Mac was in use. Low has no clouds unless they are chosen (`--sky clouds`). A pixel of sky is one sample of the finished sky where main has the haze's one colour; the clock stands still in this bench, so nothing of that sky is drawn anew (with it running a quarter of it at a time, whole every 0.3 s) | pending | pending | pending | pending | pending | *(this PR)* |
| 2026-12-24 | #346, water that runs in the game (`WATER_FLOW.md` S4 and S5): `cargo run --release -- --bench edits`, its `EDITS:` line beside main's (`aeb15090`) and its four `FLUIDS:` lines; and `--bench 64` beside main, where no water is touched and nothing should move: **pending (lead)**, because other agents were running on the Mac. On one of GitHub's Linux machines, which only says how the runs compare: a flood of a hundred springs 0.043 ms a tick, p99 0.197; a river's bank dug four times a second 0.091 ms, p99 1.1; dry ground 0.011 ms | pending | pending | pending | pending | pending | *(this PR)* |
| 2026-12-24 | **Gate eye: valley** with the light of blocks (#361, `LIGHT.md` steps 4 and 7), main `aeb15090` then the light `0eb051f0`, 2 runs each. Low: **`GATE`** missed by the peak, see the note¹⁴⁵ | -- | -- | Low 1,520 / 1,513 to 1,493 / 1,499 (-1.3%); High 1,422 / 1,422 to 1,399 / 1,407 (-1.3%) | -- | -- | *(this PR)* |
| 2026-12-24 | Gate eye: pass, the same runs¹⁴⁵ | -- | -- | Low 1,031 / 1,029 to 1,022 / 1,021 (-0.8%); High 1,003 / 1,009 to 997 / 999 (-0.8%) | -- | -- | *(this PR)* |
| 2026-12-24 | **Gate eye: peak**, the same runs: **under the gate at Low with the light**¹⁴⁵ | -- | -- | Low 1,001 / 1,001 to 993 / 993 (-0.8%); High 968 / 973 to 967 / 964 (-0.5%) | -- | -- | *(this PR)* |
| 2026-12-24 | Gate eye: flight, the same runs; the Low pair is not understood yet¹⁴⁵ | 0 | -- | Low 4,706 / 4,825 to 1,236 / 1,240 (-74%); High 4,615 / 4,603 to 4,500 / 4,575 (-1.6%) | -- | -- | *(this PR)* |
| 2026-12-25 | #366, lamps and the torch (`LIGHT.md` steps 9 and 10): `cargo run --release -- --bench gate`, beside main on the same machine: **no pair of its own was taken**; what main costs with this in it stands in the rows of 2026-12-26¹⁴⁸. No lamp is in its pictures, so nothing should move: what draws a block no lamp lights is the shader it was, to the byte, and a frame with no lamp and no torch in view binds and draws nothing more (`no_lamp_no_second_draw`, `no_torch_in_sight_no_draw`). With a torch in sight: one draw for all of them together, 40 triangles each, and one more bind and one more multi-draw for the nodes they light, at most the 27 chunks round each | -- | -- | see ¹⁴⁸ | -- | -- | *(this PR)* |
| 2026-12-26 | **Gate eye: valley** on the new land: running water, lamps, caves, canyon floors and mountains together, **on battery**, 2 runs. **`GATE` met at Low** at all four eyes¹⁴⁸ | 1,395 | 948,387 | High 1,513 / 1,527; Medium 1,596 / 1,596; Low 1,708 / 1,709 | High 0.424 / 0.420 ms; Low 0.382 / 0.382 ms | High 1.134 / 0.746 ms; Low 0.726 / 0.688 ms | `a7969658` |
| 2026-12-26 | Gate eye: pass, the same runs¹⁴⁸ | 1,390 | 1,059,952 | High 1,345 / 1,340; Medium 1,432 / 1,427; Low 1,614 / 1,616 | High 0.570 / 0.573 ms; Low 0.493 / 0.493 ms | High 1.093 / 1.066 ms; Low 0.972 / 0.975 ms | `a7969658` |
| 2026-12-26 | **Gate eye: peak**, the same runs: over the gate at Low, under it at Medium and High¹⁴⁸ | 1,685 | 1,335,690 | High 932 / 930; Medium 967 / 962; Low 1,072 / 1,072 | High 0.709 / 0.711 ms; Low 0.623 / 0.622 ms | High 1.203 / 1.192 ms; Low 1.061 / 1.048 ms | `a7969658` |
| 2026-12-26 | Gate eye: flight, the same runs: only far land and far trees in view¹⁴⁸ | 0 | 0 | High 3,116 / 3,119; Medium 4,352 / 4,327; Low 4,368 / 4,402 | High 0.150 / 0.150 ms; Low 0.107 / 0.106 ms | High 0.387 / 0.386 ms; Low 0.262 / 0.279 ms | `a7969658` |
| 2026-12-26 | **Gate eye: valley** at Low with the woods of all lands off and on (#365), **on battery**, one run each: a frame hands over the far trees in its view alone, of a near tree the faces toward the eye alone, and works the near trees' haze out at their corners, not at every pixel. **`GATE` met at Low with the lands on** at all four eyes¹⁴⁹ | off 1,395; on 1,795 | off 948,387; on 1,339,419 | off 2,617 (+53% on main `a7969658`); **on 2,043** (1,137 before, +80%) | off 0.248 ms; on 0.320 ms | off 0.518 ms; on 0.647 ms | `1faf39fa` |
| 2026-12-26 | Gate eye: pass, the same runs¹⁴⁹ | off 1,390; on 1,393 | off 1,059,952; on 1,086,603 | off 2,180 (+35%); **on 2,173** (1,408 before, +54%) | off 0.327 ms; on 0.343 ms | off 0.647 ms; on 0.732 ms | `1faf39fa` |
| 2026-12-26 | **Gate eye: peak**, the same runs: under the gate with the lands on before, 1.6 times it now¹⁴⁹ | 1,685 | off 1,335,690; on 1,375,405 | off 1,697 (+58%); **on 1,610** (986 before, +63%) | off 0.391 ms; on 0.409 ms | off 0.752 ms; on 0.768 ms | `1faf39fa` |
| 2026-12-26 | Gate eye: flight, the same runs: only far land, no tree in reach¹⁴⁹ | 0 | 0 | off 4,405 (the same); on 4,273 (4,289 before) | off 0.106 ms; on 0.110 ms | off 0.272 ms; on 0.286 ms | `1faf39fa` |

### Linux — Intel i7-8750H / NVIDIA GTX 1060 Max-Q Design (Vulkan)

| Date | Milestone / feature | Chunks | Tris | FPS | CPU/frame avg | CPU/frame p99 | Commit |
|---|---|---|---|---|---|---|---|
| 2026-09-11 | **Linux (Vulkan) baseline — first measured** [#36], radius 64, band ±2⁵⁴ | 3,138 | 912,964 | ~1,474 | 0.214 ms | 0.883 ms | `2ab5fb6` |
| 2026-09-15 | **Bench measures GPU/frame, draws, its own timed window** (cross-session review, package 1), radius 64⁵⁶ | 2,219 | 901,932 | ~1,970 | 0.272 ms | 0.957 ms | `401a9e5` |
| 2026-09-16 | Mesh fog from a plain 1/w varying + flat face index, not a `world_pos` varying (M3 regression fix), radius 64⁵⁹ | 2,219 | 901,932 | ~2,062 | 0.266 ms | 0.980 ms | `28564f8` |
| 2026-09-16 | Fog depth from `clip_pos.z`, zero varyings (recovers ⁵⁹'s M3 varying cost)⁶⁰ | 2,219 | 901,932 | ~1,940 | 0.274 ms | 1.021 ms | `dad0dd6` |
| 2026-09-17 | Radial fog + lighting as pipeline overrides, background rebuild on change (owner's decision from the ⁶⁰ research)⁶¹ | 2,219 | 901,932 | ~1,933 | 0.270 ms | 1.145 ms | `e4e676a` |
| 2026-09-26 | `main` after wgpu 30, creative mode, New World and the F1 gate, radius 64 (orbit)⁶³ | 2,219 | 901,932 (480,547 drawn) | ~2,049 | 0.362 ms | 1.080 ms | `ea67f2b` |
| 2026-09-26 | **Gate eye: ground** (y = 40), full view distance — the owner's criterion since today⁶³ | 1,940 | 819,928 (167,988 drawn) | ~2,380 | 0.266 ms | 0.797 ms | `ea67f2b` |
| 2026-09-26 | **Gate eye: hill** (y = 300), full view distance⁶³ | 869 | 436,690 (102,664 drawn) | ~3,439 | 0.173 ms | 0.687 ms | `ea67f2b` |
| 2026-09-26 | **Gate eye: flight** (y = 3,000) — nothing in view yet⁶³ | 0 | 0 | -- | -- | -- | `ea67f2b` |
| 2026-09-27 | **Gate eye: ground + far terrain (High, 262 km)** — F3c⁶⁵ | 1,940 | 819,928 voxel + 720,819 far drawn | ~1,610 | 0.340 ms | 1.018 ms | `41bdab0` |
| 2026-09-27 | **Gate eye: hill + far terrain (High)**⁶⁵ | 869 | 436,690 voxel + 727,521 far drawn | ~1,765 | 0.280 ms | 1.013 ms | `41bdab0` |
| 2026-09-27 | **Gate eye: flight + far terrain (High)** — sees something now⁶⁵ | 0 | 547,649 far drawn | ~2,435 | 0.167 ms | 0.734 ms | `41bdab0` |
| 2026-09-27 | **Gate eye: ground + far terrain, block-aggregate shading (F4, High)**⁷⁰ | 1,940 | 819,928 voxel + far | ~1,572 | 0.348 ms | 1.113 ms | `feat/far-aggregate-shading` |
| 2026-09-27 | **Gate eye: hill + far terrain, F4 (High)**⁷⁰ | 869 | 436,690 voxel + far | ~1,731 | 0.275 ms | 0.970 ms | `feat/far-aggregate-shading` |
| 2026-09-27 | **Gate eye: flight + far terrain, F4 (High)**⁷⁰ | 0 | far only | ~2,462 | 0.166 ms | 0.747 ms | `feat/far-aggregate-shading` |
| 2026-11-09 | `main` before the warm-up change: gate eye ground + far terrain (High), 200 warm-up frames⁷⁷ | 1,940 | 819,928 voxel + far | ~1,590 | 0.309 ms | 0.948 ms | `b8a8550` |
| 2026-11-09 | `main` before: gate eye hill + far terrain (High)⁷⁷ | 869 | 436,690 voxel + far | ~1,798 | 0.230 ms | 0.917 ms | `b8a8550` |
| 2026-11-09 | `main` before: gate eye flight + far terrain (High)⁷⁷ | 0 | far only | ~2,395 | 0.174 ms | 0.732 ms | `b8a8550` |
| 2026-11-09 | **The warm-up waits for steady clocks** (at least 200 frames and 1 s) — gate eye ground (High)⁷⁷ — M3: unmeasured | 1,940 | 819,928 voxel + far | ~1,618 (+1.7%) | **0.167 ms** (−46%) | 0.539 ms | `5b29370` |
| 2026-11-09 | The warm-up waits for steady clocks — gate eye hill (High)⁷⁷ — M3: unmeasured | 869 | 436,690 voxel + far | ~1,793 (−0.3%) | **0.147 ms** (−36%) | 0.548 ms | `5b29370` |
| 2026-11-09 | The warm-up waits for steady clocks — gate eye flight (High)⁷⁷ — M3: unmeasured | 0 | far only | ~2,439 (+1.8%) | **0.077 ms** (−56%) | 0.155 ms | `5b29370` |
| 2026-11-09 | **Face groups in `Face::DRAW_ORDER`** (D1) — gate eye ground (High): 1,055 draws for 592 nodes, was 1,325⁷⁸ — M3: unmeasured, Win: unmeasured | 1,940 | 819,928 voxel + far | ~1,622 (+0.1%) | 0.169 ms (within noise) | 0.762 ms | *(this PR)* |
| 2026-11-09 | Face groups in `DRAW_ORDER` (D1) — gate eye hill (High): 530 draws for 277 nodes, was 644⁷⁸ — M3: unmeasured, Win: unmeasured | 869 | 436,690 voxel + far | ~1,798 (+0.7%) | 0.159 ms (within noise) | 0.509 ms | *(this PR)* |
| 2026-11-10 | **Coarse cells one block tall** (R1b+R1c, #327) — gate eye ground (High): 259,850 voxel triangles drawn, was 165,711⁸⁴ — M3: unmeasured, Win: unmeasured | 1,940 | 819,928 voxel + far | ~1,429 (−9.5%) | 0.180 ms (+0.006) | -- | `79ceb55` |
| 2026-11-10 | R1b+R1c — gate eye hill (High): 196,619 drawn, was 99,170⁸⁴ — M3: unmeasured, Win: unmeasured | 869 | 436,690 voxel + far | ~1,548 (−11.7%) | -- | -- | `79ceb55` |
| 2026-11-10 | R1b+R1c — gate eye flight (High)⁸⁴ — M3: unmeasured, Win: unmeasured | 0 | far only | ~2,417 (−0.7%) | -- | -- | `79ceb55` |
| 2026-11-10 | **Circular rings for the split** (R3a, #327) — gate eye ground (High): 836 draws and 213,381 voxel triangles, were 1,046 and 259,850⁸⁵ — M3: unmeasured, Win: unmeasured | 1,940 | 819,928 voxel + far | ~1,504 (+5.0%) | **0.172 ms** (−4.2%) | -- | `ae87b22` |
| 2026-11-10 | R3a — gate eye hill (High): 446 draws, 160,291 triangles, were 530 and 196,619⁸⁵ — M3: unmeasured, Win: unmeasured | 869 | 436,690 voxel + far | ~1,624 (+4.8%) | **0.162 ms** (−4.4%) | -- | `ae87b22` |
| 2026-11-10 | **Trees beyond the first ring** (R2, #332) — gate eye ground (High), best runs⁸⁶ — M3: unmeasured, Win: unmeasured | 1,940 | 213,381 voxel + trees | ~1,444 | 0.209 ms (+0.039) | -- | *(this PR)* |
| 2026-11-10 | R2 — gate eye hill (High)⁸⁶ — M3: unmeasured, Win: unmeasured | 869 | 160,291 voxel + trees | ~1,560 (−4.4%) | 0.198 ms (+0.038) | -- | *(this PR)* |
| 2026-12-02 | **Gate eye: ground** at #460 -- #471's re-run on the laptop after its 2026-12-02 break¹¹⁵, the same pinned binaries as 2026-12-01, 4 runs (main `f04cf85` in turn: 1,452 / 1,464 / 1,465 / 1,456)¹¹⁶ | -- | -- | 1,444 / 1,464 / 1,447 / 1,460 (−0.4%) | 0.291-0.296 ms | 0.572-0.865 ms | `0b4027b` |
| 2026-12-02 | Gate eye: hill at #460, the same runs (main 1,517 / 1,516 / 1,526 / 1,532)¹¹⁶ | -- | -- | 1,517 / 1,516 / 1,507 / 1,527 (−0.4%) | 0.253-0.260 ms | 0.352-0.478 ms | `0b4027b` |
| 2026-12-02 | **Gate eye: flight** at #460, the same runs; 0 draws (main 2,637 / 2,607 / 2,618 / 2,690). 2026-12-01's −23% does not reproduce¹¹⁶ | 0 | far only | 2,620 / 2,612 / 2,621 / 2,636 (−0.6%) | 0.152-0.173 ms | 0.195-0.345 ms | `0b4027b` |
| 2026-12-02 | Gate eye: ground at main, the same runs; −5.9% against `f04cf85`, the far trees of #449 (footnote ¹¹³)¹¹⁶ | -- | -- | 1,386 / 1,371 / 1,368 / 1,369 | 0.300-0.303 ms | 0.810-0.911 ms | `518cfbd` |
| 2026-12-02 | Gate eye: hill at main, the same runs; −5.7% against `f04cf85`¹¹⁶ | -- | -- | 1,435 / 1,434 / 1,438 / 1,436 | 0.251-0.262 ms | 0.449-0.533 ms | `518cfbd` |
| 2026-12-02 | Gate eye: flight at main, the same runs; 0 draws¹¹⁶ | 0 | far only | 2,636 / 2,597 / 2,634 / 2,624 (−0.6%) | 0.157-0.160 ms | 0.291-0.304 ms | `518cfbd` |
| 2026-12-16 | **Gate eye: ground** at main with the whole of block 3.0, 4 runs, taken with #392's comparison¹³² | -- | -- | 1,370 / 1,348 / 1,361 / 1,347 (−1.1%, another day) | 0.289-0.301 ms | -- | `928d216` |
| 2026-12-16 | Gate eye: hill, the same runs¹³² | -- | -- | 1,428 / 1,422 / 1,422 / 1,423 (−0.9%) | 0.266-0.267 ms | -- | `928d216` |
| 2026-12-16 | Gate eye: flight, the same runs; 0 draws¹³² | 0 | far only | 2,611 / 2,638 / 2,606 / 2,616 (−0.6%) | 0.154-0.158 ms | -- | `928d216` |

¹ FPS at this scene is submit-bound and noisy. 4 back-to-back runs on `7a249d2`
climbed **monotonically 9,732 → 10,471 → 11,719 → 13,657 FPS** — not random
scatter but CPU/GPU clock ramp: the 200-frame warmup (~20 ms at these rates) ends
long before boost clocks settle, and each launch inherits a warmer GPU from the
last, so successive runs aren't independent samples. CPU/frame stayed tight at
0.065–0.083 ms throughout. The M3 foundation is behaviour-unchanged (same
137-chunk scene), so this is a same-scene re-baseline, not a real speedup; treat
CPU/frame as the comparable number, and take first-run-after-idle FPS over a
warmed-up burst when comparing across features.

³ **M3.5 Step 1 — draw-call collapse.** Same 1,349-chunk scene, same machine,
measured back-to-back on `8b5467e` (one draw call per chunk) vs `41e38f5` (all
geometry in a shared arena, drawn with **one** `multi_draw_indexed_indirect`). The
draw list goes from ~1,349 submits to a single indirect one, so the per-frame CPU
submit cost drops **0.317 → 0.199 ms (~37%)** — the reliable signal here — and FPS
rises ~2,860 → ~3,330 (3 runs each spanned 2,856–2,871 and 3,230–3,421). CPU/frame
is now dominated by the CPU frustum cull (still ~1,322 AABB tests/frame writing the
indirect list), which is exactly what **#28** moves onto the GPU next. Both figures
are tight (±<1% and ±~3%) because the scene is bound by real work, not pipeline
noise. The arena's high-water mark on this scene is 435k/4M vertices and 653k/6M
indices — ample headroom, negligible fragmentation.

⁴ **Ambient occlusion — a visual feature, not a perf one.** Baking per-vertex AO
means AO-varying cells can no longer greedy-merge, so the same 1,349-chunk scene
goes **217,550 → 361,326 triangles (~+66%)** and vertices grow 24→28 bytes. The
frame is now **GPU-bound** on that heavier mesh, so FPS drops ~3,330 → ~1,900 (3
runs 1,849–1,940) — still ~1.9× the 1000-FPS gate. CPU/frame rises to ~0.36 ms too,
but that's mostly back-pressure (the CPU stalls in `submit` once the GPU is the
bottleneck), not extra CPU work. A worthwhile trade for the depth AO adds; triangle
count is a lever LOD (#37–#40) and denser-mesh optimizations can pull back later.

⁵ **Distance LOD — render distance for cheap.** Each chunk is now meshed at a LOD
chosen by its distance from the camera (`streaming::lod_for`), so at radius 12 most
chunks are coarse: **361,326 → 46,920 triangles (~87% fewer)** and FPS jumps ~1,900
→ ~8,500. The real point is scaling — with LOD the same M3 sustains far larger
radii (via `--bench <radius>`):

| radius | chunks | tris | FPS | CPU/frame |
|---|---|---|---|---|
| 12 | 1,182 | 46,920 | ~8,500 | 0.083 ms |
| 24 | 3,627 | — | ~5,900 | 0.149 ms |
| 32 | 6,094 | — | ~3,685 | 0.234 ms |

Radius 32 draws **5× the chunks** of the full-res radius-12 scene yet still runs
~2× faster than it did (~1,900 FPS). Chunk count dips vs full-res (1,349 → 1,182 at
r12) because majority-downsampling drops sparse far features. LOD boundaries show
small cracks for now — seam fixing is #40.

⁶ **LOD retuned for looks.** The first pass coarsened after 3 chunks (48 blocks),
so detail visibly popped up close. Reworked so the whole 12-chunk (192-block) core
stays full-resolution and LOD only kicks in beyond it, with STREAM_RADIUS pushed to
28 (448-block horizon) for the rings to fill. This row is the live-representative
scene (radius 28): 6,561 chunks / 539k tris at ~1,450 FPS on M3 — heavier than the
aggressive-LOD row above (the core is now genuinely full-res), still above the gate,
and the detailed core follows the camera so nearby pop-in is gone.

⁷ **Architecture Rule 2, measured as flat.** The world's edit overlay moved from a
global `OnceLock<RwLock<HashMap>>` to owned data on a `World` value, with meshing
jobs carrying an `Arc<World>` snapshot instead of workers reading shared state.
Compared same-machine, back-to-back, against `a4de4b3` rather than against the
older row (which was recorded on a different day): baseline **0.375 / 0.383 /
0.364 ms** (mean 0.374) vs **0.388 / 0.389 / 0.388 ms** (mean 0.388) — +3.7%, at
the edge of this machine's run-to-run band, and the bench's per-frame loop does
not touch `World` at all (it is read once at scene construction). Recorded as
flat; the row exists so the claim is checkable rather than asserted.

⁸ **One render path, and the noise question settled.** The window, `--bench` and
`--screenshot` had three separate copies of pipeline + camera + depth + render
pass; they now all call `SceneRenderer::encode_scene`. Runs: **0.374 / 0.381 /
0.361 ms** (mean 0.372) — level with the `a4de4b3` baseline (mean 0.374) and
*below* the row above, which retroactively confirms that row's +3.7% was
run-to-run noise rather than a cost of owning world state. The bench gained a
function call per frame and lost nothing else.

⁹ **Boundaries cost nothing.** World, camera, input handling and block editing
moved off `Renderer` into `app::Game`; the renderer now receives what it draws.
Runs: **0.362 / 0.359 / 0.362 ms** (mean 0.361) — the best of the refactor
series and level with the `a4de4b3` baseline (0.374). Passing two references per
frame instead of reading owned fields is free, which is worth recording: the
architecture work has now been measured four times and has not cost a
millisecond. All of `scripts/check-architecture.sh` and
`scripts/check-single-render-path.sh` pass, and both are required CI checks as
of this commit.

¹⁰ **Determinism is free here.** `ChunkArena.slots` moved from `HashMap` to
`BTreeMap` so the per-frame indirect draw list is built in `ChunkCoord` order
(#81). The concern was that this is a hot loop — ~1,349 entries iterated every
frame — and `BTreeMap` iteration is pointer-chasing where `HashMap` is not.
Measured same-machine A/B: baseline **0.365 / 0.365 / 0.367** (median 0.365) vs
**0.360 / 0.367 / 0.364 / 0.375 / 0.364 / 0.364** (median 0.364). No measurable
cost — the iteration is trivial next to the frustum test and the buffer write.
Two early branch samples of 0.374/0.397 were thermal outliers, which is why nine
runs were taken rather than three; a 3-sample read here would have reported a
false 3% regression.

² **First meaningful FPS number.** The streaming renderer measures a ~1,350-chunk
region (10× the old grid), which pushes the frame into being **CPU-submit-bound**:
one draw call per chunk (~1,322 drawn after culling) dominates at ~0.5 ms/frame.
Because it's now bound by real work rather than pipeline overhead, FPS is far
tighter — 4 runs spanned **1,836–2,082 FPS** (±~6% vs the ±40% of the 137-chunk
rows). This is *not* comparable to the rows above (different, much heavier scene) —
it's the new baseline to optimize down from. The obvious next lever is the draw-call
count: batching chunks into fewer draws (instanced / indirect / GPU-driven) should
move this number, and it'll show up right here.

¹¹ **The radius-64 baseline (issue #89) — the gate is red, and now for a legible
reason.** `PHASE1_ARCHITECTURE.md` §2 derived its whole design budget from
radius-12 numbers and flagged its triangle ceiling as an estimate; nobody had
run `--bench 64` before this. It does not hang or crash — it settles in ~1s and
prints a `SUMMARY:` line — but it exposes exactly the resource §2 predicted
would run out first: **`MAX_DRAWS` (16,384), not vertex/index memory.** The
region streams **25,131** resident chunks (762,516 triangles, 1,525,032
vertices, 2,287,548 indices — comfortably inside the 4M-vertex/6M-index arena),
but `ChunkArena::prepare` caps the per-frame visible set at `MAX_DRAWS`, so
every measured frame draws exactly **16,384/25,131** chunks and the rest are
silently dropped from whichever frame's visible set overflows first (now
reported explicitly — see `ArenaUsage::exhausted` in
`crates/render/src/arena.rs`, added in this PR). FPS lands right on the 1000
line and swings with it: 9 back-to-back runs spanned **986–1,006 FPS** (median
996) while CPU/frame stayed tight at 0.710–0.719 ms (mean 0.715) — the familiar
submit-bound noise pattern (see¹), not a real margin either way. **Gate: NOT
MET**, and per this issue's scope, this PR does not attempt to raise it — it
measures and reports. §6's design already anticipated this: today's per-chunk
draws (one draw per resident chunk) cannot reach the ≤~2,000-draw radius-64
budget no matter how far LOD downsamples triangle counts, because draw count
scales with chunk count, not triangle count. 25,131 resident chunks is **~12.6×**
that budget; block 1.10's region node tree (one draw per 2^L³-chunk node) is
what's meant to close this gap, not this block. The CI smoke test added in this
PR (`crates/world/tests/radius_64_smoke.rs`) reproduces the same streamed
region without a GPU and asserts it settles within a 120s bound and stays under
the arena's vertex/index capacities — the substitute for the perf gate on
GPU-less CI runners, per this issue's design decisions.

¹² **`BlockId` + palette compression — memory down ~94%, one-time generation up
~5-6×, draw path untouched.** `Chunk` moved from one `bool` per voxel (a flat
4096-byte `Vec<bool>`, allocated for *every* chunk regardless of content) to
`ChunkStorage`: `Uniform(BlockId)` with no allocation at all, or `Palette` — a
small id table plus a packed index per voxel at the narrowest width that fits
(1/2/4/8/16 bits). This row's scene is bit-for-bit the same geometry as the
row above (25,131 chunks, 762,516 triangles, identical golden images) because
representation is orthogonal to what gets drawn — so **FPS and CPU/frame are
unchanged** (~991 FPS / 0.720 ms vs ~996 FPS / 0.715 ms, within the same
noise band as¹) — this row only touches the one-time region-build step
(`World::chunk_at` → `Chunk::from_fn`), not the per-frame draw loop.

**Memory, measured directly** over the radius-64 region's 49,923 candidate
chunk coordinates: 26,833 stay `Uniform` (**0 bytes** each — mostly the fully-
air chunks above the terrain, plus fully-solid ones fully underground) and
23,090 promote to `Palette` (516 bytes each at 1-bit packing — 2 distinct ids
in phase 1). Total chunk-storage bytes: **11.9 MB, down from 195 MB** the old
flat representation would have cost for the same set (**94.2% reduction**) —
this is exactly the radius-64 memory budget `docs/PHASE1_ARCHITECTURE.md` §2/§4
named this block as load-bearing for.

**Generation time, measured directly** (`Chunk::from_fn`/`from_solid_fn` alone,
same real terrain closure, no meshing): **old ~70-95 ms → new ~420 ms** for the
same 49,923 chunks (~5-6×). Root cause, found by splitting the pipeline: it is
*not* the palette bookkeeping itself (a synthetic worst case — every one of
4096 cells a new value — costs only ~10 µs/chunk, ~480 ms total for all 49,923).
The first version of this routed every cell through the promote/repack state
machine (`ChunkStorage::set`) even for a chunk that never leaves `Uniform`,
which cost **10×** on its own (fixed by splitting `set` into a tiny `#[inline]`
fast path and an `#[inline(never)]` cold path — a large function with a rare
slow branch was silently blocking inlining of the common no-op case). The
remaining ~5-6× came from routing the *sampling* loop itself (which calls back
into real worldgen — trig, not free) through that same per-cell state machine;
restructuring `Chunk::from_fn` to sample into a flat buffer first and build the
final `ChunkStorage` in one pass (`ChunkStorage::from_ids`, no incremental
promotion/repack) let the sampling loop optimise the same way the old flat
`Vec<bool>` fill did — isolated, it now costs ~97 ms, matching the old
baseline. What's left is genuinely the palette-building pass, paid once per
chunk at load time, not per frame: the CI smoke test (`radius_64_smoke.rs`)
settles in ~1.3-1.4 s (was ~250-270 ms), still under 1% of its 120 s bound.
This block's scope was the representation change, not chasing generation speed
further; a future block is free to revisit if chunk-load time becomes the
binding cost somewhere.

¹³ **Superseded by¹⁴ — the mechanism this footnote describes did not survive
CI.** These two rows were measured against a real commit in this PR's history
that requested `wgpu::Features::INDIRECT_FIRST_INSTANCE` and used
`@builtin(instance_index)` to look up each chunk's world origin, which worked
correctly *on this M3* — the numbers below are honest measurements of that
build, not fabricated. What turned out not to hold up is the "confirmed on
both backends" claim: CI later found `multi_draw_indexed_indirect` +
`first_instance` broken on Windows' software DX12 adapter, and the
`draw_indexed` fallback broken on macOS CI's own *virtualized* Metal adapter
(not the same thing as this real M3) — see `docs/PHASE1_ARCHITECTURE.md` §5.3
for the full investigation. The rows are kept rather than deleted, per this
file's own rule of recording the trend rather than only the final state; the
commit they were measured against was never merged, so there's nothing to look
up for the hash. Superseded by the vertex-embedded `node_index` rows below,
which is the actual shipped mechanism.

**Packed vertex + texture array (issue #43) — smaller and faster at radius
12, slower at radius 64, and both are real.** `Vertex` moved from
`position: [f32;3], normal: [f32;3], ao: f32` (28 bytes, world-space) to two
packed `u32`s (8 bytes, node-local — `docs/PHASE1_ARCHITECTURE.md` §5.2): a
**71% cut in vertex bytes**, and at the arena's fixed 4M-vertex capacity that's
the §2 budget itself — 112 MB down to the targeted **32 MB**. Placing a chunk
moved from a CPU-side `Mesh::translate` to a GPU-side per-node origin add,
read via `@builtin(instance_index)` off each draw's `first_instance`
(`INDIRECT_FIRST_INSTANCE`). Worked immediately on Metal; the first Windows
CI run showed every chunk piled at one origin (`first_instance` silently
ignored) because the feature was never in `required_features` at device
creation -- `docs/PHASE1_ARCHITECTURE.md` §5.3 has the full story. One-line
fix (request `INDIRECT_FIRST_INSTANCE` explicitly), confirmed on both
backends afterward by golden images matching their reference **exactly**
(0.0000% differing pixels; a wrong node index shows geometry at the wrong
world position, not just a colour difference, so this is a real correctness
check, not a coincidence). The fragment shader also gained a real
`texture_2d_array` sample, replacing the flat green constant.

Two real, opposite deltas, both measured back-to-back on identical scenes:

- **Radius 12** (1,349 chunks, 361,326 tris) — **faster**: ~1,865 → ~2,050
  FPS, CPU/frame **0.364 → 0.328 ms (-10%)**, against the last radius-12 row
  (footnote 10). Smaller vertices mean less GPU vertex-fetch bandwidth, and at
  this scene size that's the effect that shows up.
- **Radius 64** (25,131 chunks, 762,516 tris, still `MAX_DRAWS`-capped per
  #89) — **slower**: ~991 → ~728 FPS, CPU/frame **0.720 → 1.317 ms (+83%)**,
  against the previous row. The believable cause: at radius 64 the camera
  frame is essentially wall-to-wall geometry, so the fragment shader runs on
  close to every pixel of a 1920×1080 frame, and it now does a real texture
  fetch instead of a flat multiply -- work that was simply absent before.
  Vertex bandwidth improved at both scales; fragment cost is new at both
  scales, but only dominates once pixel coverage is this high.

The gate was already **NOT MET** at radius 64 before this PR (see the block-
1.0 baseline); it's still not met, with a wider margin. That's not something
this block was scoped to fix — texturing has to sample *something* once it's
real (per-face material selection is #44, next), and 1.10's region node tree
is what's actually meant to close radius 64's draw-count gap (§6). Recorded
here so the fragment-side cost is a data point on the table rather than a
surprise discovered later: worth a profiler pass if it's still the binding
constraint once #44/#55 land real art and 1.10 changes what "resident
geometry" means.

¹⁴ **The node_index-in-vertex fallback (§5.3) — the mechanism that actually
shipped, and it measures faster than the abandoned one at both scales.**
`Vertex` grew a third packed `u32` (12 bytes total, not the 8 or the
originally-hoped-for 10 — WebGPU requires a 4-byte-aligned stride, so a 16-bit
node index costs a full word) carrying the arena `node_index` directly,
resolved in `mesh.wgsl` as a plain vertex read instead of any
instance-indexing mechanism. `first_instance` is now always `0` and the
`draw_indexed` fallback's instance range is always `0..1` — both kept only
because `multi_draw_indexed_indirect` is still worth having for collapsing
draw calls, independent of how a vertex finds its origin.

Three back-to-back runs each, same M3, same scenes as¹³:

| radius | FPS (3 runs) | CPU/frame avg (3 runs) |
|---|---|---|
| 12 | 2,436 / 2,476 / 2,481 | 0.273 / 0.276 / 0.271 ms |
| 64 | 1,017 / 1,012 / 1,019 | 0.698 / 0.696 / 0.698 ms |

Both tighter and faster than¹³'s numbers: radius 12 **0.328 → ~0.273 ms
(-17%)**, radius 64 **1.317 → ~0.697 ms (-47%)**. This is a real change (the
band is tight — ±2% at both scales — not overlapping noise), but the two
builds differ in more than just the origin-lookup mechanism (¹³'s build
requested `INDIRECT_FIRST_INSTANCE`, wrote `first_instance` per draw, and was
measured in an earlier session at a different thermal/clock state), so the
full mechanism is not isolated here — recorded honestly as "faster, cause not
fully separated" rather than attributed to a specific saving. What *is* clear:
moving `node_index` into vertex data was not a performance tax for the
correctness it buys — if anything the opposite showed up. Vertex memory is
48 MB at the fixed 4M-vertex capacity (§2), not the 32 MB originally targeted;
that budget was never the binding constraint at any measured scene (draws
are), so the deviation is paid for without a measured cost.

¹⁵ **Per-face material appearance (issue #44) — flat within noise, as
expected.** The mesher now resolves each quad's texture via
`registry.texture_for_face(block, face)` instead of one name per block id, and
the shader is unchanged (still one `texture_2d_array` sample per fragment,
just now reading a layer that can vary by face instead of only by block). The
extra work is a `HashMap` lookup plus a six-way match, paid once per quad at
mesh-build time on a worker thread -- not in the per-frame draw path this
table measures -- so no shift was expected, and none showed up: radius 12
**0.273 → 0.275 ms** and radius 64 **0.697 → 0.707 ms**, both inside the
run-to-run noise band established in¹⁴ (±2%). Recorded to keep the "every
feature is measured" rule honest, not because a delta was anticipated.

**A real, pre-existing bug surfaced by this block, not introduced by it:**
`World::chunk_at` filled every solid voxel with the hardcoded constant
`BlockId::STONE` (`BlockId(1)`), left over from before the block registry
existed (block 1.3, issue #54). Block ids are assigned by sorted material
name (§3.4) -- and in the real `assets/blocks` registry, `"cubara:grass"`
sorts before `"cubara:soil"` and `"cubara:stone"`, so id 1 is actually
**grass**, not stone. Block 1.4a's single-texture-per-block-id resolution
couldn't reveal this (every face of "id 1" got grass's *top* texture
uniformly, which read as an oddly-olive but otherwise unremarkable flat
colour); per-face resolution immediately did, because grass is a `Sided`
material -- the terrain rendered with a visibly mottled tan/blue pattern
where AO-darkened slopes happened to pick up `grass_side`'s blue-ish
placeholder colour depending on which of the six directions each quad faced.
Fixed by having `World::chunk_at` take its solid id as a parameter
(`chunk_at(coord, solid: BlockId)`), resolved by the caller from its actual
loaded registry (`registry.id_of("cubara:stone")`) instead of a hardcoded
number -- consistent with §3.4's own rule that consumers must never assume a
specific numeric id. `terrain.png` and `materials.png` are both re-blessed:
`terrain.png` because the whole scene is stone and now correctly renders
stone's tan-gold placeholder colour instead of grass's olive one everywhere;
`materials.png` because its grass chunk (which *was* the real `cubara:grass`
id, resolved by name, not the buggy constant) now shows a visibly different
colour on its side face (`grass_side`, blue-ish) than its top
(`grass_top`, olive) -- the actual point of this block, now visible in the
reference image. Both changes were inspected by eye before blessing.

**Why the golden coverage stops at top vs. side, not top vs. side vs.
bottom in one frame:** top and bottom are opposite faces of a convex block,
so no single camera position can ever see both at once, with or without a
custom camera -- back-face culling removes whichever one faces away. Proving
the bottom resolves correctly needed a deterministic check instead of a
screenshot: `cubara_voxel::voxel::tests::sided_material_gives_each_face_its_own_layer`
meshes an isolated `Sided` block and asserts each of the six emitted quads'
`tex_layer` against the exact face it should carry (`PosY` → top, `NegY` →
bottom, the four horizontal directions → side) -- strictly more precise than
a pixel-diff against a flat placeholder colour could be, and it doesn't need
a new camera-override mechanism in the shared headless render path to get
there.

¹⁶ **Real art and depth-layered terrain (issue #55) — slower, and it's the
same cause as footnote 4's AO jump: more triangles, not more expensive
ones.** Two independent changes land together: `materials::build` loads the
four real 16×16 PNGs from `assets/textures/` instead of a flat placeholder
colour per name, and `World::chunk_at` stamps unedited terrain by depth
below the surface (`cubara:grass` at the surface, `cubara:soil` for
`SOIL_DEPTH` (3) blocks under it, `cubara:stone` below that) instead of one
material everywhere. The first is texture-sampling cost, unchanged in shape
from block 1.4b (still one `texture_2d_array` sample per fragment); the
second is what actually moves the numbers, because `MaskCell` merge
equality already requires the same block id (block 1.4a), so a
material-layer boundary splits a greedy-merged quad exactly like an AO
discontinuity does. Radius 12: **361,326 → 439,816 triangles (+22%)**,
FPS ~2,452 → ~2,012, CPU/frame **0.275 → 0.329 ms (+20%)** -- proportional
to the triangle increase, not a new per-triangle cost. Radius 64: **762,516
→ 899,840 triangles (+18%)**, FPS ~1,016 → ~877 (dropping the bench's
generic 1000-FPS tag to NOT MET, which is not the same thing as the formal
radius-64 exit gate from issue #89 -- that gate is bound by `MAX_DRAWS`, was
already NOT MET before this row, and stays exactly as NOT MET, unmoved by a
triangle-count change), CPU/frame **0.697 → 0.821 ms (+18%)**. Both deltas
track their triangle-count deltas closely, which is the tell that this is
real layered geometry doing real work, not a regression to chase.

`assets/textures/{stone,soil,grass_top,grass_side}.png` are original,
procedurally-generated 16×16 pixel art authored for this PR -- not traced,
recoloured, or sampled from any existing game (`REQUIREMENTS.md` #6). See
the PR description for how they were made.

¹⁷ **Seeded noise terrain with caves (issue #48) — flat-to-slightly-faster at
both scales, and a real generation-time regression found and fixed along
the way.** `World`'s terrain moved from a fixed, unseeded sin/cos formula to
`WorldGen`: a seeded 2D height field (fractal value noise, §8) for the
surface, plus a second 3D noise field subtracted from density for caves
(§8.3) -- caves are what block 1.0's own §2 flagged as the thing that would
make the radius-64 gate honest, since a smooth heightmap flatters the
renderer.

**Render-side numbers, back-to-back against the previous row:** radius 12
1,349 → 1,282 chunks (caves hollow some fully-underground chunks down to
nothing), 439,816 → 424,352 triangles (net *fewer*, despite caves adding
wall geometry -- fewer solid chunks overall dominates), FPS ~2,012 → ~2,224,
CPU/frame **0.329 → 0.302 ms**. Radius 64: 25,131 → 26,789 chunks (opposite
direction here -- caves carve internal surfaces into chunks that were
previously fully enclosed and had nothing to mesh, so more chunks now have
*some* visible geometry even though fewer are solid throughout), 899,840 →
890,774 triangles (about flat), FPS ~877 → ~891, CPU/frame **0.821 → 0.780
ms**. Both scenes are within normal run-to-run noise of "unchanged" -- caves
redistribute where geometry is, they don't add a large net amount of it at
these radii, so this isn't the "expected to cost" delta the issue's own
"Done when" checklist anticipated. Recorded anyway, honestly, rather than
assumed.

**Where the real cost showed up instead: generation time, not render time.**
The CI-facing regression guard for this (`crates/world/tests/
radius_64_smoke.rs`, issue #89 -- a debug-build, GPU-less scan of a
radius-64 region, budgeted at 120s) went from finishing in ~1.3-1.4s to not
finishing in 120s at all once real per-voxel noise sampling replaced three
`sin`/`cos` calls per column. Root-caused to two stacked, fixable causes,
not a fundamental cost of noise-based terrain:

1. **Redundant work**: the naive per-voxel implementation computed
   `surface_height` (an expensive multi-octave 2D noise sample) up to twice
   per voxel -- once for `density`, once for material selection -- 8,192
   calls per chunk for what is only ever 256 *distinct* values (one per
   `(x, z)` column). Fixed by having `WorldGen::generate` precompute the
   16×16 column grid once and thread it through.
2. **Unnecessary work**: cave noise (three octaves of 3D value noise, 8
   hashed lattice corners each -- by far the most expensive term) was
   sampled for every voxel, including the roughly half of any region that's
   plainly above the terrain surface already. Caves only ever *subtract*
   from density, so they can never turn an already-air cell solid --
   `density_at` now returns early for those cells without touching the cave
   field at all.

Those two together, measured in isolation before any other change: smoke
test still did not finish in 120s (reached further, but not all the way).
The remaining gap was closed by tuning `CAVE_OCTAVES` down from 3 to 1 --
one octave of 3D value noise still reads as real, organic-looking caves
(see the `cave_mouth` golden and `terrain.png`, both of which now show
visible cave openings), just cheaper per sample. With both fixes and the
octave reduction: the smoke test settled in **~87s locally** (M3, debug
build) -- read as real headroom under the 120s budget, and it was, *for
this machine*.

**It wasn't enough on either CI runner.** First CI push: both macOS and
Windows timed out at exactly 120s, ~40-41k/49,923 coordinates scanned on
each -- consistent, not a flake, and both runners were measurably slower
than the M3 for this workload (a software/virtualized-adapter story similar
to block 1.4a's, this time about raw CPU rather than GPU). Squeezing more
out of the noise itself (fewer octaves, cheaper hashing) was the wrong next
lever: it trades further into visual quality for a machine-speed problem,
not an algorithmic one. The actual fix was making the *smoke test* use more
than one core: it was scanning its 49,923 coordinates on a single thread,
which is not how the live game generates terrain at all (that's a worker
pool, `cubara_render::mesher::MeshPool`, specifically so streaming doesn't
block a frame) -- the single-threaded scan was measuring a workload shape
nothing downstream of it actually has. Splitting the same scan across
`std::thread::available_parallelism()` workers, each generating + meshing
its own slice against its own `World` (no coordination needed at all, by
§8.1's own pure-function contract), took the local M3 time from ~87s to
**~19.5s** (6-way parallel, 607% CPU) -- comfortable headroom even against
a CI runner meaningfully slower per core, and a more honest measurement of
what the smoke test is supposed to be a stand-in for.

¹⁸ **Fixed-timestep tick loop and world RNG (issue #57) — render path
untouched, numbers recorded for the trend anyway.** This block added
`cubara-sim` (`Sim`/`Player`/`WorldRng`/`InputFrame`) and replaced
`cubara-render`'s `FlyCamera` with a data-only `CameraPose`; nothing in it
changes geometry, meshing, or the draw path, so chunks and triangles are
identical to the previous row (same seed, same radius). FPS/CPU moved
within normal small-scene noise (radius 12: ~2,224 → ~2,014 FPS, 0.302 →
0.313 ms; radius 64: ~891 → ~903 FPS, 0.780 → 0.783 ms) -- consistent with
"unchanged," not a regression signal.

¹⁹ **Player AABB collision, gravity and walking (issue #53) — another
render-path-untouched block.** Added a swept-AABB-vs-voxel physics module
(`crates/sim/src/physics.rs`): gravity, jump, one-block step-up, resolved
axis by axis in a fixed Y, X, Z order, running inside `Sim::tick` instead of
the renderer. `World::is_solid_at` (already registry-resolved to a plain
bool, block 1.5's edit overlay) is the only thing physics reads from the
world -- no new dependency on `cubara-voxel`/`BlockRegistry`, and nothing
about meshing, the arena, or the draw path changed. Chunks/triangles
identical to the previous row; FPS/CPU within normal small-scene noise
(radius 12: ~2,014 → ~2,221 FPS, 0.313 → 0.301 ms; radius 64: ~903 → ~898
FPS, 0.783 → 0.785 ms).

²⁰ **Selected-block outline (issue #52) — a real, if small, addition to the
render path this time.** A second pipeline (line list, `crates/render/src/
shaders/outline.wgsl`), drawn in the same pass right after the arena's
indirect submit when a block is targeted -- gravity/walking (#53) made
"which block is targeted" sim state worth showing, computed once per tick
from the player's own raycast (`Sim::target`), never in the renderer
(`ARCHITECTURE.md` Rule 3).

**These numbers don't exercise it.** `--bench` deliberately renders with no
selected block (it measures the world, not a UI highlight -- see its own
comment in `crates/app/src/bench.rs`), so the outline's `if
selected_block.is_some()` branch is untaken here and chunks/triangles/FPS/CPU
are, as expected, within normal small-scene noise of the previous row
(radius 12: ~2,221 → ~2,194 FPS, 0.301 → 0.304 ms; radius 64: ~898 → ~905
FPS, 0.785 → 0.774 ms). The golden test (`the_selected_block_shows_an_outline`)
is what actually exercises the new pipeline; it's a correctness check, not
a perf one, and this row is recorded per the "every feature is measured"
rule rather than because it's expected to move anything.

²¹ **Determinism harness (issue #90) — sim/world crates only, render path
untouched.** Adds `WorldHash` (FNV-1a over tick/RNG/player state and every
chunk in an explicit region, in fixed ascending-`ChunkCoord` order) plus a
committed replay fixture (`crates/sim/tests/determinism.rs`) that reaches
the same known-constant hash whether its chunk hashing runs on one thread
or several. None of this runs anywhere near `cargo run --release --
--bench`, which never touches `cubara-sim` at all -- chunks/triangles/FPS/CPU
are within normal small-scene noise of the previous row (radius 12: ~2,194 →
~2,173 FPS, 0.304 → 0.307 ms; radius 64: ~905 → ~903 FPS, 0.774 → 0.771 ms),
recorded per the "every feature is measured" rule. The real bar this block
clears is `cargo test -p cubara-sim --test determinism`, not this table --
see the PR for the manual verification that a deliberately-reintroduced
merge-order bug actually fails it.

²² **Save/load — region files and the world header (issue #60) — voxel/world/sim
crates only, render path untouched.** Chunk payload (de)serialisation lives with
`ChunkStorage` in `cubara-voxel`; region files (`.cbr`, §7.1/§7.3) live in
`cubara-world`; `level.ron` (the RON header -- seed, tick, RNG, player, the
block id table, §7.2) lives in `cubara-sim`, next to `WorldHash` (block 1.8)
for the same reason: `cubara-world` must never know about the player. Only
edited chunks are ever written (§7.4) -- `cargo run --release -- --bench`
never touches `cubara-sim`/save-load at all, so chunks/triangles/FPS/CPU are
within normal small-scene noise of the previous row (radius 12: ~2,173 →
~2,215 FPS, 0.307 → 0.303 ms; radius 64: ~903 → ~896 FPS, 0.771 → 0.785 ms).
The real bar is `cargo test -p cubara-sim --test save_load`: round trip
(edit → hash → save → load → hash, equal), a committed fixture
(`tests/fixtures/save_fixture/`) that loads to the same known hash on macOS
and Windows CI, an unedited chunk regenerating bit-identical after a real
save/load round trip (not just calling `WorldGen` twice), saving the same
state twice producing byte-identical files, and the two hard-error guards
(an unknown block name; a `worldgen_version` mismatch) each firing with a
message that names the problem.

²³ **Node addressing and streaming policy (issue #38's tracking arc, sub-issue
#105) — genuinely zero runtime effect.** Adds `NodeKey`, node/chunk conversion
math, a ring-schedule table, and `desired_nodes`/`plan_node_updates` to
`cubara-world`, all pure library code with unit tests of their own — nothing
in the live game, `--bench`, or `--screenshot` calls any of it yet, and won't
until sub-issue #107 (node meshing) and later wire the renderer off the
existing chunk-based `streaming::desired_chunks`/`lod_for` and onto this. No
radius-64 row this time: that number would be mechanically identical to the
previous row (issue #60's `41a1152`), since not one byte of the render/mesh
path changed. Radius 12 confirms the same, within normal small-scene noise
(~2,215 → ~2,249 FPS, 0.303 → 0.300 ms). Recorded per the "every feature is
measured" rule; the actual bar this sub-issue clears is
`cargo test -p cubara-world node::`.

²⁴ **LOD-native node generation (issue #38's tracking arc, sub-issue #106) —
also zero runtime effect.** Adds `World::node_at`, wiring `WorldGen::generate`
to run at a node's real step (`2^level`) instead of the unit step every
production call site still uses today. Still nothing calls it outside its own
tests — `World::chunk_at`/`build_chunk` (what the live renderer actually
streams through) are untouched, so radius 12's numbers are, as expected,
within normal small-scene noise of the previous row (~2,249 → ~2,211 FPS,
0.300 → 0.303 ms). No radius-64 row, same reasoning as ²³. The real bar is
`cargo test -p cubara-world world::` (the new `node_at`-specific cases:
matches `chunk_at` at level 0, matches `WorldGen::generate` directly above
it, and does not reflect an edit at level > 0, per §4).

²⁵ **Node meshing on the worker pool, one mesh per node (issue #38's tracking
arc, sub-issue #107) — the first row where draw count actually drops.**
`MeshPool`'s job identity becomes `NodeKey`; `mesh_node` calls `World::node_at`
+ `Chunk::build_mesh` (no downsampling — the sampling itself is already
coarse for level > 0). `ChunkArena` is re-keyed from `ChunkCoord` to
`NodeKey`, and the per-node origin storage buffer gained a `scale` in its
previously-spare `.w` component (1.0 at level 0, `2^level` above it) so a
node's `16³` lattice can represent `2^level` chunks per axis without a new
vertex format. `ChunkArena::from_region` (what `--bench`, `--screenshot` and
every golden test build their scene through) now streams
[`DEFAULT_RING_SCHEDULE`](crates/world/src/node.rs), truncated at the
requested radius, instead of a flat full-resolution region — **this is a
real, intended change to what `--bench <radius>` measures, not just a
relabelling**: radius 12 used to mean "1,282 chunks, all full-resolution
(`FULL_RES` = 12 covered the whole region)"; it now means "the same ring
schedule the live renderer uses, truncated at 12" (`[(0, 8), (1, 12)]`),
which is why radius 12's own node/triangle count drops (1,282 chunks → 690
nodes) rather than holding flat like sub-issues #105/#106 did. Radius 6 and
below (every golden test) still resolves to a single `[(0, radius)]` — level
0 only, one node per chunk — so all 6 golden images passed byte-identical,
with no re-blessing, proving level 0 is pixel-identical to the pre-node path
rather than merely assumed to be.

The headline number is radius 64 against the previous row (issue #60's
`41a1152`, still the accurate baseline since #105/#106 had zero runtime
effect): **26,789 drawn chunks → 1,238 drawn nodes, a ~21.6× reduction** —
CPU/frame **0.785 → 0.408 ms (-48%)**, throughput **~896 → ~1,673 FPS**, and
radius 64 **clears the 1000-FPS gate for the first time** since it was first
measured (²²). This is with `DEFAULT_RING_SCHEDULE`'s illustrative,
*untuned* radii (§6.3) and no skirts yet (LOD-boundary cracks are expected
and accepted at this stage, issue #108's job) — both real headroom still on
the table, not this row's ceiling. Tuning the schedule against the real
`<2,000`-draws budget is sub-issue #109's job once there's a number to tune
against; this row is that number.

²⁶ **Skirts to hide LOD seams (issue #38's tracking arc, sub-issue #108).**
§6.4's decision: each node/chunk extends its own border wall quads downward
by one lattice cell, purely from that node's own data (no neighbour lookup —
see `push_skirt` in `crates/voxel/src/voxel.rs`), rather than stitching
transition geometry matched to a neighbour's resolution. Node/draw count is
unchanged at both radii (690 and 1,238) — skirts add triangles inside
existing draws, never a new draw — which is exactly the cost profile §6.4
promises ("a handful of quads" per border, not a second meshing pass).

Triangles rose radius 12: 250,982 → 281,274 (+12.1%), radius 64: 625,258 →
689,436 (+10.3%). CPU/frame moved with it — radius 12: 0.192 → 0.214 ms,
radius 64: 0.408 → 0.444 ms — and radius 64 throughput eased ~1,673 → ~1,558
FPS, still clearing the 1000-FPS gate with headroom. This is the real,
accepted cost of hiding LOD-boundary cracks: applied to *every* border wall
regardless of level, since a node can't know whether a given edge actually
meets a different-level neighbour or a same-level one without a cross-node
lookup, which the design explicitly forbids. A same-level neighbour's
lattice already lines up exactly, so its skirt is simply never visible
(confirmed by the golden images: `terrain`/`cave_mouth`, both dense with
same-level chunk seams, show no new artifacts) — the added cost is genuinely
uniform per-border overhead, not concentrated at real seams alone.

`crates/world/src/world.rs`'s `region_mesh_output_is_stable` (a fixed-region,
no-GPU regression guard) moved 13,510 → 14,068 triangles for the same
reason; updated with the same "why did this pinned number move" comment
trail that test already keeps.

²⁷ **Ring schedule tuned to the <2,000-draw budget (issue #38's tracking arc,
sub-issue #109).** §6.3's placeholder table (`[(0,8),(1,16),(2,32),(3,64)]`,
sub-issue #105) was never tuned against a real measurement; this is that
pass. Widened the full-resolution near field from chunk-radius 8 to 10 and
level 1 from 16 to 18 (levels 2/3 and the radius-64 ceiling untouched — far
enough out that widening them buys much less visible quality per node than
widening the near field does), landing at **1,585 resident nodes at radius
64**, measured consistently (1,585-1,613) across four different world
positions, not just the origin. A tighter table (11/19/33/64, 1,935-1,956
resident) was tried and rejected: technically still under 2,000, but only a
2-3% margin — too close to trust across world positions and seeds it wasn't
measured against, and §6.3/issue #109 are explicit that the 2,000 ceiling is
not the agent's to relax under any circumstance, so margin against
measurement noise matters more than squeezing out the last few hundred
nodes. The near field is **not** visibly coarser than before this PR — it's
wider than the placeholder table gave it, the opposite finding from the one
issue #109 asks to be reported honestly if it occurred.

Against the immediately preceding row (issue #108, `d518f53`, same 1000-FPS
gate check): radius 64 nodes **1,238 → 1,585** (+28%, using headroom the
skirts row didn't touch), tris 689,436 → 829,608, CPU/frame 0.444 → 0.526
ms, throughput ~1,558 → ~1,295 FPS — still clearing the gate.

Against the **original issue #89 baseline** (`49146ef`, the number this
whole sub-arc exists to fix): radius-64 draws **25,131 → 1,585, a 15.9×
reduction** (not yet the full ~25× §6.1 projects, since skirts add geometry
but no draws, and the schedule still has ~20% margin left below 2,000 that
favours robustness over squeezing out the theoretical maximum), CPU/frame
**0.715 → 0.526 ms (-26%)**, throughput **~996 → ~1,295 FPS (+30%)**. Radius
64 now clears the 1000-FPS gate with real margin, not just barely, on the
same scene issue #89 first measured it failing on.

Windows numbers not yet recorded for this row — per this file's own
convention, the macOS M3 row lands with the PR and the Windows row is added
when next run there.

²⁸ **`cubara-render` drops its `cubara-world` dependency (issue #38's
tracking arc, sub-issue #110) — a pure relocation, and the numbers confirm
it.** Node meshing (`MeshPool`/`mesh_node`/`sort_batch`, the ring-schedule
streaming policy) moved into a new `cubara_world::mesh` module; `cubara-render`
now takes already-meshed geometry (`MeshedNode`, keyed by an opaque `NodeId`
it defines itself) and never imports `cubara_world` in production code again
(`crates/render/Cargo.toml`'s `[dependencies]` — enforced by a new
`scripts/check-architecture.sh` check; `cubara-world` stays a legitimate
`[dev-dependencies]` entry for golden-image tests, which build real scenes).
`cubara-app` is the new glue (`crates/app/src/streaming.rs`), since it's the
one crate meant to depend on both.

Both radii land within measurement noise of the immediately preceding row
(#109, `1e84478`): radius 12 nodes/tris **unchanged** (957/367,026), FPS
~2,357 → ~2,402, CPU/frame 0.280 → 0.265 ms; radius 64 nodes/tris
**unchanged** (1,585/829,608), FPS ~1,295 → ~1,291, CPU/frame 0.526 → 0.531
ms. Node/triangle counts matching exactly is the real evidence here, more
than the FPS figures — this PR could not have changed the meshed scene at
all without a bug, and it didn't. All 7 golden-image tests pass byte-for-byte
unmodified (no `CUBARA_BLESS`), the strongest evidence available that this
is a true no-op relocation, not just numerically close.

²⁹ **Arena capacity re-sized for the node tree (issue #38's tracking arc,
sub-issue #111, deferred from #89).** `VERTEX_CAPACITY`/`INDEX_CAPACITY`/
`MAX_DRAWS`/`MAX_NODES` were sized in block 1.0 for a per-*chunk* resident
set (25,131 chunks at radius 64); #89 explicitly deferred re-sizing until
real node-tree numbers existed. They do now (#109):

| Constant | #89-era | New | Measured peak it's sized against | Headroom |
|---|---|---|---|---|
| `VERTEX_CAPACITY` | 4,000,000 | **4,000,000 (unchanged)** | 1,659,216 vertices used | ~2.4× |
| `INDEX_CAPACITY` | 6,000,000 | **6,000,000 (unchanged)** | 2,488,824 indices used | ~2.4× |
| `MAX_DRAWS` | 16,384 | **4,096** | 1,341/1,585 visible from a wide-open orbit (~85%) | ~2.5× |
| `MAX_NODES` | 65,536 | **16,384** | 1,585-1,613 resident (4 world positions) | ~10× |

The honest finding here, stated plainly rather than assumed: **node/draw
count dropped 4-16×, but vertex/index memory did not drop at all.** Total
triangle volume is a property of how much terrain is visible, not how many
draws it takes to submit — the node tree's whole point (§6.1) is fewer,
larger draws covering the *same* geometry, not less geometry. `VERTEX_CAPACITY`/
`INDEX_CAPACITY` were never really "sized for radius 12" in any binding
sense (that was just the reference scene available in block 1.0); measured
against the real, current radius-64 worst case for the first time here, the
#89-era numbers turn out to already be correctly sized (~2.4× headroom) and
don't move.

GPU memory footprint (vertex 12 B/vertex, index 4 B/index, indirect-args 20
B/entry, origins 16 B/entry): **70.0 → 69.0 MiB total** (~1.4% smaller,
because vertex/index dominate and didn't shrink) — but the two buffers that
actually scale with draw/node count shrink **75% each**: indirect-args 0.31
→ 0.08 MiB, origins 1.00 → 0.25 MiB. Modest in absolute bytes (both were
already tiny), but real, and it tightens the worst-case bound instead of
leaving 4-16× more slack than the measured peak justifies.

Re-verified `ArenaUsage::exhausted`'s warning path is still correct and
reachable at the new sizes: temporarily set `MAX_DRAWS` to 1,000 (below the
measured 1,585 peak) and confirmed `--bench 64` logs the expected `WARN
region exceeds arena capacity: draws` line and correctly clamps the drawn
set to 1,000/1,585 rather than silently corrupting anything — then reverted.
`--bench 64` at the real (4,096) capacity logs zero exhaustion warnings, as
required.

Both radii land within measurement noise of the immediately preceding row
(#110, `0fe7e7d`): radius 12 nodes/tris unchanged (957/367,026), FPS ~2,402 →
~2,474; radius 64 nodes/tris unchanged (1,585/829,608), FPS ~1,291 → ~1,275.
As expected for a sizing-only change — the constants only bind when a scene
is *close to* the old capacities, and this scene never was.

³⁰ **Block 1.10 closeout — the phase-1 gate verified end to end (issue #38,
all 7 sub-issues merged).** Not new code — HEAD (`851e639`) is `da55704`
plus one CI-script fix (#119), so the scene is byte-identical to the #111
rows above. This row records the acceptance run for the tracking issue:

- `./scripts/check-phase-gate.sh 1` → **12 passed, 0 failed** (`cargo test
  --all`, clippy, fmt, both architecture checks, determinism replay, all
  three golden images incl. the LOD boundary, player-AABB, cross-platform
  bit-identical chunk, neighbour isolation, save round-trip).
- **Drawn-node count at radius 64: 1,341 / 1,585 — decisively under the
  2,000-draw budget** that §2/§6 named as the whole point of the block
  (down 16× from the #89 baseline's 25,131 per-chunk draws).
- Golden `no_crack_at_a_real_lod_boundary` green → skirts hide the LOD seam.

**The "unexplained 4× discrepancy" this footnote originally flagged is
resolved: it was a different machine.** As first written, this row sat in the
macOS M3 table and reported a *tight* 3,153–3,580 FPS / 0.123–0.129 ms
CPU/frame — ~4× faster on CPU/frame than the #111 radius-64 row (0.535 ms) two
days earlier on effectively identical code — which the footnote attributed,
honestly but wrongly, to a warm-burst-vs-cold measurement regime. It was not a
measurement regime. PR #121's own body records the run as *"this machine —
Win11, i7-12650H / RTX 4060"*: it is a **Windows** measurement that was
appended to the **macOS** table, where the M3 rows around it made it look like
a 4× speedup out of nowhere. The row has been moved to the Windows table above,
and the 2026-08-24 gate rows confirm the reading — a *cold* Windows run at the
same scene and effectively the same code lands at 3,311–3,739 FPS / 0.102–0.156
ms, i.e. exactly the "warm burst" regime, first run after idle. Windows/RTX 4060
is simply ~4-5× cheaper per frame than M3 on this scene. Nothing regressed and
nothing sped up. The load-bearing number for the block — drawn nodes < 2,000 —
held under every run regardless, which is why the block's conclusion is
unaffected.

³¹ **Phase 1's exit gate, run on the Windows machine — the half that was
missing.** Every phase-1 feature row above sits in the macOS M3 table because
that is where the work was done; the Windows table had nothing newer than July.
ROADMAP.md's gate says *run on both machines, with a `BENCHMARKS.md` row for
each*, so these two rows are that second machine, at HEAD `e60e9c2`.

```
./scripts/check-phase-gate.sh 1  →  12 passed, 0 failed
GPU: NVIDIA GeForce RTX 4060 Laptop GPU (Vulkan, driver 581.42)
SUMMARY: 3579 FPS | CPU/frame avg 0.102 ms (p99 0.384) | 1341/1585 nodes | 1000-FPS gate MET
```

All twelve criteria pass: `cargo test --all`, clippy, fmt, both architecture
checks, `--bench 64` ≥ 1000 FPS, the determinism replay (single- vs
multi-threaded, identical hash), all three golden images including the LOD
boundary, player-AABB tunnelling, the cross-platform bit-identical chunk,
neighbour isolation, and the save round-trip.

**Spread (cold, first-run-after-idle, then back-to-back):** radius 64 read
3,311–3,739 FPS / 0.102–0.156 ms CPU/frame across four runs (median ~3,579 FPS; the
recorded run is 0.102 ms / p99 0.384); radius 12 read 4,774–5,053 FPS / 0.086–0.090 ms across
three (recorded ~4,888 / 0.088 ms). The one 0.156 ms outlier carries a p99 of
1.398 ms against ~0.39 ms elsewhere — a scheduling hiccup in that run, not a
regime.

**Against the macOS M3 rows for the same commit-era scene** (`da55704`, byte-identical
scene: 1,585 nodes / 829,608 tris): M3 ~1,275 FPS / 0.535 ms → Windows ~3,579 FPS
/ 0.102 ms. That is a **machine** difference (discrete RTX 4060 vs integrated M3
at a scene that is submit-bound), not a change in the engine — see ³⁰, where the
same gap was briefly mistaken for a speedup. Both machines clear the 1000-FPS
gate at radius 64: M3 with ~1.3× margin, Windows with ~3.6×.

Scene is unchanged from `da55704` (1,585 nodes, 829,608 triangles, 1,341 drawn
after frustum cull — under the 2,000-draw budget). The only code since is
`e60e9c2`, the sub-tick mouse-look fix (#122), which touches input handling in
the app and not the render or streaming path; the identical node/triangle counts
confirm it.

³² **The skirt overlap fix (#125) — ~9% of the geometry was redundant, and the
frame cost did not notice.** Reported in-game as dirt and stone flickering
through each other along node boundaries: skirts were being emitted over cells
that already had a real face, so two coplanar same-facing quads z-fought. Those
skirts hid no crack; they were duplicates.

| Radius | Tris before | Tris after | Delta | FPS | CPU/frame |
|---|---|---|---|---|---|
| 12 | 367,026 | **331,510** | **-35,516 (-9.7%)** | ~4,888 → ~4,771 | 0.088 → 0.089 ms |
| 64 | 829,608 | **758,754** | **-70,854 (-8.5%)** | ~3,579 → ~3,665 | 0.102 → 0.112 ms |

**The triangle counts are the real number here; the FPS and CPU/frame columns
are not.** Triangle count is deterministic — it reads identically on every run,
and ≈8-10% of the scene's geometry was duplicate quads. CPU/frame moved by
0.001-0.010 ms, which is inside the spread the same binary produces run to run
(radius 64 read 0.105-0.113 ms across three runs here, against 0.102-0.156 ms
for the pre-fix rows), so **no speedup is claimed** — this scene is submit-bound
and 70k triangles is not what binds it. Node and draw counts are unchanged
(1,585 / 1,341 drawn), which is the expected shape: the fix removes geometry
*within* nodes, and draw count is what this scene is actually sensitive to.

The correctness result is the point, and it is pinned by a test rather than by
this row: `a_skirt_never_covers_a_cell_that_already_has_its_own_face` fails on
the old code with 18 doubly-covered cells. No golden image was regenerated —
`no_crack_at_a_real_lod_boundary` passes against the committed reference
unchanged, on both CI backends, so the crack-hiding the skirts exist for is
intact.

³³ **Reversed-Z depth (#129) — precision, not speed, and one node changed
sides.** Depth now runs 1 at the near plane to 0 at the far plane. Paired with
the existing `Depth32Float` buffer this is close to the best depth precision
available: float precision clusters near zero, and the conventional mapping
spends it all on the near plane where everything is already close and large.
With a near/far ratio of 0.1 : 2,000 and a horizon block 1.10 made worth
looking at, that was the wrong way round.

Three runs read **3,851–4,095 FPS / 0.098–0.103 ms** against **3,639–3,705 /
0.105–0.113 ms** for the pre-change row. That looks like a small win and is
**not claimed as one** — the ranges nearly touch, and nothing about reversing a
matrix should make the frame cheaper. Treat it as the same performance.

**Drawn nodes moved 1,341 → 1,342.** Reversing depth swaps which row
combination of the view-projection yields the near plane and which yields the
far one; the resulting six planes are the same six planes mathematically, but
not bit-identical after normalisation, so a node sitting exactly on a frustum
boundary can classify differently. The cull is conservative, so the flip is
toward drawing rather than dropping — the safe direction. Determinism is
unaffected (`the_same_scene_renders_byte_identically` still passes), and
`a_reversed_z_frustum_culls_identically` pins that the two extractions agree on
every non-borderline case.

**No golden image was regenerated**, which is the useful signal here: every
reference still passes, at 0.0012%–0.139% differing pixels against a 0.2%
threshold. Only fragments at depth ties moved, which is exactly what a
precision change should touch and nothing else.
³⁴ **A full mip chain for the block textures (#128) — a visual-quality fix
that costs nothing measurable.** The sampler already asked for linear
minification and linear mipmap filtering; with `mip_level_count: 1` both
settings were inert. At radius 64 the horizon is 1,024 blocks away, where a
16×16 tile covers well under a pixel, so distant terrain sampled one texel per
pixel and shimmered under movement — which a screenshot does not show and no
test caught.

Three back-to-back runs read **3,653–4,080 FPS / 0.097–0.102 ms CPU/frame**
against **3,851–4,095 / 0.098–0.103 ms** for the reversed-Z row above. The
ranges overlap almost exactly; this is the same performance, not a win or a
loss. Geometry is untouched (1,585 nodes, 758,754 tris, 1,342 drawn — the 1,342
is reversed-Z's borderline node, ³³, not anything mips did), and the added GPU
cost of trilinear sampling is offset by mips being far kinder to the texture
cache at distance. Recorded the median run.

Measured *after* rebasing onto reversed-Z rather than reusing the pre-rebase
numbers, since the row now sits after it and a figure measured against a
different base is not a delta against the row above it.

The real result is in the golden images, and it is large: `terrain` moved 4.67%
of its pixels and `lod_boundary` 6.12%, in both cases by replacing per-texel
speckle across the whole surface with a coherent one. See the PR for the
before/after and for why the reference set moved from Metal to Vulkan.

³⁵ **Oak trees via the structure pass (#154) — measured A/B on an idle
machine, because the first attempt was not.** The draft PR deliberately carried
no row: every reading had been taken with a game running on the same GPU, and
they ranged from 450 to 3,292 FPS on identical code. That is not a measurement,
so the PR stayed draft until it could be redone.

Re-run as a **paired A/B**: three runs of each side, alternating
trees / `main` / trees / `main` / trees / `main` in one sequence on an otherwise
idle machine, so the clock-boost ramp that the caveat at the top of this file
warns about lands on both sides equally rather than on whichever ran second.

```
trees   1446 / 1435 / 1445 FPS    CPU/frame 0.480 / 0.494 / 0.478 ms
main    1460 / 1466 / 1461 FPS    CPU/frame 0.486 / 0.483 / 0.481 ms
```

**CPU/frame is flat: 0.484 vs 0.483 ms**, a difference smaller than either
side's own run-to-run spread. Trees cost the CPU nothing measurable — which is
what `trees_near`-hoisted-per-chunk was designed to buy, and it is the metric
this file trusts at this scene size.

The −1.4% throughput (~1,442 vs ~1,462) tracks the **+1.0% geometry**
(766,476 vs 758,754 triangles, 1,600 vs 1,585 nodes) almost exactly: the trees
are extra triangles, drawn at the same cost per triangle as everything else. A
proportional GPU cost for proportionally more world is the honest reading, not
a regression in the engine.

The first of the two rows is the **baseline row**, not a feature: this machine
had no radius-64 number since `da55704` on 2026-08-11, because the skirt fix
(#125), reversed-Z (#129), the mip chain (#128) and phase 2's blocks 2.1–2.2
were all recorded on the Windows machine. It collapses that whole gap into one
macOS measurement, and it is the figure the trees row is a delta against.
Against `da55704`'s ~1,275 FPS / 0.535 ms, `main` is now **~1,462 / 0.483 ms** —
the skirt fix's −8.5% geometry (829,608 → 758,754) doing most of that work.

Gate: **MET on both sides**, at ~1.44× the 1,000-FPS bar with trees in the
world.

³⁶ **Iron ore (#156) — the cost is greedy meshing, not the ore.** Same paired
A/B as ³⁵: three runs a side, alternating ore / `main` on an idle machine.

```
ore     1379 / 1381 / 1383 FPS    CPU/frame 0.510 / 0.505 / 0.512 ms
main    1451 / 1448 / 1438 FPS    CPU/frame 0.486 / 0.489 / 0.493 ms
```

**−4.5% throughput and +4.1% CPU/frame**, and unlike the trees row this one is
outside the run-to-run spread — it is a real cost. The cause is worth stating,
because the obvious explanation is the wrong one:

**Ore adds no blocks to the world.** It is a material substitution
(`PHASE2_ARCHITECTURE.md` §6) — a solid voxel becomes a different solid voxel,
and the solidity field is bit-identical with and without it (pinned by
`ore_never_changes_whether_a_voxel_is_solid`). Yet geometry rose **+7.3%**,
766,476 → 822,420 triangles.

That is entirely **greedy-mesh fragmentation**: a stone wall that merged into
one large quad now has ore blocks punched through it, and each one splits the
quad around it. Scattering ~1% of a material through a solid volume costs far
more than 1% of its geometry, because the merged neighbours are what pay.

The levers, if this ever needs to come down, are all in `assets/ores/iron.ron`
and need no recompile: fewer/larger veins fragment less than the same volume of
ore scattered widely, and `max_y` bounds the affected depth. None was pulled
here — the gate is **MET at ~1.38×** and the tuning that costs this is the
tuning that makes ore look like ore (see the file's own comment for how it was
measured).

Node count is unchanged at 1,600: same world, same chunks, more triangles
inside them.

³⁷ **Drops and tool tiers (#158) — measured to show it changed nothing.** This
block is inventory and registry work: it touches neither worldgen nor the render
path, so the scene should be identical, and it is — **822,420 triangles and
1,600 nodes, the same figures to the digit** as the ore row above it. 1,385 FPS
against that row's ~1,381, and 0.509 ms CPU/frame against 0.509.

Recorded rather than skipped because "it obviously cannot affect performance" is
exactly the assumption worth spending one run to check; the row's value is the
identical triangle count, not the FPS.

The same applies to **mining time (#159)** on the row below it: 822,420
triangles again, 1,380 FPS, 0.502 ms. Mining adds one `raycast` and a handful of
integer operations per tick *while the break button is held*, and `--bench` holds
nothing -- so the honest reading is that this row measures the unchanged scene,
not the feature. What the feature costs when actually mining is one raycast per
tick, which is the same raycast the block highlight (#52) already does every
frame.

**The furnace (#160)** is the third such row, and the same caveat applies twice
over: 822,420 triangles, 1,381 FPS, 0.499 ms. `--bench` places no furnace, so
the per-tick furnace loop iterates an empty `BTreeMap` and costs nothing
measurable. What it costs *with* furnaces is one `BTreeMap` walk plus a handful
of integer operations per furnace per tick -- worth measuring properly when
block 2.6/2.7 make dormant chunks a thing and a world can hold thousands of
them, which is exactly the scenario those blocks exist to make cheap.

**The ECS and dropped items (#56)** is the fourth: 822,420 triangles, 1,381 FPS,
0.505 ms. `--bench` drops nothing, so `Sim::tick_entities` returns on its
`is_empty` guard and `hecs` never allocates an archetype. The row's value is the
**identical triangle count** confirming a new dependency in `cubara-sim` changed
nothing about the scene -- and confirming the guard: adding an ECS to the tick
loop is exactly the kind of change that could have cost something per frame
whether or not there were entities, and it did not.

**The chunk state machine (#47)** is the fifth and the last of this run:
822,420 triangles, 1,375 FPS, 0.498 ms. It adds a per-tick
`update_simulation_radius` walk over a `(2r+1)² x 3` box -- 243 chunk lookups a
tick at radius 4 -- and that does not show either. Worth noting the direction:
this block makes the simulation cost *less* as a world grows, since a furnace
outside the radius stops ticking entirely. `--bench` has no furnaces, so what
this row shows is that the bookkeeping itself is free.

**Bounded catch-up (#58)** is the sixth, and the one where `--bench` is least
able to say anything: 822,420 triangles, 1,367 FPS, 0.496 ms. The whole point of
the block is the cost of *waking a chunk that slept for a long time*, and
`--bench` neither sleeps nor wakes anything. The measurement that matters is a
unit test instead: `catch_up_cost_does_not_grow_with_elapsed_time` advances a
furnace by **100,000,000 ticks** and finishes instantly, which the previous
per-tick loop could not have done at all. That is the number for this block, and
it is not an FPS.

**The save format (#170)** is the seventh and last of this run: 822,420
triangles, 1,387 FPS, 0.513 ms. Saving is not on the frame path at all -- it
happens on demand, and `--bench` never calls it -- so this row is once more a
statement that the scene is untouched rather than a measurement of the feature.
Seven consecutive rows at 822,420 triangles is itself the useful signal: every
block since iron ore changed simulation, not geometry.

**Health and fall damage (#172)** makes it eight: 822,420 again, 1,379 FPS,
0.496 ms. It adds two integer operations per tick (a fall-distance accumulate
and a regeneration counter) and a row of quads to the HUD, and neither shows.
The run of identical triangle counts is now long enough to be worth stating as a
property rather than a coincidence: **since block 2.3b, every change has been to
what the world *does*, not to what it draws.**

³⁸ **The world lost its height limit, and caves stopped being carved above
level 0.** Two rows because the second changes what the benchmark *measures*.

**The first row is the old scene**, so it is comparable with every row above it:
the same fixed 3-layer slab, with only §8.6's change (caves carved at `step == 1`
only). **822,420 → 675,962 triangles, 1,379 → 1,553 FPS.** An 18% geometry
reduction in a world with barely any rock in it, because coarse LOD nodes had
been sampling the cave field every 4-8 blocks and meshing the fragments. That is
not caves; it is noise, and §8.4 had already made exactly this call for trees.

**The second row is a different scene, deliberately.** The streamed band now
follows the player (±2 chunk-layers) instead of sitting at `0..=2`, so the
benchmark measures the world the game actually builds. Leaving it on the old slab
would have let the gate pass while the real thing failed it.

The vertical radius was **chosen by measurement, not preference**. Honest figures
at radius 64, caves already restricted:

| band | nodes | triangles | FPS |
|---|---|---|---|
| ±1 | 2,635 | 807,076 | 1,260 |
| **±2** | **3,138** | **912,964** | **1,115** |
| ±3 | 3,819 | 1,015,508 | 994 |
| ±4 | 4,260 | 1,096,202 | 923 |

±2 is the largest that clears the 1,000 gate with real headroom.

**A warning about the numbers this replaces.** Before `MAX_DRAWS` was raised from
4,096 to 16,384, bands of ±4 and above reported *higher* frame rates than ±3 --
because they exceeded the draw cap and simply stopped drawing nodes. A capacity
whose failure mode is a better benchmark score is the worst kind, and every
figure taken while over that cap was measured on a world with holes in it.

Going down is what costs: air meshes to nothing, rock is full of caves, and cave
surfaces are real geometry. Going *up* remains free -- `0..=2`, `0..=7` and
`0..=15` all measured identically.

³⁹ **Positions became integers, and it cost nothing.** 912,964 triangles and
3,138 nodes -- identical to the row above, which is the point: this changed how
positions are *represented*, not what the world contains. 1,109 FPS against
~1,115 is inside the run-to-run spread.

That is worth recording because integer arithmetic replacing floating point is
exactly the kind of change people assume is slower. It is not: the work is the
same additions and comparisons, and the collision sweep lost its epsilon skin
along the way -- `move_axis` no longer nudges every bound by 1e-4 before
flooring it, because an exact `pos <-> feet` round trip does not need the nudge.

### Worldgen — what generation costs (`--bench worldgen`)

CPU only, no window, one thread after a one-second warm-up, around the four gate eyes (issue #349). Median (p99) of
each call timed on its own, except the column: 1,000 batches of 100 random columns of the eye square, each batch timed
and divided by 100 (one call is three ticks of the M3's 24 MHz clock). Then 1,000 level-0 chunks and 100 level-2 nodes,
each the one that holds the surface of its column's middle, and 50 distinct far patches at each of levels 3, 6, 9 and 12. Every terrain PR of phase 3 adds a row with the delta against this
baseline; each issue states its budget relative to it. The eyes are explained in ¹³³.

| Date | Machine | Change | column (µs) | chunk (ms) | node L2 (ms) | patch L3 (ms) | patch L6 (ms) | patch L9 (ms) | patch L12 (ms) | Commit |
|---|---|---|---|---|---|---|---|---|---|---|
| 2026-12-16 | macOS, Apple M3 | **Baseline** at #349, before any terrain change; one run, **not a quiet machine**: other sessions were building and testing¹³⁴ | 0.11 (0.28) | 0.07 (0.28) | 1.12 (12.09) | 63.69 (107.04) | 17.36 (30.66) | 28.03 (54.67) | 34.55 (53.37) | *(this PR)* |
| 2026-12-16 | macOS, Apple M3 | **The baseline again, on a quiet machine**: main before any terrain change, 2 runs in two windows¹³⁶ | 0.09 (0.11) / 0.08 (0.10) | 0.05 (0.08) / 0.05 (0.07) | 0.87 (1.42) / 0.81 (1.35) | 34.56 (41.34) / 32.04 (38.50) | 11.80 (23.98) / 10.99 (21.63) | 12.76 (13.55) / 11.68 (12.24) | 14.92 (15.57) / 13.75 (14.02) | `09e1f41` |
| 2026-12-16 | macOS, Apple M3 | #526, the machinery round the maps, which nothing in the game calls yet: no change (medians within 2% of the row above in the same window); 4 runs in three windows¹³⁶ | 0.09 (0.11) / 0.08 (0.10) / 0.08 (0.10) / 0.09 (0.11) | 0.05 (0.08) / 0.05 (0.07) / 0.05 (0.07) / 0.05 (0.08) | 0.88 (1.42) / 0.81 (1.35) / 0.81 (1.35) / 0.87 (2.17) | 34.33 (47.57) / 32.03 (38.54) / 32.05 (38.60) / 33.08 (39.90) | 11.80 (13.47) / 10.97 (12.54) / 10.97 (18.14) / 11.32 (12.95) | 12.54 (13.11) / 11.71 (18.29) / 11.67 (12.26) / 12.02 (12.58) | 14.75 (14.99) / 13.75 (13.96) / 13.75 (13.97) / 14.12 (14.41) | `3e70d8d` |
| 2026-12-16 | macOS, Apple M3 | #529 and #528, the ranges and the climate, not called by the game either: no change (the same as the last two runs above, which they alternate with); what a *map* costs rises by half, see¹³⁶; 2 runs | 0.08 (0.10) / 0.09 (0.11) | 0.05 (0.07) / 0.05 (0.08) | 0.82 (1.32) / 0.86 (1.43) | 32.26 (38.64) / 33.19 (39.66) | 10.98 (12.54) / 11.42 (12.96) | 11.73 (12.21) / 12.12 (12.63) | 13.76 (14.04) / 14.22 (16.06) | `f3783d1` |
| 2026-12-21 | Windows, i7-12650H | The game's new land (#537, #540), 2 runs, quiet machine¹³⁸ | 1.22 / 1.24 (229.57 / 237.78) | 0.05 (0.08) / 0.06 (0.08) | 0.73 (1.13) / 0.74 (1.15) | 17.30 (19.95) / 16.63 (20.20) | 52.63 (103.40) / 52.43 (109.20) | 218.93 (993.05) / 223.74 (997.17) | 73.86 (298.44) / 74.10 (290.73) | `22ae428` |
| 2026-12-23 | Windows, i7-12650H | Main before the canyons, with the rivers of #354 in it, 2 runs, quiet machine¹⁴⁰ | 59.46 / 60.46 (304.15 / 369.48) | 0.06 (0.41) / 0.06 (0.42) | 0.87 (4.34) / 0.86 (4.53) | 44.03 (158.71) / 45.94 (157.27) | 62.29 (126.59) / 62.40 (132.44) | 229.88 (1133.74) / 226.45 (1129.58) | 85.66 (305.91) / 85.91 (312.74) | `aaef30c` |
| 2026-12-23 | Windows, i7-12650H | **The canyons in the game** (#348, PR 4c), in turn with the row above¹⁴⁰ | 59.57 / 59.25 (271.46 / 275.61): −1% | 0.07 (0.44) / 0.07 (0.42) | 1.10 (4.73) / 1.11 (4.77): **+28%** | 45.45 (155.56) / 45.21 (155.81): +1% | 62.57 (127.81) / 62.49 (131.58): 0% | 226.65 (2013.87) / 218.19 (2004.43): −3%, p99 **+78%** | 134.23 (415.51) / 131.09 (411.76): **+55%** | `53ceb2c` |
| 2026-12-24 | macOS, Apple M3 | **The new land with its rivers and canyons**, 2 runs, quiet machine: the one row for #353 part 2 (the water's rules), #354 (rivers in the blocks) and #348, against the quiet baseline of 2026-12-16 above¹⁴³ | 37.13 / 37.82 (182.51 / 181.85) | 0.05 (0.28) / 0.05 (0.28) | 0.92 (3.29) / 0.95 (3.35) | 32.93 (102.67) / 33.32 (103.81) | 42.21 (76.76) / 42.21 (76.76) | 136.05 (1422.60) / 137.72 (1402.96) | 80.70 (256.54) / 81.53 (258.96) | `55d3730e` |
| 2026-12-24 | Linux laptop, 12 threads, AC power, **machine shared** with other builds queued behind it | #614, the islands repaired (world version 12), 2 runs each in turn, main before (`cfee2c68`) / after: the gate eyes stand on no island, so no change is the result | 144.82 (713.11) / 144.80 (710.08) / after 146.38 (720.24) / 144.75 (721.81) | 0.18 (1.24) / 0.18 (1.21) / after 0.19 (1.21) / 0.19 (1.23) | 2.10 (9.62) / 2.10 (9.76) / after 2.14 (9.54) / 2.13 (9.63) | 90.26 (301.75) / 91.68 (299.21) / after 91.28 (301.12) / 91.98 (297.20) | 113.27 / 112.73 / after 113.61 / 112.53 | 1694.16 / 1691.87 / after 1693.42 / 1691.26 | 703.29 / 701.21 / after 695.60 / 691.36 | `fix/605-islands` |
| 2026-12-25 | Linux laptop, 12 threads, AC power, **machine shared** with other builds queued behind it | #354, #609, still water held by a bank (world version 13), 2 runs each in turn, main before (`198bd67a`) / after (`2e136f4f`): a column asked alone 4% dearer. The columns of a chunk at the outflow of a lake (seed 2000, -534323, 1451220; 289 chunks, 6 rounds, median, `01668af5`): 380 to 400 µs, +5%; at a river in a basin (seed 3000, 469031, -905888): 1,087 to 1,107 µs, +2%; at a lake's shore without a river and on open land: no difference | 145.96 (733.67) / 144.76 (710.02) / after 151.34 (729.56) / 151.48 (735.94) | 0.19 (1.24) / 0.18 (1.22) / after 0.20 (1.24) / 0.20 (1.26) | 2.13 (9.67) / 2.10 (10.32) / after 2.22 (10.20) / 2.19 (10.12) | 94.13 / 92.80 / after 96.14 / 95.95 | 114.99 / 113.84 / after 113.61 / 117.10 | 1715.18 / 1697.37 / after 1702.04 / 1698.47 | 706.28 / 712.41 / after 700.85 / 696.93 | `fix/still-water-banks` |

#### The climate (`--bench worldgen`, its `CLIMATE:` line)

Since #361 the worldgen bench prints a third line: what the climate costs, around the four gate eyes with the maps they
stand on made first. A *region* is `ClimateView::over` of a 16 km square (65 x 65 lattice points), 20 distinct ones; a
*column alone* is `climate(maps, x, z)`, which makes the four lattice points of one column (the spawn search's call),
1,000 of them; a *column on a view* is `ClimateView::at` on a view taken once, 1,000 batches of 100. Nothing a frame
draws reads the climate yet, so the frame benches and the `WORLDGEN:` line do not move with it.

| Date | Machine | Change | region (ms) | column alone (µs) | column on a view (ns) | Commit |
|---|---|---|---|---|---|---|
| 2026-12-24 | macOS, Apple M3 | #361, the first row, 2 runs, quiet machine¹⁴³ | 5.60 (6.64) / 5.60 (6.64) | 18.21 (19.83) / 18.21 (19.96) | 5.8 (6.3) / 5.8 (6.3) | `55d3730e` |

#### The rock (`--bench worldgen`, its `ROCK:` line)

A chunk wholly in rock, bottom at y -64: `WorldGen::generate` of 100 chunks round each of the four gate eyes, those nearest
the eye that hold only rock and its ore. The chunks of the `WORLDGEN:` line hold the surface and say little about deep
rock, whose cost is mostly its ore noise. The rock layers (`docs/ROCK_LAYERS.md`) are to replace that noise; the row
before they do is what they are held against.

| Date | Machine | Change | chunk of rock (µs) | Commit |
|---|---|---|---|---|
| 2026-12-23 | Windows, i7-12650H | #570 PR 1, the first row: the layers exist and nothing in the game asks them. Two runs, **machine shared** with other builds and tests: to be taken again on a quiet machine before the layers go on | 166.6 (586.1) / 261.3 (1136.2) | *(this PR)* |
| 2026-12-24 | macOS, Apple M3 | The first row on a quiet machine, the layers still off, 2 runs¹⁴³ | 84.9 (309.8) / 85.1 (311.2) | `55d3730e` |
| 2026-12-24 | Windows, i7-12650H | Today's rock on a quiet machine, 2 runs: what the layers are held against¹⁴⁴ | 164.2 (490.5) / 163.4 (544.9) | `eafaef1` |

### Flight — how much of the screen is still loading (`--bench flight`)

Not a frame rate. The game's own streaming and renderer fly a straight line at
free-fly speed (24 blocks/s) in real time, paced at 60 FPS, keeping a frame
every 0.25 s; then the same line is flown again, stopping at each kept frame
until nothing is left to load. **Loading** is the share of pixels more than 40
levels off the finished frame at the same eye. Work/frame is the time a frame
spent streaming and drawing (not waiting for the display). M3, 1280×720, far
terrain at High. Details in ⁷⁴; the slow end of the work per frame in ⁸², and of
the whole frame in the game's own loop (`--bench walk`) in ⁸³.

| Date | Change | Flight | Loading mean | Worst frame | Frames > 1% loading | Work/frame p99 | Commit |
|---|---|---|---|---|---|---|---|
| 2026-09-27 | before⁷⁴ | low: from (8, 120, 8) along (1, −0.15, 0.3), 20 s | 3.75% | 25.5% | 48% | 1.9 ms | `bench/flight-before` |
| 2026-09-27 | **stand-in links, drops behind uploads, upload budget**⁷⁴ | low | **0.16%** | **3.3%** | **5%** | 2.9 ms | this PR |
| 2026-09-27 | before⁷⁴ | high: from (8, 400, 8) along (1, −0.35, 0.3), 20 s | 1.67% | 44.1% | 16% | 2.2 ms | `bench/flight-before` |
| 2026-09-27 | **the same three**⁷⁴ | high | **0.11%** | **5.0%** | **2%** | 2.1 ms | this PR |
| 2026-09-27 | before⁷⁴ | down: from (8, 450, 8) along (0.4, −0.8, 0.2), 15 s | 18.97% | 97.4% | 35% | 2.0 ms | `bench/flight-before` |
| 2026-09-27 | **the same three**⁷⁴ | down | **0.35%** | **20.8%** | **2%** | 2.7 ms | this PR |
| 2026-09-27 | before / after⁷⁴ | up: from (8, 80, 8) along (0.4, 0.8, 0.2), 15 s | 0.00% / 0.00% | 0% / 0% | 0% / 0% | 2.0 / 2.3 ms | `bench/flight-before` / this PR |
| 2026-11-09 | **Windows** (i7-12650H / RTX 4060 Laptop, 1280×720, High), before⁷⁴ | low, 2 runs | 4.18% / 4.45% | 22.3% / 27.3% | 49% / 48% | 5.1 / 5.2 ms | `bench/flight-before` |
| 2026-11-09 | **Windows**, the same three⁷⁴ | low, 2 runs | **0.21% / 0.22%** | **3.2% / 3.3%** | **8% / 8%** | 3.6 / 4.4 ms | this PR |
| 2026-11-09 | **Windows**, before⁷⁴ | down, 2 runs | 17.49% / 18.51% | 97.4% / 97.4% | 35% / 37% | 4.5 / 4.6 ms | `bench/flight-before` |
| 2026-11-09 | **Windows**, the same three⁷⁴ | down, 2 runs | **0.42% / 0.44%** | **24.5% / 24.5%** | **2% / 3%** | 6.6 / 4.9 ms | this PR |
| 2026-11-09 | **Linux** (i7-8750H / GTX 1060 Max-Q, 1280×720, High), before⁷⁷ | low, 2 runs | 4.61% / 4.99% | 24.3% / 24.6% | 59% / 60% | 2.6 / 2.9 ms | `bench/flight-before` |
| 2026-11-09 | **Linux**, the same three⁷⁷ | low, 2 runs | **0.44% / 0.37%** | **5.8% / 5.6%** | **14% / 10%** | 3.1 / 3.6 ms | `5b29370` |
| 2026-11-09 | **Linux**, before⁷⁷ | down, 2 runs | 22.80% / 21.81% | 97.9% / 97.9% | 42% / 37% | 3.4 / 3.3 ms | `bench/flight-before` |
| 2026-11-09 | **Linux**, the same three⁷⁷ | down, 2 runs | **0.79% / 0.79%** | **24.0% / 24.0%** | **5% / 5%** | 3.6 / 4.3 ms | `5b29370` |
| 2026-11-10 | **Linux**, swap lag measured (no behaviour change, #378)⁸⁷ | low, 2 runs | 0.18% / 0.20% | 1.67% / 2.73% | 8% / 8% | 2.1 / 2.1 ms | `8699d1d` |
| 2026-11-10 | the same⁸⁷ | high | 0.21% | 7.34% | 2% | 2.8 ms | `8699d1d` |
| 2026-11-10 | the same⁸⁷ | down | 0.57% | 21.35% | 3% | 3.2 ms | `8699d1d` |
| 2026-11-10 | the same⁸⁷ | toward a peak (`--toward-peak`), 30 s | 0.20% | 2.21% | 6% | 2.5 ms | `8699d1d` |
| 2026-11-10 | **macOS, Apple M3** (8 GB, Metal), item 0's low flight, 1280×720 to sit beside the rows above⁸⁸ | low, 2 runs | **0.10% / 0.11%** | **1.46% / 1.47%** | **4% / 4%** | 2.7 / 2.9 ms | `874c771` |
| 2026-11-10 | **macOS, Apple M3**, the same flight at 1920×1080 — what `check-phase-gate.sh` itself runs⁸⁸ | low, 2 runs | 0.10% / 0.09% | 1.49% / 1.50% | 4% / 4% | 2.7 / 2.8 ms | `874c771` |
| 2026-11-11 | **macOS, Apple M3**, the same 1080p flight after #379's parts 2 and 3 and #405, quiet machine⁸⁹ | low, 2 runs | 0.09% / 0.11% | 1.49% / 1.50% | 4% / 4% | 2.6 / 2.7 ms | `0ab0cc3` |
| 2026-11-11 | **macOS, Apple M3**, the same 1080p flight at main (A of the A/B for #398 PR A), quiet machine⁹⁰ | low, 3 runs | 0.10% / 0.10% / 0.10% | 1.49% / 1.49% / 1.49% | 4% / 4% / 4% | 2.5 / 2.5 / 2.5 ms | `16d153f` |
| 2026-11-11 | **macOS, Apple M3**, the same flight at PR A (B), quiet machine⁹⁰ | low, 3 runs | 0.11% / 0.10% / 0.10% | 1.49% / 1.49% / 1.49% | 4% / 4% / 4% | 2.6 / 2.6 / 2.6 ms | `cdc1d08` |
| 2026-12-21 | **Windows, RTX 4060**, the low flight at its fixed height, **inside the rock of the new land: not a measurement of the game**¹³⁸ | low, 2 runs | 6.26% / 6.29% | 33.86% / 46.66% | 38% / 38% | 4.0 / 3.6 ms | `22ae428` |
| 2026-12-21 | **Windows, RTX 4060**, the gate's flights over the ground of the new land (`--path low`); 0 holes, 0 flicker, 0 first load¹³⁸ | low, 2 runs | 0.03% / 0.03% | 0.22% / 0.22% | 0% / 0% | 3.7 / 4.5 ms | *(this PR)* |
| 2026-12-21 | **Windows, RTX 4060**, the gate's flights over the ground of the new land (`--path high`); 0 holes, 0 flicker, 0 first load¹³⁸ | high, 2 runs | 0.02% / 0.02% | 0.36% / 0.36% | 0% / 0% | 4.5 / 5.6 ms | *(this PR)* |
| 2026-12-21 | **Windows, RTX 4060**, the gate's flights over the ground of the new land (`--path down`); 0 holes, 0 flicker, 0 first load¹³⁸ | down, 2 runs | 0.08% / 0.08% | 0.95% / 0.94% | 0% / 0% | 3.5 / 3.5 ms | *(this PR)* |
| 2026-12-21 | **Windows, RTX 4060**, the gate's flights over the ground of the new land (`--path peak`); 0 holes, 0 flicker, 0 first load¹³⁸ | toward the peak, 2 runs | 0.04% / 0.04% | 0.23% / 0.23% | 0% / 0% | 4.8 / 3.4 ms | *(this PR)* |
| 2026-12-24 | **macOS, Apple M3**, between a canyon's walls (`--path canyon`), 1280×720; 1 hole frame in 1,196 / 1,197¹⁴³ | canyon, 2 runs | 0.36% / 0.41% | 1.75% / 2.60% | 10% / 12% | 2.9 / 2.9 ms | `55d3730e` |

### A fast flight — what a frame costs while the detail changes (`--bench flight`)

Canyon walls, 73 blocks/s, 12 s. CPU a frame and the frames slower than 60 FPS
(#492¹⁴⁶). Only the Windows laptop so far.

| Date | Change | CPU/frame mean | CPU/frame p99 | Frames over 16.7 ms | Commit |
|---|---|---|---|---|---|
| 2026-12-24 | **Windows, RTX 4060**, main before the dissolve¹⁴⁶ | 7.95 ms | 30.1 ms | 52 of 367 | `6e082a42` |
| 2026-12-24 | **Windows, RTX 4060**, blocks dissolve (#612)¹⁴⁶ | 7.00 ms | 28.7 ms | 41 of 445 | *(#612)* |
| 2026-12-24 | **Windows, RTX 4060**, the far land answers a change of detail for less¹⁴⁶ | 5.04 / 5.46 ms | 19.4 / 26.1 ms | 14 of 486 / 22 of 468 | *(this PR)* |
| 2026-12-24 | **Windows, RTX 4060**, the same with level 0 farther out, which stays off¹⁴⁶ | 8.04 / 8.21 ms | 34.3 / 32.7 ms | 50 of 413 / 55 of 409 | *(this PR, switched on)* |

### Holes while flying — nothing drawn where land belongs (`--bench flight`)

The owner's worst complaint in phase 3 (block 3.0a): *"laag detail niveau, dan
is het weg, heel kort daarna laadt het op een hoger niveau"*. The same flights,
with frames cleared to magenta, a colour the land never takes. **Hole frames**
counts every frame of the real-time pass in which a pixel that showed land
shows nothing for at most half a second and then shows land again. **Visible**
counts the frames where that is over 0.1% of the screen. **Kept** compares
the kept frames (every 0.25 s) with the finished frame: nothing where the
finished frame has land. Linux (GTX 1060 Max-Q), 1280×720, High. Details in ⁷⁹.
From ⁹⁸ on, a hole also needs the finished frame to show the pixel inside land.

| Date | Change | Flight | Hole frames | Visible (> 0.1%) | Worst frame | Kept with a hole, worst | Commit |
|---|---|---|---|---|---|---|---|
| 2026-11-09 | before⁷⁹ | low, 3 runs | 1,194 / 1,195 / 1,192 of ~1,196 | 25 / 27 / 24 | 0.23% | 18 / 17 / 17, 0.25% | `main` + measurement |
| 2026-11-09 | **the far terrain gives ground to the voxels only once they draw it**⁷⁹ | low, 2 runs | 1,198 / 1,198 | **0 / 0** | **0.026%** | 14 / 15, 0.04% | *(this PR)* |
| 2026-11-09 | before⁷⁹ | high: from (8, 400, 8) along (1, −0.35, 0.3), 3 runs | 673 / 663 / 653 of ~1,198 | 22 / 22 / 26 | **1.77%** | 1 / 1 / 1, 0.82% | `main` + measurement |
| 2026-11-09 | **the same**⁷⁹ | high, 2 runs | 663 / 669 | **0 / 0** | **0.003%** | 1 / 1, 0.001% | *(this PR)* |
| 2026-11-09 | before / after⁷⁹ | down, 3 / 2 runs | 890 / 888 / 892 / 897 / 893 of ~893 | 0 everywhere | 0.004–0.005% | 2–4, 0.002% | |
| 2026-11-09 | before⁷⁹ | toward a peak: level at its top, from 900 blocks, 30 s (`--toward-peak`), 3 runs | 1,255 / 1,285 / 1,279 of ~1,790 | 0 / 0 / 0 | 0.024% | 1–2, 0.022% | `main` + measurement |
| 2026-11-09 | **the same**⁷⁹ | toward a peak, 2 runs | 1,248 / 1,296 | 0 / 0 | **0.001%** | 2–3, 0.000% | *(this PR)* |
| 2026-11-09 | *Holes counted only inside land from here on*⁸⁰ — before (`far_hole` reverted) / after | low, 1 run each | 703 / 695 | 19 / **0** | 0.19% / **0.005%** | 24 / 14, 0.21% / 0.016% | `main` |
| 2026-11-09 | the same⁸⁰ | high | 652 / 654 | 23 / **0** | 1.76% / **0.002%** | 1 / 2, 0.82% / 0.001% | `main` |
| 2026-11-09 | the same⁸⁰ | down | 897 / 895 | 0 / 0 | 0.004% / 0.004% | 2 / 2, 0.002% / 0.001% | `main` |
| 2026-11-09 | the same⁸⁰ | toward a peak | 1,278 / 1,249 | 0 / 0 | 0.023% / 0.001% | 3 / 4, 0.022% / 0.000% | `main` |
| 2026-11-09 | **Voxel quads sealed against T-junction cracks** (corners moved out 0.05 px)⁸¹ — `main` / sealed | down, 1 run each | 897 / **7** | 0 / 0 | 0.004% / **0.000%** | 3 / **0** | *(this PR)* |
| 2026-11-09 | the same⁸¹ | low | 673 / **330** | 0 / 0 | 0.005% / 0.004% | 13 / 10, 0.015% | *(this PR)* |

The M3's flights (gate item 0's low, high, toward-a-mountain and down flights, counted by the same rules) are not in this table: they sit in the footnotes of its own table, 101, 104 and 105.

## Detailed run logs

Kept for the notable/first runs; the tables above are the quick trend view.

### 2026-07-18 — Windows 11 desktop/laptop (RTX 4060 Laptop GPU), commit `0ab6034`

```
GPU: AdapterInfo { name: "NVIDIA GeForce RTX 4060 Laptop GPU", vendor: 4318, device: 10400, device_type: DiscreteGpu, driver: "NVIDIA", driver_info: "581.42", backend: Vulkan }
world: 137 chunks meshed, 22788 triangles
rendering 1920x1080, 137 chunk draw calls
=========== BENCHMARK RESULT ===========
frames            : 2000
throughput        : 8097 FPS (sustained, pipelined)
CPU submit / frame: avg 0.083 ms | p50 0.064 | p99 0.350
chunks drawn      : avg 137.0 / 137 (frustum-culled)
========================================
```

**Notes:** first benchmark run after setting up the toolchain (Git + rustup)
fresh on this machine. 8.1k FPS is ~8x the M1 gate — CPU submit cost is
essentially noise at 0.08 ms/frame, so at this scene size we're nowhere near
CPU- or GPU-bound.

### 2026-07-18 — macOS, Apple M3 (8 GB, integrated GPU, Metal), commit `c6921e9`

```
GPU: AdapterInfo { name: "Apple M3", vendor: 0, device: 0, device_type: IntegratedGpu, driver: "", driver_info: "", backend: Metal }
world: 137 chunks meshed, 22788 triangles
rendering 1920x1080, 137 chunk draw calls
=========== BENCHMARK RESULT ===========
frames            : 2000
throughput        : 9242 FPS (sustained, pipelined)
CPU submit / frame: avg 0.070 ms | p50 0.050 | p99 0.246
chunks drawn      : avg 137.0 / 137 (frustum-culled)
========================================
```

**Notes:** the integrated M3 GPU actually edges out the RTX 4060 laptop at this
scene size (9.2k vs 8.1k FPS), confirming we're bound by neither GPU here: the
frame is dominated by pipeline/submit overhead, and the M3's lower CPU submit
cost (0.070 vs 0.083 ms) is what shows up. Discrete-GPU advantage should only
appear once the scene gets meaningfully heavier.

### 2026-07-19 — macOS, Apple M3, M3.5 Step 1 (chunk arena + indirect), commit `41e38f5`

Before/after on the same machine, heavy 1,349-chunk scene, one representative run
of each (see footnote ³ for the run spreads):

```
# BEFORE — one draw call per chunk (8b5467e)
rendering 1920x1080, 1349 chunk draw calls
throughput        : 2844 FPS (sustained, pipelined)
CPU submit / frame: avg 0.317 ms | p50 0.285 | p99 0.599
chunks drawn      : avg 1321.9 / 1349 (frustum-culled)

# AFTER — one multi_draw_indexed_indirect over the shared arena (41e38f5)
multi_draw_indirect: true
region radius 12: 1349 chunks meshed, 217550 triangles (arena v 435100/4000000, i 652650/6000000)
rendering 1920x1080, 1349 chunks via 1 multi_draw_indirect
throughput        : 3297 FPS (sustained, pipelined)
CPU submit / frame: avg 0.199 ms | p50 0.175 | p99 0.535
chunks drawn      : avg 1321.9 / 1349 (frustum-culled)
```

**Notes:** collapsing ~1,349 draw calls into one indirect submit cut CPU/frame by
~37% (0.317 → 0.199 ms) with identical rendered output. What's left of CPU/frame is
mostly the CPU frustum cull writing the indirect list — the work **#28** hands to a
compute shader. The `--caps` spike (#26) confirmed both target backends support
`MULTI_DRAW_INDIRECT`; Metal lacks only `MULTI_DRAW_INDIRECT_COUNT`, which Step 2
will need a fallback for.

⁴⁰ **The replica costs nothing measurable, and that was the thing to check.**
The client now holds its own `World` (`RESEARCH_MULTIPLAYER.md` §8.2), so the
worry was two of them: twice the terrain generation, twice the memory.

CPU/frame moved 0.622 → 0.628 ms, which is inside this scene's run-to-run
scatter. The reason it is free is the design's own argument made concrete:
**terrain is a pure function of the seed, so nothing is copied.** The replica's
`WorldGen` is the same cheap seeded noise, and it is only ever evaluated for
chunks the client actually meshes — which is exactly the set it was already
meshing. What the replica adds is an edit `BTreeMap` and a block-entity map,
both of which are empty on a fresh world and small on any world.

p99 moved 1.04 → 1.22 ms, and the honest reading is that this scene's p99 is
noisy rather than that a regression is hiding in it: the avg is what carries
signal at this scale (see ¹), and the per-frame work added is one drain of an
empty `Vec`.

⁴⁵ **Six PRs and a played multiplayer session later, and nothing measured
moved.** Both machines were re-run after `--connect`, player figures, per-machine
shirt colours, a large `game.rs` refactor and a mining retune had landed. Nodes
and triangles are identical on both; the scene has not changed since ⁴³.

| | CPU/frame before | after | FPS before | after |
|---|---|---|---|---|
| macOS M3 | 0.623 ms | 0.611 ms | ~1,109 | ~1,112 |
| Windows RTX 4060 | 0.136 ms | 0.124 ms | ~2,506 | ~2,774 |

**Read neither as an improvement.** Windows is +10.7% FPS, which sounds like
something until you notice this file has already recorded 2,469 and 2,746 on
functionally identical code — an 11% spread. This sits inside it. macOS moved
0.4%. The honest summary of a gate re-run is *no regression*, which was the
question, and that is what these numbers say.

**A separate thing this session established, which no row can show.** The game
window on the M3 runs at exactly 60 while `--bench` reaches ~1,112 on the same
machine. Those are not two measurements of the same thing: `--bench` renders
offscreen and never presents (`bench.rs` asks for an adapter with
`compatible_surface: None`), so it measures drawing, not delivery.

Three machines, asked what their surface offers:

| | offered | resolved to | window FPS |
|---|---|---|---|
| Windows RTX 4060, Vulkan | Fifo, FifoRelaxed, Mailbox, Immediate | Mailbox | ~5,000 |
| Linux GTX 1060, Vulkan | Mailbox, Fifo | Mailbox | ~2,000 |
| macOS M3, Metal | Fifo, Immediate | **Immediate** | **60** |

Both machines that get Mailbox run fast; the only one that gets Immediate sits
on exactly its refresh rate. So Metal's `Immediate` appears to present at display
sync in practice. Measured on three machines, not diagnosed on one, and **not
fixed** — it does not touch the gate, which never presents.

The code now picks a concrete mode from `caps.present_modes` instead of asking
for `AutoNoVsync`. That changes no number; it means the log can say what was
chosen, where reading `config.present_mode` back only ever echoed the request.

⁴⁴ **The first Windows measurement of *this* scene, and it must not be read
against the row above it.** The Windows table stopped on 2026-08-24 at 1,585
nodes and 758,754 triangles. This one is 3,138 and 912,964 — a different world,
because the height limit was removed in between (see ³⁸). Nodes roughly doubled;
comparing FPS across that is comparing two scenes.

Recorded because the gap nearly produced a false claim. Reading the last
*macOS* row (`bbb09c2`, 0.630 ms) as though it were the last Windows one made
0.136 ms look like a **4.6× speedup from fifteen blocks of server and netcode**,
which is not a thing that happens. The two numbers are two machines: an M3's
integrated GPU and an RTX 4060.

That is the same defect phase 1's closeout recorded as #123 — *"a benchmark row
sat in the wrong machine's table, which made a hardware difference read as an
unexplained 4× speedup on identical code"*. Second time, and the warning was in
the file both sessions were reading. Last time a row was in the wrong table;
this time the right table was read wrong. The lesson is the one this file
already argues, and it is apparently worth arguing twice: **a number without its
machine attached is not a measurement.**

The comparable macOS row is `397a653` at 0.623 ms. An M3 and an RTX 4060 being
4.6× apart on a submit-bound scene is unremarkable.

⁴³ **Five more blocks, and the scene is still untouched — and this is the last
row before phase 2's gate closed.** Prediction and reconciliation (2.13),
untrusted clients (2.14), server-side mining time, per-player atomic saves and
saving off the tick loop (2.15), and sharding (2.16).

3,138 nodes and 912,964 triangles again, identical to the four rows above.
CPU/frame 0.628 → 0.623 ms and 1,108 → 1,109 FPS are scatter.

Two of those blocks put real work into the tick and it does not show here, for
reasons worth stating rather than assuming:

- **Server-side mining** raycasts once per player per tick while a break button
  is held. The benchmark has one player who is not holding anything, so it
  measures the cost of the check and not of the work — and the check is a map
  lookup.
- **Saving off the tick loop** moves file writes to another thread. The
  benchmark never saves, so this row says nothing about it either way. The claim
  that the tick no longer waits for the disk is structural (`commit` runs on a
  spawned thread), not something these numbers support.

What none of these rows measure is the thing phase 2 actually changed: the cost
of *many* clients. There is one player in the benchmark, and interest
management, per-client views and shard handoff only start costing something when
there are clients and shards to have. Those have their own tests, and they
measure bytes and hashes rather than frames, because that is what those blocks
were built to bound.

⁴² **Three multiplayer blocks, and the scene is untouched — which is the whole
claim being checked.** Blocks 2.10 (the world holds many players), 2.11 (the
per-client view and interest management) and 2.12 (the transport) landed on
Windows; this is the first macOS measurement since `bbb09c2`, so it covers all
three at once.

3,138 nodes and 912,964 triangles, identical to the four rows above it. That is
the expected answer and it is worth having on the record anyway: none of these
blocks touch worldgen, meshing or the render path, so a change in either column
would have meant something had leaked across a seam it should not have.

CPU/frame 0.630 → 0.628 ms and 1,096 → 1,108 FPS are both inside this scene's
run-to-run scatter (see ¹ on why FPS ramps here). p99 reads 0.98 ms against the
previous row's 1.38, and that is scatter too rather than an improvement to claim
— this scene's p99 has swung between 0.86 and 1.38 ms across rows that changed
nothing about rendering.

What none of this measures is the cost of *many* clients. There is one player in
the benchmark, and per-client views only start costing something when there are
clients to have them. The scaling question has its own test
(`bytes_to_one_client_do_not_grow_with_the_player_count`), and it measures bytes
rather than frames, because bandwidth is the thing block 2.11 was built to bound.

⁴¹ **Replacing the platform's `sin`/`cos` with a polynomial costs nothing
measurable.** CPU/frame 0.628 → 0.630 ms, which is scatter.

That is not surprising once you count the calls: trigonometry runs **twice per
tick** (a look direction and a horizontal axis pair), or 120 times a second,
against ~3,000 chunk nodes of meshing and culling per frame. Four multiplies and
three adds, 120 times a second, is not measurable next to that.

Worth stating because the instinct is that a hand-rolled polynomial must be
slower than a hardware-assisted `sin`. It very well might be, per call — and it
does not matter, because this is not a hot path. What it buys is that two
machines cannot disagree about where a player is looking, which is not a
performance property at all.

⁵⁴ **The first Linux measurement — a third data point on the same scene
Windows and macOS already have (3,138 nodes, 912,964 triangles, radius 64,
band ±2, `2ab5fb6`).** This is issue #36's completion criterion: a Linux +
Vulkan benchmark baseline in this file, mirroring the existing Windows/Vulkan
and macOS/Metal rows. The machine is a laptop discrete GPU one tier below the
Windows RTX 4060 (a GTX 1060 Max-Q), on the same native-Linux Vulkan backend.

```
GPU: AdapterInfo { name: "NVIDIA GeForce GTX 1060 with Max-Q Design", vendor: 4318, device: 7200, device_type: DiscreteGpu, driver: "NVIDIA", driver_info: "580.178.04", backend: Vulkan }
SUMMARY: 1474 FPS | CPU/frame avg 0.214 ms (p99 0.883) | 2730/3138 nodes | 1000-FPS gate MET
```

Sitting between the two existing rows on the same scene — macOS/M3 ~1,109 FPS
/ 0.623 ms, this GTX 1060 ~1,474 FPS / 0.214 ms, Windows/RTX 4060 ~2,469 FPS /
0.136 ms — is the expected shape: a mid-tier discrete GPU between an
integrated one and a newer discrete one, all three clearing the 1,000-FPS gate
on the same, unchanged geometry. Nothing about the engine is being measured
here; the point of this row is that a third machine now exists to catch a
Vulkan-specific regression Windows alone would not.

⁴⁶ **Seven PRs from the owner's first long play session, and the measured path
did not change.** Upright side textures (#240), grass drops soil and wheel
scrolling (#241), screens release the mouse and no autojump (#242), crosshair
and item names (#243), a cobble block and tenfold fuel (#244), crack overlay
(#245), item icons (#246). The bench passes no HUD, no cracks and no icons, and
#240 changes only which corner of a quad gets which texture coordinate -- same
vertex count, same geometry (3,138 nodes, 912,964 triangles, identical to the
row above). Three back-to-back runs, showing the usual warm-up ramp this file
warns about:

```
SUMMARY: 2466 FPS | CPU/frame avg 0.145 ms (p99 0.522) | 2730/3138 nodes | 1000-FPS gate MET
SUMMARY: 2637 FPS | CPU/frame avg 0.137 ms (p99 0.482) | 2730/3138 nodes | 1000-FPS gate MET
SUMMARY: 2674 FPS | CPU/frame avg 0.131 ms (p99 0.482) | 2730/3138 nodes | 1000-FPS gate MET
```

The row records the last. Against `9dee4a6` that is +0.007 ms CPU/frame
(+6%) and ~-100 FPS, still falling run over run -- inside the spread this
machine has shown on unchanged geometry (0.124-0.136 ms across ⁴⁴ and ⁴⁵), and
not attributable to code the bench executes. Read it as unchanged.

⁴⁷ **The first optimisation from measuring where the triangles go, rather than
from drawing less.** `crates/world/examples/geometry_census.rs` sorted every
quad of this scene: **27.9% faced a solid cell** -- walls where two solid nodes
meet, emitted because each node was meshed without looking at its neighbour --
23.3% were cave walls, 48.8% surface. Nodes now leave out a border face when
the outside cell is solid for every level of detail a neighbour could be drawn
at (same, one coarser, one finer), so no neighbour can open a hole the face
would have closed (`where_two_nodes_meet_every_visible_solid_cell_has_a_face`
walks shared planes at every level pairing; removing either the coarser or the
finer check makes it find a hole).

```
before  SUMMARY: 2674 FPS | CPU/frame avg 0.131 ms (p99 0.482) | 2730/3138 nodes   912,964 tris
after   SUMMARY: 4160 FPS | CPU/frame avg 0.102 ms (p99 0.440) | 1671/1969 nodes   674,484 tris
after, 3840x2160: 2726 FPS (was 1539)
```

Triangles -26%, and **1,169 nodes had nothing left to draw at all** (solid rock
below the surface), so draws fell 37% too. FPS +56% at 1080p and +77% at 4K,
where the removed faces had also been costing fill. Surface triangles are
unchanged (445k before, 451k after), which is the check that nothing visible
went. Meshing costs +19% single-threaded (1.38 s -> 1.64 s for the region), on
the worker pool.

⁴⁸ **Slower, because it draws terrain that was missing.** The level rings were
resolved each on its own grid, excluding the finer ring by a rounded-down node
radius: 603 of the 14,641 chunks within 60 of the player belonged to no node
(chunk 11 and chunks 36-39 out, all the way round) and 148 to two. The
`lod_boundary` golden had shown the gap for as long as it existed, as a trench
with grey walls; once covered border faces were left out (⁴⁷) it became a hole
through the ground. The rings are now an octree -- coarse nodes split into
eight children while they reach inside the finer ring -- so every chunk
belongs to exactly one node, and a test says so at four positions.

```
before  SUMMARY: 4160 FPS | CPU/frame avg 0.102 ms | 1671/1969 nodes   674,484 tris
after   SUMMARY: 3885 FPS | CPU/frame avg 0.107 ms | 1831/2174 nodes   738,078 tris
```

+9% triangles and +10% nodes are the filled gaps, less the removed overlaps.

⁴⁹ **The world is drawn in every direction now, and the default bench measures
that.** The ±2 chunk-layer band is gone: the outer radius is a cube, and detail
coarsens twice as fast vertically as horizontally (`VERTICAL_LOD_SQUASH`). The
bench's default follows the game; `--band` reproduces the rows above. New
`--eye X,Y,Z` puts a first-person camera somewhere real, turning on the spot,
because the orbit above the region is a view no player has.

```
default (orbit, 3D)   SUMMARY: 2964 FPS | CPU/frame avg 0.128 ms | 3684/4377 nodes   1,015,554 tris
--band  (orbit)       SUMMARY: 4121 FPS | CPU/frame avg 0.104 ms | 1831/2174 nodes     738,078 tris
--eye 8,40,8          SUMMARY: 6138 FPS | CPU/frame avg 0.085 ms                       877,392 tris
--eye 8,300,8         SUMMARY: 12860 FPS | CPU/frame avg 0.051 ms                      237,844 tris
--eye 8,-150,8        SUMMARY: 7473 FPS | CPU/frame avg 0.086 ms                       972,218 tris
--band --eye 8,300,8  0 nodes -- the bug: 300 blocks up, nothing drawn at all
```

The orbit sees the whole region at once and is the worst case; it pays ~28%
over the band for drawing what the band left out. How the squash was chosen,
same four views (FPS / triangles):

| view | squash 2 | squash 4 | squash 8 |
|---|---|---|---|
| orbit | 2,894 / 1.02M | 3,760 / 747k | 3,364 / 744k |
| eye at y=40 | 5,603 / 877k | 6,293 / 611k | 5,497 / 594k |
| eye at y=300 | 12,541 / 238k | 15,289 / 129k | 15,654 / 129k |
| eye at y=-150 | 5,096 / 972k | 6,985 / 487k | 6,203 / 352k |

4 is faster, but caves exist only at full detail and it keeps that only 40
blocks up and down, so the bottom of a shaft turns to solid rock; 2 keeps 80.
An earlier version squashed the *radius* too, and at squash 8 a camera 300 up
drew nothing -- what is drawn is a cube, only how finely is squashed.

Meshing the whole default region single-threaded: 1.85 s with the band, 4.96 s
now, most of it rock that meshes to nothing; nodes wholly above the tallest
generated block are skipped without generating.

⁵⁰ **What cannot be seen is not generated, meshed, uploaded or drawn.** A
search outward from the camera's node crosses from node to node only where air
inside joins the faces (`FaceLinks`), and never steps against a direction it
has already taken -- which no straight line of sight does, so nothing visible
is lost (`every_node_a_line_of_sight_hits_is_visible`: ~1,200 rays each from three
cameras through a world with caves and levels of detail). Radius 64, first-person
views, squash 2:

```
view            before (no culling)                 after
eye y=40        6138 FPS, 877,392 tris              7310 FPS, 615,408 tris   9,593 of 16,330 nodes reachable (most are sky)
eye y=300       12860 FPS, 237,844 tris             12848 FPS, 237,844 tris  nothing below to hide
eye in a cave   --                                  6732 FPS, 1,524 tris     11 of 16,330 nodes
eye in rock     7473 FPS, 972,218 tris              12985 FPS, 28 tris       7 of 16,330 -- nothing to see
```

The orbit view sits outside the region, where there is no node to search from,
and draws everything as before. The bench generates every node to measure; the
game generates only the ones the search reaches, which is the part that makes
caves at every level of detail affordable next.

⁵¹ **A cave you could see from a mountain is there from a mountain.** Coarse
cells now take the majority of their blocks (terrain judged at the middle of the
cell, caves by the majority of eight samples, the top cell wearing grass), and
caves are carved in coarse nodes down to `DISTANT_CAVE_DEPTH` = 24 blocks below
the surface: the mouth and the start of the passage. Deeper, a distant node is
rock until the player comes close.

The owner chose that depth limit after the first version, which carved caves at
every depth in every node, halved the gate's orbit (1,465 FPS, 1.99M triangles:
through the region's cut edges it drew the whole volume's caves) -- "in de verte
niet super gedetailleerd en tot heel diep". Three alternating runs against
`main` (with mountains), median FPS:

```
view            main                         this
orbit           3480, 592,540 drawn          3920, 480,547 drawn
eye y=40        5919, 147,724                6239, 167,988     (noisy, CPU-bound)
eye y=300       8265, 89,505                 5056, 102,664     (range 5002-6745)
```

The bench now fails outright on an exhausted arena or an empty scene instead of
reporting the frame rate of a world with parts missing. The arena stays at 4M
vertices: the peak is 1.8M.

⁵² **A face pointing away from the camera is no longer sent to the GPU at all.**
Back-face culling already kept those triangles off the screen, but only after
every one of their vertices had been through the vertex shader. Meshes now come
grouped by face direction (`Mesh::group_by_face`), and a node draws only the
directions the camera could be in front of (`arena::faces_facing`): one of each
opposite pair for a node the camera is outside of. The same technique Sodium
calls block face culling; Nick McDonald measured 22% with it.

Five alternating runs of `main` and this branch, median FPS:

```
view               main     this     triangles drawn (orbit)
orbit              2991     3592     1,015,554 -> 573,298
eye y=40           4893     4881
eye y=300          12923    13002
eye y=40, 4K       3244     3231
```

+20% where the GPU's vertex work is the limit (the gate's orbit, and on the
M3 more of the frame is), and no change where the CPU is. CPU per frame rises
0.122 -> 0.168 ms: the per-direction draw list. It is still not the limit.

⁵³ **Mountain ranges in the height field.** Ranges hundreds of blocks across rise
out of the hills (ridged noise under a broad region mask), peaking around y = 240
with cliff steps of up to 7 blocks; ~20% of the world is raised, ~4% above
y = 150 (`mountain_census` example). The default seed's spawn stays in the hills
and the nearest range starts ~370 blocks off, which keeps every test framed on
the origin unchanged -- no golden image or pinned hash moved.

Three alternating runs against `main`, median FPS:

```
view               main     mountains
orbit              3721     3451     (1,015,554 -> 1,110,830 triangles; 4,377 -> 4,506 nodes)
eye y=40           5009     5859     (noisy, CPU-bound)
eye y=300          12907    7949     there is now something to see from up there: 55k -> 90k triangles drawn
```

`radius_64_smoke` settles in 20.6 s locally.

⁵⁵ **The M3 catches up, and the gate's tightest machine gains the most.** The
macOS table had not moved since `b5dcfec`; everything between it and `3b52c49`
was aimed at drawing less -- covered border faces left out (#250), rings that
tile exactly (#251), a 3D octree with no vertical band (#252), visibility
culling (#253) and its sub-block search off the main thread (#254), faces turned
away from the camera left out (#257) -- and then two features that add geometry
back: caves at every level of detail (#255) and mountains (#259).

Three back-to-back runs of `--bench 64`, same machine, nothing else running:

```
                  b5dcfec          3b52c49
FPS               ~1,112           1545 / 1568 / 1587
CPU/frame avg     0.611 ms         0.442 / 0.439 / 0.441 ms
CPU/frame p99     ~1.08 ms         0.976 / 0.940 / 0.707 ms
nodes             3,138            2,219 meshed, 1,782 drawn
triangles         912,964          901,932 meshed, 480,547 drawn
```

**CPU per frame is the comparable number** (see ¹): **0.611 -> 0.441 ms, -28%**,
on a scene of almost exactly the same triangle count -- 901,932 against 912,964.
Of those, 480,547 reach the GPU, which is what #257 bought and what an M3 feels
most: the gate's orbit was the view where more of the frame is vertex work. FPS
rises across the three runs as the clocks ramp, so ~1,568 is the median, not a
peak.

The phase-1 gate is **12/12 PASS** here at `3b52c49`, its own `--bench 64` step
reporting 1,576 FPS. That moves the M3's margin over the 1,000-FPS criterion
from **~1.11x** at the phase-2 closeout to **~1.57x** -- and the M3 is the
machine that decides whether the gate holds, being the only one of the three
without a discrete GPU.

Arena occupancy at this scene, recorded because
`docs/PROPOSAL_VERTICAL_WORLD.md` §2.1 names capacity as the binding constraint
on taller worlds: **v 1,803,864/4,000,000, i 2,705,796/6,000,000, d
2,219/16,384** -- 45% of the vertex arena and 14% of the draw slots, with
mountains already in the world. Nothing is being silently dropped.

The visibility search costs 9.2 s for the bench's 65 camera positions, off the
render path and before the measured frames; it is not in the numbers above.

**What this machine does under sustained load, measured because the phase-2 gate
went red on it at this very commit.** Same binary, same commit, and every run
drew the identical scene (1,782 of 2,219 nodes):

```
condition                                   FPS               CPU/frame   p99
cold, machine idle                          1540 1568 1582 1587   0.441 ms   0.70-0.98
partway recovered                           1100                  0.477 ms   0.81
immediately after `cargo test --all`          679  861             0.546-0.674  1.40-1.50
inside check-phase-gate.sh 2 (two runs)       623  681             --         --
```

The scene does not change, so this is the machine: an M3 with 8 GB throttling and
paging (436k pageouts over the session), both its CPU and its GPU side degrading
together. Windows measured 3,982 FPS and 12/12 on the same commit. `b5dcfec`
passed this gate at a *lower* cold number (1,112), which is the clearest sign
that hot-vs-cold dominates the scene: the same 2.3x factor would have put it
under 500.

`check-phase-gate.sh` takes **one** `--bench 64` run, placed immediately after
`cargo test --all` and clippy -- which on this machine is the worst available
moment. Recorded here rather than fixed: what a gate asserts is the project
owner's to change, never an agent's (`CLAUDE.md`), so this note is the evidence
for that decision and not the decision. Phase 2's other 15 criteria pass on this
commit, including the survival replay and all five multiplayer ones.

Kept from the superseded copy of ⁵¹ that the duplication carried, because it is
measured and recorded nowhere else: **how far the visibility search still is from
what is really seen** (`visibility_grain` example, surface view) — the sub-block
search keeps 1.25M triangles, while the nodes ~39k actual rays hit hold 326k.
That gap is what screen-space occlusion would close, and it was the open question
in [#256](../../pull/256): the hi-Z pyramid was a net loss on an RTX 4060 once
#257 landed, and its own conclusion was that the M3 — GPU-bound, tile-based, no
discrete card — is the machine that decides.

**Measured here, and the answer is no.** `e5ed61a` cherry-picked onto `3b52c49`
(branch `perf/occlusion-on-the-m3`, all render tests green including
`occlusion_culling_never_changes_the_image`), alternating runs of one binary with
and without `--no-occlusion`, median FPS:

```
view                  occlusion ON    OFF       triangles: face-culled -> occluded
orbit (the gate)      1035            1570      480,547 -> 445,896   (7% saved)
eye y=40              2020            3862      167,988 -> 150,516   (10%)
eye y=300             2672            5106      102,664 -> 101,063   (1.6%)
eye y=40, 4K           796            2020      167,988 -> 152,668   (9%)
```

The pyramid culls correctly; there is nothing left for it to find. #253/#254 and
#257 already took that ground, on the CPU, for free -- on the 4060 before #257
the same code saved 31%. And the cost is *worse* on a weak GPU, not better: the
pyramid is itself GPU work that scales with pixels, and at 4K it takes 60% of the
frame. CPU/frame doubles where the readback is not hidden (0.160 -> 0.333 ms at
y=40; 0.344 -> 0.868 ms at 4K).

**The number that settles it: with occlusion on, the gate orbit is ~1,035 FPS**
against a 1,000-FPS criterion -- the margin in this row collapses from ~1.57x to
~1.04x, on the machine that decides the gate. A 7% triangle saving does not buy
that. Screen-space occlusion is not the way to close the 1.25M-vs-326k gap; a
cheaper search is.

⁵⁷ **Bench measurement tooling, package 1 -- the M3 row.** Measured on
`a539938` (final PR #266 head), idle machine, lid open, `--gpu-timing off`;
three orbit runs within 1,577-1,585 FPS (this row uses the median). `+0.02 ms`
over the `3b52c49` row above (0.441 -> 0.468 ms) is `set_camera` + the
frustum build moving inside the timed window, exactly as intended -- not a
regression, the bench counting CPU cost it was previously excluding.

`GPU/frame` is `n/a` here, deliberately: on Metal, `RenderPassDescriptor`'s
`timestamp_writes` resolves every sample invalid (`end` always exactly `0`,
`begin` plausible and advancing -- the end-of-pass sample is never written or
never resolved) and the sample-buffer-attachment machinery is not free even
though it produces nothing usable (~20% fewer FPS, +~30% CPU/frame measured
with it forced on). Filed as **#267**, linked to H11 (the wgpu 24 -> 30
upgrade) since Apple counter-sampling support has been revised in later wgpu
releases.

**`--gpu-timing auto` (the default) confirmed working on `a539938`**: seven
M3 views, all seven correctly reported "disabled after warmup" with FPS/CPU
matching this row (e.g. orbit 1080p 1568-1589 FPS / 0.466-0.474 ms). Getting
there took two more rounds after the first attempt: a single
`Maintain::Wait` doesn't reliably fire every pending `map_async` callback on
Metal within warmup's short window (fixed by polling further,
`GpuTimer::drain_after_wait`), and a broken backend can still produce a
handful of coincidentally non-zero "valid"-looking samples per 200-frame
warmup (1-7 seen across the seven runs) that are not real readings -- so
`--gpu-timing auto` only stays enabled when warmup was *entirely* clean
(zero invalid samples), not merely "at least one valid" (see
`should_disable_gpu_timing` in `bench.rs`).

Other M3 views at the same commit, `--gpu-timing off`, GPU/frame n/a
throughout:

```
view                     FPS    CPU/frame avg (p99)   draws (nodes)
orbit 480x270           1789    0.415 ms (0.962)      3945
orbit 3840x2160         1362    0.546 ms (0.993)      3945
eye 8,40,8 1080p        3577    0.215 ms (0.712)      1325 (592/1940)
eye 8,40,8 480x270      5455    0.137 ms (0.266)      1325
eye 8,40,8 3840x2160    2069    0.363 ms (0.633)      1325
```

⁵⁶ **Bench measurement tooling, package 1 of the cross-session engine review.**
Not directly comparable to the 2026-09-11 row above: that one used `--band`
(the old fixed ±2 slab, 3,138 chunks); this one is the plain default, which is
the same squash-streamed scene the M3 rows above measure (2,219 meshed nodes,
1,782 drawn, 901,932 triangles meshed / 480,547 drawn) -- so it lines up with
those, not with this table's own prior row.

Linux (i7-8750H, GTX 1060 Max-Q, Vulkan 580.178.04) had no reference GPU/frame
number to compare against before this package, since the bench did not measure
one. Three back-to-back `--bench 64` runs on the final commit (`401a9e5`),
nothing else running:

```
FPS               1961 / 1876 / 2073
CPU/frame avg     0.268 / 0.289 / 0.260 ms
CPU/frame p99     1.016 / 0.968 / 0.888 ms
GPU pass avg      0.481 / 0.518 / 0.431 ms
GPU samples       1,024 of 2,000 measured frames (~51%) each run
draws             3,945 (of up to 3 x 1,782 = 5,346 possible)
peak RSS          ~1.0-1.4 GiB (grows with window size; not yet a table column)
```

GPU/frame (0.43-0.52 ms) exceeds CPU/frame (~0.27 ms) at this resolution on this
GPU -- the mobile 1060 is the bottleneck at 1080p here, unlike the M3 rows'
"CPU/frame moves with resolution" story above (¹⁴/⁵⁵-adjacent): on this machine
it is the *GPU* pass, not backpressure on submit, that grows with pixels (0.53
ms at 1080p up to 0.98 ms at 4K in the same session, CPU/frame flat at
0.26-0.34 ms throughout) -- which package 1 exists to be able to say for the
first time.

The 1,024/2,000 sample rate (not 2,000/2,000) is `GPU_TIMER_DEPTH`'s ring
running out of free slots faster than the GPU retires work -- the CPU submits
much faster than the GPU completes each frame's pass (the whole point of
"sustained pipelined throughput"), so most frames find every ring slot still
waiting on an earlier readback. Getting closer to full coverage is left for
package 2; the average/p99 above are already stable at this sample count.

Thermal check (`nvidia-smi`, per-run): 60 degC / 139 MHz idle before, 72 degC /
1,594 of 1,670 MHz boost after three runs, `hw_thermal_slowdown` and
`sw_thermal_slowdown` both `Not Active` throughout. Lid open, machine on a desk,
not throttling -- the spread above is ordinary submit-bound noise and clock
ramp (¹), not degradation.

`check-tests-can-fail.sh` on this package's final diff: 23 mutable lines, 3
survivors after six rounds of fixes -- see the PR for the full table,
including two bugs the mutation check itself surfaced along the way (a CI
failure on software GPU adapters, and a genuine test hang traced to an
unbounded `Maintain::Wait`). The three left: `main.rs`'s `--overlay`
flag-detection (consistent with every sibling flag's same untested shape),
`GpuTimer::begin_read`'s map-error guard (would need a real GPU map failure
to exercise), and one `gpu_line` message-wording branch reachable only via
`--gpu-timing on` forced against a broken backend during actual measurement.

⁵⁸ **`FrameUniform` + distance fog + one sun (package 2).** Fog on
throughout this row (`Lighting::fog_range` from `--bench`'s own
`view_radius`) -- there is no `--fog off` toggle, so the comparison against
⁵⁷'s fog-free baseline is package-to-package, not a same-commit flag flip.
Three back-to-back `--bench 64` orbit runs on `c34101e`: 1540/1762/1869 FPS,
CPU/frame 0.427/0.289/0.280 ms, GPU/frame 0.636/0.540/0.474 ms (all
1024/2000 samples, 0 invalid) -- the first run's higher numbers are the
usual cold-boost-clock pattern (¹), not fog; the table row uses the middle,
representative run.

Also measured, all fog-on: 4K orbit 911 FPS / 0.360 ms CPU / 1.049 ms GPU
(gate not met, as at radius 64 before this package); `--eye 8,40,8` 1080p
2378 FPS / 0.223 ms / 0.346 ms; `--eye 8,40,8` 4K 814 FPS / 0.332 ms /
1.103 ms. Every GPU/frame number here sits inside the noise band ⁵⁶ already
documented for this machine without fog (1080p orbit was 0.43-0.53 ms, 4K
~0.98 ms) -- one `distance()` and one `mix()` per fragment costs nothing
measurable, as expected for a package that adds no new geometry or draws.

New golden `fog_over_the_far_ring` (`crates/render/tests/golden.rs`) is
blessed on this machine -- Linux/Vulkan -- not the Windows/Vulkan the rest
of this file's goldens are blessed on (no Windows machine available this
session). Flagged for the cross-session review to confirm the cross-backend
delta once CI runs; every *other* golden, including the figure one, stayed
byte-identical despite figure.wgsl's sun direction actually changing, so no
re-bless was needed there.

Time-of-day (the original package-2 spec's item 5) is not in this row:
`FrameUniform` carries the field, fixed at `0.0` and unused, but the actual
day-length/night-existence question is gameplay, not engineering -- flagged
to the review and the owner rather than guessed at, deliberately left out
of this package's scope.

⁵⁹ **Package 2's fog, fixed for the M3 (cross-session review).** The peer
session's interleaved A/B on the M3 found ⁵⁸'s fog costing ~40% FPS
(1567→928 orbit) and the 1000-FPS gate failing on `main` there -- traced to
the `world_pos` varying's interpolation cost on Apple's tiled GPU, not the
fog math itself. `@builtin(position).w` is `1/w_clip` in the fragment stage
(a WGSL/WebGPU guarantee, unaffected by `reverse_z`'s z-row-only flip), and
for this projection `w_clip` *is* view-space depth -- so `1.0 /
in.clip_pos.w` recovers exactly what `world_pos` was there for, with no
extra varying. Same idea applied to the face normal: greedy-meshed faces
never bend across a triangle, so the interpolated-then-renormalized
`normal: vec3<f32>` became a flat `face: u32` indexing the same
`FACE_NORMALS` table -- less varying traffic for an identical answer
(byte-identical on every golden).

Three commits, three same-commit `--fog off`/`--fog on` measurement points
(the tool this fix adds first, so the A/B has no cross-commit noise):
`--bench 64` orbit, this machine (Linux/Vulkan, where the tiled-GPU cost
this fix targets does not exist, so these are a no-regression check, not
the fix's own evidence):

| commit | fog off (FPS / CPU / GPU) | fog on (FPS / CPU / GPU) |
|---|---|---|
| `9fae678` -- `--fog` flag added, shaders untouched | 1959 / 0.273 / 0.475 ms | 2062 / 0.266 / 0.427 ms |
| `bcad2b8` -- fog from `clip_pos.w`, `world_pos` gone | 1951 / 0.271 / 0.475 ms | 1919 / 0.285 / 0.493 ms |
| `d16d3e0` -- flat `face: u32`, no more `normal` varying | 1987 / 0.265 / 0.472 ms | 2086 / 0.265 / 0.419 ms |

Every number across all three commits and both flag states sits inside the
noise band ⁵⁶ already documented for this scene on this machine
(GPU/frame 0.43-0.53 ms at 1080p orbit) -- as expected, since the cost this
fix removes is specific to tile-based deferred rendering and this is an
immediate-mode desktop GPU. Also measured at `d16d3e0`, fog on: 4K orbit 982
FPS / 0.340 ms / 0.968 ms (gate not met, as at radius 64 before package 2);
`--eye 8,40,8` 1080p 2600 FPS / 0.222 ms / 0.321 ms; `--eye 8,40,8` 4K 822
FPS / 0.317 ms / 1.089 ms -- all consistent with, and slightly better than,
⁵⁸'s package-2 figures at the same views.

Golden `fog_over_the_far_ring` is re-blessed (radial → planar fog changes
the image at the screen edges: off-axis pixels have `distance > depth`, so
the plane fades in slightly later than the radial version did there, never
earlier -- visually confirmed before blessing, not just diffed). Every
other golden, including `figure.wgsl`'s output (unchanged, keeps radial
fog and the `normal` varying -- see the PR), stayed byte-identical; the
flat-face commit alone is byte-identical on *all* goldens including this
one, confirming it changes cost, not output.

**M3 re-run (peer session, interleaved, two rounds, `--bench 64` orbit) --
the fix confirmed on the machine it targets:**

| commit | FPS | CPU/frame |
|---|---|---|
| `1fcd449` -- before package 2's fog (≈⁵⁷) | 1565 / 1577 | 0.475 / 0.468 ms |
| `9a840dd` -- package 2 on `main` now | 939 / 939 | 0.785 / 0.785 ms -- **gate NOT MET** |
| `bcad2b8` -- fog from `w_clip`, `world_pos` gone | 1103 / 1109 | 0.670 / 0.667 ms |
| `d16d3e0` -- flat `face: u32` too | 1202 / 1207 | 0.612 / 0.614 ms -- **gate MET** |

Same-commit `--fog off`/`on` at `d16d3e0`: 1207/1194 FPS off, 1208/1213 FPS
on -- fog now costs nothing measurable on the M3 either, which is what the
toggle exists to show. The `world_pos` removal (commit 2) recovered 0.118 ms
of the 0.310 ms package 2 added; the flat face index (commit 3) recovered
another 0.055 ms. ~0.19 ms/0.14 ms (wall/CPU) is still unaccounted for
against the pre-package-2 baseline -- not fog (off/on is identical) and not
varying count (this branch's head carries *fewer* varyings than pre-package-2
had: 1 flat u32 + 1 linear f32 + 1 f32 + 1 flat u32, vs. the old shader's
plain `Camera` uniform reading compile-time-folded lighting literals). The
peer session's read: the remainder is the real cost of *dynamic* lighting --
reading `frame.sun_dir`, `frame.ambient.*`, `frame.fog_color`, `frame.fog.*`
etc. from the uniform every fragment where the old shader had them as
literals the compiler folded away, plus `tex.rgb * frame.sun_color.rgb` (a
vec3 multiply that used to vanish because the sun was hardcoded white), plus
the bind-group visibility going `VERTEX` → `VERTEX_FRAGMENT`. Two follow-up
experiments were proposed for this (flat `vec3` normal instead of flat u32 +
array-index, since a dynamic array index can compile to a real load or a
select chain on Metal; and WGSL `override` pipeline constants for
`ambient_low/high`/`ao_floor`/`diffuse_weight`, which never change mid-run,
so they should not be uniform reads at all) -- deliberately **not** in this
PR. This one fixes the measured regression and gets the gate back over 1000;
the constant-folding question is real but separate, and belongs in its own
PR with its own before/after, not folded into a fix that already has three
commits and two machines' worth of numbers to keep straight.

A fourth commit landed after this row was first measured: Windows CI caught
a `wgpu` 24 DX12/naga quirk where `@builtin(position).w` in the fragment
stage is not `1/w_clip` on that backend the way the WGSL spec (and Vulkan,
and Metal) says it should be -- see the shader comment and that commit's
message for the full story. The fix reads `1/w_clip` off a plain vertex-
shader-computed varying instead of the position builtin. Byte-identical on
every Linux/Vulkan golden -- but it *does* move the M3 numbers, just not the
way a first guess here assumed: an `@interpolate(linear)` `f32` varying is
still a varying, and the peer session's re-run measured it costing 80 FPS /
0.043 ms on that machine (`d16d3e0` 1206/1207 FPS, 0.613/0.612 ms →
`28564f8` 1128/1126 FPS, 0.656/0.656 ms) -- right in line with R16's
"one float costs about a sixth of what three did" model. Gate still cleared
with room (1126 > 1000), and a correct fog value everywhere is worth more
than 80 M3 FPS, so this ships -- but the number belongs here rather than
the "not expected to change" claim this replaced, which was wrong.
`--fog off`/`on` at the head is still identical (1121/1121), confirming the
regression this PR fixes is still fixed; only the DX12 workaround's own
small cost is new. A third follow-up experiment now joins the other two for
the separate PR: read depth from `@builtin(position).z` (the depth-buffer
value, unaffected by naga's `.w` bug, backend-invariant almost by
definition) via the render.rs:163-168 projection's closed form
`view_depth = A / (clip_pos.z + B)` with `A = near*far/(far-near)`,
`B = near/(far-near)` as two uniform scalars -- no varying at all, if the
Windows golden confirms `.z` doesn't carry its own version of the `.w` bug.

⁶⁰ **Package 4: recovering ⁵⁹'s M3 varying cost, and an occupancy cliff
found while trying to recover the rest.** ⁵⁹'s DX12 varying fix left the M3
at ~1128 FPS against ~1550-1580 before package 2's fog existed at all --
~400 FPS still missing. Goal for this package: get as much of it back as
the review's spec called for (three commits, three measurement points),
without reintroducing the DX12 bug ⁵⁹ fixed.

**Shipped, this row:** fog depth from `@builtin(position).z` instead of the
`@interpolate(linear)` `inv_w` varying ⁵⁹ added. `.z` is the rasterizer's
actual depth-buffer value -- not a value naga's DX12 backend mishandles
(that bug was specifically `.w`'s raw-vs-reciprocal mixup) -- and already
per-fragment via the hardware depth interpolant every pipeline computes
regardless, so recovering view depth from it costs zero varyings.
`view_depth = A/(clip_pos.z + B)` with `(A, B)` derived from the same
near/far the projection uses (`reverse_z_depth_constants`), pinned against
the real matrix by a unit test. Confirmed correct on Windows/DX12 by CI
(the machine that caught the `.w` bug in the first place) before being
trusted. M3: `28564f8` (⁵⁹, varying) 1128/1126 -> `dad0dd6` (`.z`, this row)
1154/1155/1160 -- **+26-32 FPS**, smaller than the varying's own ~78 FPS
cost because `.z` isn't quite free either (see below), but net positive and
correct everywhere.

**Tried and dropped, with the numbers as the reason (this project's rule):**

- *Ambient/diffuse-weight as `override` pipeline constants* (every
  `Lighting` call site leaves them at `Lighting::default`, so in principle
  the compiler could fold them the way it did before `Lighting` existed).
  Measured zero gain on **both** machines: M3 `d14bfa7` 1124/1128 vs
  baseline 1130/1123 (no difference); this machine's `--fog on` GPU/frame
  1959-2068 either way. Apple's GPU apparently loads a uniform once per
  wave and shares it, making a uniform read as cheap as a constant already
  -- the "lost constant folding" theory this was built on doesn't hold.
  Traded runtime flexibility (ambient becomes pipeline-time; a future
  day/night feature would have to undo it) for nothing measurable. Dropped.

- *Flat `vec3` normal, resolved in the vertex stage instead of a per-fragment
  `FACE_NORMALS[in.face]` array index.* An isolated A/B/C throwaway (hardcode
  the fragment-stage index away entirely, wrong image, purely to measure)
  found the dynamic index itself costly on both machines: M3 +29 FPS
  (1157->1185), this machine +12-13% of GPU/frame (0.481->0.420 ms,
  reproducible over 3 rounds). Moving the lookup to the vertex stage should
  have recovered a similar win with a correct image -- instead it measured
  **~90 FPS *slower*** on the M3 (`fd394d9` 1063/1068/1065 vs `dad0dd6`
  baseline 1154/1155/1160, consistent over 3 rounds), while staying flat on
  this machine (no signal either way, GPU/frame in the same noise band as
  baseline). The isolated A/B/C win came from removing the index; this
  commit removed the index *and added a flat `vec3` varying* to carry the
  now-precomputed normal across, and on a tile-based GPU a varying is
  expensive enough to cost more than the index saved. Dropped -- the
  "obviously better" version of an optimization needs its own number, not
  just the number from the diagnostic that inspired it.

- *Fog with pre-divided clip-space thresholds* (`z' = A/d - B` computed on
  the CPU for `fog_start`/`fog_end`, `smoothstep` directly on `clip_pos.z`,
  zero fragment-side division). M3: 1162/1172/1157 against a `dad0dd6`
  baseline of 1157/1158/1136 -- **+5 FPS**, noise-level. The division
  wasn't the cost. Changes the fog ramp's shape too (linear in depth-space,
  not distance-space) for no measured benefit. Dropped.

**The occupancy cliff.** Chasing the remaining ~290 FPS gap with more
diagnostics (fs_main with the fog block compiled out via a real `if`, not
`select` -- WGSL evaluates both `select` branches, so `--fog off` never
actually removed the fog math before this: +48 FPS, M3 1205 vs 1157) led to
reverting `fs_main` to its exact pre-package-2 form (`1fcd449`): no `frame`
reference anywhere in the fragment stage, every lighting value a literal,
no fog. That alone landed at **1526-1577 FPS** -- statistically level with,
or slightly above, the 1550-1580 FPS this scene ran *before fog existed at
all*. The entire ~400 FPS gap lived in the fragment stage touching the
uniform buffer, not in any specific field it read or any specific
computation on those fields.

Two more throwaways on top of that pinned it down further:

| variant | what it does | M3 FPS (3 rounds) |
|---|---|---|
| F | literal lighting, no fog, no `frame` in `fs_main` | 1579 / 1584 / 1578 |
| G | literal lighting + fog via one interpolated `f32` (computed per-vertex) | 1390 / 1408 / 1406 |
| H | lighting *and* fog entirely as `override` constants, `fs_main` never touches `frame` | **1745 / 1742 / 1708** |

H is **12% faster than the scene ever ran, fog included** -- ⁵⁹'s and this
row's `.z`-based depth read is in there too, so the ~48-78 FPS `.z`/`.w`
question above turns out to be a symptom of the same cliff, not a cost of
`.z` itself: once the fragment stage is back under whatever threshold this
GPU has, everything gets cheap again, including `.z`. G (fog as a single
extra interpolated scalar) costs ~340 FPS versus H -- one varying, again,
is not a small thing here.

Three small changes (B/C/D above: +29, +10, +48 = ~87 FPS) did not add up
to anything near F's single +400 FPS jump. That non-additivity is the
signature of a cliff, not a sum of instruction costs: none of B, C or D
individually got the fragment shader's resource usage under whatever
threshold trips it, so each measured only its own small piece; F crossed
the threshold in one step by removing the uniform touch entirely, and the
whole remaining cost vanished at once.

**This machine (Linux/GTX 1060, immediate-mode) shows none of it.** Every
throwaway above (B, C, D, F, G, H) measured flat here -- GPU/frame stayed in
the same 0.42-0.49 ms noise band regardless of how much of the fragment
stage touched the uniform buffer. Consistent with an occupancy cliff being
a tile-based-GPU-specific effect (limited on-chip memory for live values per
threadgroup) rather than a general "fewer instructions is faster" result --
this is exactly why this project measures on two architecturally different
GPUs rather than one.

**What this means going forward, flagged rather than decided here:** any
future per-fragment feature that touches this uniform buffer (shadows,
HDR/tonemap, block light) risks the same cliff on the gate machine -- a
~25% cost that arrives in one step when some threshold is crossed, not
gradually. With the M3 gate at 1000 FPS and this row at ~1157, the margin
for a feature that reintroduces heavier fragment-stage state is thin. H's
1745 FPS shows what's available if lighting is fixed at pipeline-build
time instead of varying per frame -- a real design tradeoff (build-time-fixed
vs. runtime-mutable lighting, or a third option: `override` constants
rebuilt only when the values actually change, e.g. a quantized day/night
step) that belongs to the project owner, not to either session measuring
it. Being written up separately with H extended into a real prototype
(rebuild-on-change, cached, with both steady-state FPS and rebuild latency
measured) rather than folded into this PR.

Mutation testing: 1 mutable Rust line in this PR's final diff
(`reverse_z_depth_constants`'s `sun_is_white`-equivalent comparison --
carried over from an earlier commit in this branch's history -- caught).
`reverse_z_depth_constants` itself has no comparisons or guards for the
script's mutator to try; hand-mutated (swapped the `(A, B)` return order) and
confirmed caught by both the new pinning unit test and the fog golden.
Golden images: byte-identical on every Linux/Vulkan golden for this row's
commit (the `.z` math is equivalent to `.w`'s on every backend that was
already correct) -- no re-bless needed, unlike ⁵⁹'s original `.w`-varying
commit which did need one.

**Update, after the PR merged: the design question reached the project
owner, and the M3 reference table this research produced.** Two more
throwaways answered the questions the occupancy-cliff finding raised:

- *Variant I -- radial fog reconstructed per fragment, zero varyings, on
  top of H.* The scene's actual fog (planar, `main` as of this row) has a
  visible artifact the project owner noticed independently while playing:
  a mountain dead ahead reads foggier than the same mountain at the screen
  edge, because planar fog follows view-axis depth, not true distance.
  Radial distance is recoverable with no varying either -- `clip_pos.xy`
  (the framebuffer pixel, converted to NDC with the viewport size, *not*
  `clip_pos.w`, so this stays clear of the DX12 `.w` quirk entirely) plus
  `view_depth` (already recovered from `clip_pos.z` elsewhere) gives
  `radial = view_depth * sqrt(1 + (ndc_x*tan_half_fov*aspect)^2 +
  (ndc_y*tan_half_fov)^2)` -- the same relationship a projection matrix
  itself encodes, evaluated per fragment instead of carried across.
  Measured against H interleaved on both machines (canceling out the
  thermal drift this machine hit mid-session -- H itself re-measured lower
  once this session's GPU reached 90°C, which is why the M3 comparison
  matters more than this machine's absolute numbers here): **I costs
  nothing over H, within noise, on both machines.** Screenshots at
  identical cameras confirm the expected difference: I visibly fogs
  screen-edge terrain that H leaves clear, center-frame indistinguishable
  between the two -- correct radial behavior.

- *Rebuild cost, corrected.* The first rebuild-prototype measurement
  included re-parsing the WGSL shader module on every rebuild, which no
  real implementation would do; splitting shader-module creation (once)
  from pipeline specialization (per lighting change) dropped this
  machine's median from ~4.3 ms to ~0.4 ms. The M3 run surfaced something
  this machine's measurement couldn't: **the *first* time any given
  override permutation is used, Metal compiles a new specialization at
  ~39 ms** (one round measured 37.84-398.49 ms across 64 first-time
  variants); every subsequent use of that same permutation drops to
  ~0.17 ms once the OS shader cache has it. For a 64-step quantized
  day/night cycle this means **64 one-time ~39 ms hitches the first time
  each sun position is ever reached**, never again after. Any
  rebuild-on-change design needs pre-warming (build all 64 variants at
  startup, off the main thread, ~2.5 s total) as part of the design, not
  an afterthought discovered as a stutter at the first in-game sunrise.

Both are now in front of the project owner as two independent, no-cost
design choices with screenshots and numbers, not decided by either
session measuring them: **which fog** (planar, what's live now and what
he already likes the look of, vs. radial, physically correct and fixes
the noticed artifact -- no FPS difference either way) and **which
lighting model** (runtime-mutable at ~1155 FPS vs. pipeline-fixed with
rebuild-on-quantized-change at ~1730 FPS, pre-warmed). Nothing further
implemented pending that choice -- the real work (`Lighting` as the
override source, a change-keyed cache, `SceneRenderer::set_lighting`,
startup pre-warming, wiring through window/bench/screenshot, and
`--fog off|on` becoming a real `override` rather than a runtime branch if
radial + fixed lighting is chosen) is follow-up, not done here.

**Full M3 reference table, this package's research** (`--bench 64` orbit,
`--fog on` throughout except where marked, scene is the radius-64/
~480k-drawn-triangle one this whole package used). What it proves, in one
line before the numbers: **on a tile-based GPU the fragment stage is a
cliff, not a slope** -- B, C and D each touch a different small piece of
what the fragment stage reads and each is worth only 2-4%, but removing
*all* of it at once (F) is worth +33-37%, and "fewer instructions" is not
the same axis at all (dropping the array index sounds like a pure win, but
carrying its replacement across as a varying, commit 3, costs -8%). Read
the rest of the table as the evidence for that one line, not as a list of
independent micro-optimizations to combine piecemeal:

| label | what | FPS | ms/frame | vs. `dad0dd6` baseline |
|---|---|---|---|---|
| -- | before package 2's fog existed (`1fcd449`) | 1550-1579 | 0.469-0.478 | +34-37% |
| -- | package 2's fog, DX12-varying-fixed (`28564f8`, ⁵⁹) | 1123-1130 | -- | baseline -3% |
| **shipped** | `.z`-based depth fog, zero varying (`dad0dd6`, this row) | 1136-1160 | 0.637-0.653 | -- |
| dropped | + ambient/diffuse as override constants (`d14bfa7`) | 1124-1130 | -- | +0% (noise) |
| dropped | + flat `vec3` normal in the vertex stage (`fd394d9`) | 1063-1068 | 0.694-0.696 | **-8%** |
| diagnostic B | `FACE_NORMALS[0]` hardcoded (wrong image, isolates the index) | 1156-1186 | 0.624-0.640 | +2% |
| diagnostic C | sun/fog-color/range as overrides (isolates remaining reads) | 1136-1167 | 0.634 | +0-1% |
| diagnostic D | fog block folded out via a real `if` (isolates fog math) | 1200-1208 | 0.615-0.619 | +4% |
| dropped | fog thresholds pre-divided, no fragment division (E) | 1136-1172 | 0.632-0.637 | +0-1% |
| diagnostic F | `fs_main` reverted to pre-fog verbatim, no `frame` touch | 1526-1584 | 0.467-0.494 | **+33-37%** |
| diagnostic G | literal lighting + fog via one interpolated `f32` | 1390-1408 | 0.523-0.534 | +21% |
| **proposal** | H -- lighting+fog entirely `override`, `fs_main` frame-free | 1708-1749 | 0.424-0.437 | **+48-51%** |
| **proposal** | I -- H + radial fog, zero varying | 1724-1749 | 0.424-0.433 | +48-51% (= H) |

Diagnostic B alone was measured on `b0d2fec` (which still had the dropped
ambient/diffuse override commit underneath it), not `dad0dd6` like every
other row -- doesn't change its conclusion, since that commit measured
zero effect of its own, but it's the actual commit the number came from,
recorded so "+2%" stays checkable rather than needing to be re-derived
against the wrong baseline later.

`main`'s post-package-2 regression this package set out to fix is now
~+2-3% over ⁵⁹ instead of the ~-27% ⁵⁹ shipped with, on the shipped `.z`
commit alone -- everything from H down is not shipped, and is what's in
front of the project owner now.

⁶¹ **The project owner's decision on ⁶⁰'s two questions, implemented.** Shown
the fog screenshots, the owner reported seeing no visible difference and
asked for whichever costs less -- since H and I measured equal on both
machines, radial (I) ships, since it also fixes the artifact he separately
noticed in play. For lighting he rejected the 64-step pre-warmed-at-startup
design outright ("I think loading that up front is not a good one, if we
have to recalculate it on every block change") and asked instead for
something that loads fast, spreads the expensive work rather than
front-loading it, and can update roughly once a second using state from
previous frames -- a background-thread rebuild that swaps in when ready,
not a fixed table of pre-baked values.

`mesh.wgsl`'s fragment stage now reads nothing from the camera uniform at
all: ambient, sun, fog colour/range, and the view-depth/radial-distance
constants are all `override` pipeline values (`render.rs`'s
`mesh_pipeline_constants`), the same mechanism variant H measured. Radial
distance comes from `@builtin(position).xy` (a framebuffer pixel, converted
to NDC with the viewport size, themselves overrides) plus the existing
`.z`-based `view_depth` -- `.w` is never touched, staying clear of wgpu 24's
DX12 bug entirely. `SceneRenderer::set_lighting` rebuilds the pipeline on a
background thread only when `Lighting` actually changes (an equality check
skips the common per-frame case of an unchanged value), reusing the parsed
shader module and pipeline layout so a rebuild only re-specializes rather
than re-parsing WGSL; `encode_scene` polls for a finished rebuild every
frame (non-blocking), so the window keeps rendering with the previous
lighting for however many frames the rebuild takes rather than stalling.
`resize` rebuilds synchronously instead (the viewport terms radial fog
needs change too, and a resize already stalls for the depth buffer).
`bench`/`--screenshot`/goldens additionally call the new
`wait_for_lighting_rebuild` (blocking) right after `set_camera`, since a
one-shot capture cannot tolerate the window's "correct in a frame or two"
tolerance.

This machine, uncontended (a runaway `--help` process from earlier in the
session had been silently eating a full CPU core for hours and inflated an
earlier round of measurements on this row by ~45% CPU/frame before it was
found and killed -- flagged here rather than left as an unexplained
best-of-three): `--bench 64` orbit, fog on, three rounds, 1916/1933/1995
FPS, CPU/frame 0.298/0.270/0.272 ms, GPU/frame 0.480/0.480/0.440 ms -- flat
against ⁶⁰'s `dad0dd6` baseline (~1940 FPS, 0.274 ms), exactly as H and I
already predicted for this immediate-mode GPU. `--fog off` still measures
identically (1956/1942 FPS) -- confirmed as a real pipeline-level change,
not a runtime branch, since `Lighting::default()`'s fog-off values now
produce a genuinely different `override` set and a genuinely different
compiled pipeline, not a `select()` on the same one.

Golden `fog_over_the_far_ring` re-blessed for radial fog, visually
inspected before blessing (screen-edge terrain now fades consistently with
true distance, matching the artifact fix -- the same check this file's
package-4 rows have used at every radial/planar transition). Every other
golden stayed byte-identical: `Lighting::default`'s actual values are
unchanged, only the mechanism carrying them to the shader changed.
Mutation testing: 2 mutable lines (the `set_lighting` equality guard and
`wait_for_lighting_rebuild`'s success match), both caught -- a mutation to
either breaks the fog golden, since every golden's render depends on the
pipeline actually reflecting the `Lighting` it was given. The one
mechanism not yet under an automated test: calling `set_camera` a *second*
time with a *different* `Lighting` on an already-built `SceneRenderer` --
every golden today exercises exactly one `set_camera` call per instance, so
the rebuild-on-a-second-change path (what a live day/night system would
actually do) runs the same code but is reasoned-about rather than directly
tested. Flagged as follow-up, not silently assumed covered.

M3 numbers for this row: not yet run this session -- the peer session that
did the interleaved M3 measurements for the rest of this package's research
went offline partway through the owner's decision being made, and this
session continued solo per the owner's instruction. Whoever next has the
M3 available should add it here rather than leave the row Linux-only.

⁶² **The gate measures what the player sees (owner's decision, 2026-09-26).**
`--bench gate` runs the owner's three first-person eyes -- ground (y = 40),
hill (y = 300), flight (y = 3,000), each at `(8, y, 8)` turning on the spot,
pitched down about 14° -- at the game's own view distance
(`streaming::render_radius_chunks`, 64 today), and prints one `GATE:` line
that `check-phase-gate.sh` now reads in place of `--bench 64`'s `SUMMARY`.
Measured on `feac659` plus that PR's bench changes, which do not touch
rendering: one run each, uncontended.

**The new criterion reads about 2.5x higher on this machine than the orbit
did (1,341 at the same commit, row above).** Not because anything got
faster: the orbit circles *above* the whole region and has all of it in view
at once, which no player ever does. That is the point of the owner's
decision, and it is recorded here so the jump is not read as a speedup. The
orbit keeps its rows as the comparable series for the history; the gate eyes
start their own.

The flight eye draws nothing: from 3 km up the voxels reach only 1,024
blocks downward (`docs/PROPOSAL_FAR_VIEW.md` §1; this footnote first said
512, which was wrong -- the drawn region is a cube). The gate reports it as `nothing in
view yet` and does not count it; block F3 of that proposal gives it
something to see and makes it count (`GateEye::must_see`).

⁶³ **The owner's gate on Linux (GTX 1060 Max-Q, Vulkan), `ea67f2b`.** The
same `--bench gate` as ⁶², on `main` with block F1 merged, run twice back to
back, uncontended. The rows are the second run, which is the one with a full
log. The first run gave ground 2,413 FPS (0.263 ms) and hill 3,536 FPS
(0.179 ms), so the two runs agree within 3%.

```
SUMMARY: 2380 FPS | CPU/frame avg 0.266 ms (p99 0.797) | GPU/frame avg 0.363 ms (p99 0.487, 1024 samples) | 1325 draws (592/1940 nodes) | 1000-FPS gate MET
SUMMARY: 3439 FPS | CPU/frame avg 0.173 ms (p99 0.687) | GPU/frame avg 0.235 ms (p99 0.256, 1024 samples) | 644 draws (277/869 nodes) | 1000-FPS gate MET
GATE: MET | ground 2380 FPS | hill 3439 FPS | flight nothing in view yet
```

**The gate is met on this machine at 2.4x (ground) and 3.4x (hill).** The
node and triangle counts match the M3's ⁶² rows exactly, which is expected:
the scene is a pure function of the eye and the seed.

**The orbit row, against this table's previous row (⁶¹, `e4e676a`):** FPS
~1,933 → ~2,049 (+6%), p99 1.145 → 1.080 ms, but **CPU/frame 0.270 → 0.362 ms
(+34%)**. GPU/frame is 0.435 ms, so this scene is GPU-bound here and the CPU
rise does not reach FPS. It has not been bisected. The one change to the
render path in between is the wgpu 24 → 30 upgrade (#275). The M3's orbit
row after the same upgrade (⁶², 0.478 ms) sits between its ⁵⁸ and ⁶⁰ rows, so
it gives no clear signal either way. The next Linux row on the render path
should say whether this holds.

The Windows rows for the gate are ⁶⁴.

⁶⁴ **The owner's gate on Windows (RTX 4060 Laptop, Vulkan), `da21d01`.** The
same `--bench gate` as ⁶², on `main` with F1, F3a and F3b merged (F3b draws the
far terrain only where F3c puts it in the game, so the eyes' scene is still
the one in ⁶²: node counts match the M3 and Linux rows exactly). Two gate runs back to
back, then the orbit, uncontended. The rows are the second run:

```
run 1:  GATE: MET | ground 6029 FPS | hill 4710 FPS | flight nothing in view yet
        ground CPU 0.135 ms (p99 0.449) GPU 0.136 ms (p99 0.184)
        hill   CPU 0.168 ms (p99 0.728) GPU 0.219 ms (p99 2.052)
run 2:  SUMMARY: 5084 FPS | CPU/frame avg 0.156 ms (p99 0.540) | GPU/frame avg 0.178 ms (p99 0.737, 1024 samples) | 1325 draws (592/1940 nodes) | 1000-FPS gate MET
        SUMMARY: 4520 FPS | CPU/frame avg 0.180 ms (p99 0.732) | GPU/frame avg 0.229 ms (p99 1.962, 1024 samples) | 644 draws (277/869 nodes) | 1000-FPS gate MET
        GATE: MET | ground 5084 FPS | hill 4520 FPS | flight nothing in view yet
orbit:  SUMMARY: 3146 FPS | CPU/frame avg 0.264 ms (p99 0.734) | GPU/frame avg 0.288 ms (p99 0.340, 1024 samples) | 4975 draws (2208/2219 nodes) | 1000-FPS gate MET
```

**The gate is met on this machine at 5.1x (ground) and 4.5x (hill)**, so it
is now recorded on all three machines. Ground varies 16% between the two
runs, which is the usual small-scene noise; hill agrees within 4%. The hill
eye's **GPU p99 is ~2 ms in both runs** while its average is 0.23 ms: a
repeatable spike, not noise, and the one number here that sits above the
1 ms budget. Not investigated; the other machines do not report it.

**The orbit, against this table's previous row (⁵³, `39c1930`, 13 days and
~30 PRs earlier):** FPS ~3,451 → ~3,146 (-9%), **CPU/frame 0.169 → 0.264 ms
(+56%)**, p99 0.43 → 0.73 ms. The node and triangle counts differ from ⁵³
(4,506 → 2,219 nodes) and match the other machines' ⁶²/⁶³ rows, so the
scene changed in between as well, and the rise is not per-node cost alone.
It points the same way as Linux's unexplained +34% (⁶³), and wgpu 24 → 30
(#275) is again the one render-path change in the window. Two machines now
show it; it has not been bisected.

⁶⁵ **The far terrain on Linux (GTX 1060 Max-Q, Vulkan, NVIDIA 580.178.04),
`41bdab0` (#289, F3c).** Measured by the Linux session with the lid closed; the
bench renders offscreen and needs no display. `--bench gate`: **met at High**,
the best-looking far-terrain quality, on the first try. GPU/frame, which works
on this backend: ground 0.573 ms, hill 0.531, flight 0.362. Against ⁶³ on the
same machine without the far terrain: ground 2,380 → 1,610 FPS (−32%, GPU
0.363 → 0.573 ms), hill 3,439 → 1,765 (−49%, GPU 0.235 → 0.531 ms). So the far
terrain costs about 0.2–0.3 ms of GPU a frame here, and the weakest discrete GPU
of the three machines holds High with 1.6× headroom at its worst eye.
`--bench tune --target 60` chose High as well. Building the patches took
17–22 s single-threaded on this CPU (i7-8750H), against 4–5 s on the M3; that is
one-shot bench cost, and the game streams them on worker threads.

⁶⁶ **The far terrain on Windows (RTX 4060 Laptop, Vulkan), `41bdab0` (#289,
F3c).** Measured by the Windows session, uncontended, one run each.
`--bench gate`: **met at High** on the first try. GPU/frame: ground 0.251 ms,
hill 0.256, flight 0.270 (p99 2.216 — a ~2 ms p99 spike that sat on the hill
eye on `main` (#290) moved to the flight eye here; both are the eye with the
least voxel geometry, not yet investigated). Against #290's rows on `main`
without the far terrain: ground 5,084 → 3,620 FPS (−29%), hill 4,520 → 3,669
(−19%). `--bench tune --target 144` (the internal panel; the external one is
120 Hz, and the stricter was chosen) picked High. Patches built in 8–10 s
single-threaded.

⁶⁷ **The far terrain on the M3 (Metal), `44c62b0` (#289, F3c), per
quality.** `--bench gate` tried High, then Medium, then Low: **met at Low**
(ground 1,090, hill 1,563, flight 4,039 FPS). The only machine of the three
that does not hold High at 1,000 -- an integrated GPU sharing its memory
bandwidth with the CPU, as the rest of this table shows. Measured with the
battery at 19% and charging, a few hours after it had run down to 1%; at 1%
the same High scene read 218 / 240 / 383, so these may still be depressed
and are to be re-measured on a full charge. Earlier warm-machine runs at High
(`PROPOSAL_FAR_VIEW.md` §6b) read ground 826–873, hill 878–1,105. For play,
the game tunes to the monitor instead: this M3 runs its window at 60 Hz
(footnote ⁴⁵), and `--bench tune --target 60` chose High.

⁶⁸ **The orbit's CPU/frame rise, bisected -- and the one real part of it
removed.** Windows (RTX 4060 Laptop, Vulkan), `--bench 64`, two runs per
commit, across the window between the ⁵³ row (`39c1930`, 0.169 ms) and ⁶⁴
(`da21d01`, 0.264 ms), all measured on the same afternoon:

| Commit | What it is | CPU/frame (two runs) | Drawn nodes / draws |
|---|---|---|---|
| `39c1930` | ⁵³'s commit | 0.164 / 0.177 | 3,558 of 4,506 |
| `3b52c49` | #255, caves at every level | 0.113 / 0.125 | 1,782 of 2,219 |
| `bf5a7f4` | #263 | 0.120 / 0.117 | 1,782 |
| `1fcd449` | **#266, bench** | **0.164 / 0.169** | 1,782 / 3,945 |
| `9a840dd` … `260c751` | #268 – #276 | 0.169 – 0.179 | 1,782 / 3,945 |
| `41bfbd5` | **#275, wgpu 24 → 30** | **0.216 / 0.205** | 1,782 / 3,945 |
| `64e7d69` … `1beab09` | #277 – #288 | 0.205 – 0.224 | 1,782 / 3,945 |
| `da21d01` | **#285, F3b** | **0.244 / 0.249** | 2,208 / 4,975 |

Three steps, and only one of them is a regression:

- **#266 is a measurement correction.** It moved `set_camera` and the frustum
  build inside the timed window; that cost was always paid, and was not
  counted. (Its GPU timestamp queries cost nothing measurable: `--gpu-timing
  off` and `auto` agree within noise at `554b235`.)
- **#285 is a bigger scene.** The far plane went from 2,000 blocks to 1e7, so
  the orbit now draws nodes the far plane used to cut: 24% more of them, at
  the same ~50 ns per draw.
- **#275 is the real one: +20% at the same 3,945 draws.** wgpu ≥ 25 turns on
  `InstanceFlags::VALIDATION_INDIRECT_CALL` in release builds as well -- a
  check of every indirect draw's arguments. With it off (three alternating
  pairs at `554b235`): 0.252 → 0.208 ms, GPU/frame unchanged.

This row's change turns it off in release builds, through one
`cubara_render::new_instance` that every path now uses; debug builds (every
test, every CI run) keep it. The trade, and when it stops being sound
(indirect arguments written on the GPU, #28/#32), is written at that function.
Against `main` (`ef4ae3d`), two gate runs each and three orbit runs:

```
orbit   main 0.246-0.252 ms  ->  0.203-0.227 ms   (-15%), FPS ~3,200 -> ~3,245 (GPU-bound)
ground  main 0.194/0.196     ->  0.180/0.181      (-8%),  FPS ~3,579 -> ~3,672
hill    main 0.189/0.195     ->  0.178/0.176      (-8%),  FPS ~3,714 -> ~3,792
flight  main 0.141/0.154     ->  0.142/0.166      (no voxel draws, so nothing to save)
```

The saving follows the number of indirect draws -- 4,975 in the orbit, 1,325
and 644 at the eyes, none in flight -- which is what a per-draw check predicts.
Linux saw the same rise after wgpu 30 (⁶³, +34%) and is expected to get the
same back.

⁶⁹ **The GPU p99 spike is the bench measuring a machine that has not reached
speed -- and so is about 12-15% of every gate number on this laptop.**
Windows (RTX 4060 Laptop, Vulkan), `b533a70`, uncontended. Recorded as
evidence, not acted on: the warm-up is part of what the gate measures, and
#261's rule holds -- what a gate asserts is the project owner's to change.

*The spike.* The gate eyes' GPU p99 read ~1-2.2 ms in some runs (⁶⁴, ⁶⁶, ⁶⁸)
against averages of ~0.2 ms, on whichever eye it happened to be. Logging
every sample with its frame (a local change, not committed) shows it is not
scattered noise but **one contiguous burst at the start of the timed
window**: the first ~58 timed frames take a steady ~0.92 ms of GPU each, with
~2.5 ms every fifth frame, and then it is gone for the remaining ~1,900
frames. A GPU still clocking up, not a hitch a player would see. It shows up
when the eye's warm-up happens to be too short -- flight's 200 warm-up frames
pass in ~40 ms, after 8 s of CPU-only far-terrain building.

*The warm-up.* The same binary with 2,000 warm-up frames instead of 200
(`XP_WARMUP`, local), alternating, three gate runs each:

```
                 warm-up 200                         warm-up 2,000
ground   GPU p99 0.313-0.316, avg 0.26 ms   ->   0.218-0.259, avg 0.21 ms
hill     GPU p99 0.321-1.160, avg 0.26 ms   ->   0.229-0.250, avg 0.195 ms
flight   GPU p99 0.225-1.953, avg 0.19-0.26 ->   0.166-0.188, avg 0.15 ms
spike runs (p99 > 0.5 ms)   3 of 3                  0 of 3

two of those runs in full:
ground   3,685 / 3,670 FPS, CPU 0.176 / 0.184 ms  ->  4,118 / 4,154 FPS, CPU 0.104 / 0.113 ms
hill     3,788 / 3,743 FPS, CPU 0.173 / 0.181 ms  ->  4,320 / 4,328 FPS, CPU 0.104 / 0.087 ms
flight   4,960 / 5,012 FPS, CPU 0.150 / 0.144 ms  ->  5,415 / 5,462 FPS, CPU 0.079 / 0.088 ms
orbit    3,115 FPS, CPU 0.204 ms                   ->  3,641 FPS, CPU 0.141 ms
```

So on this machine **200 warm-up frames (~50 ms) measure CPU and GPU still
boosting**: CPU/frame reads ~40% high and FPS ~12-15% low, at every eye and in
the orbit, and the p99 spike is the tail of the same thing. `CLAUDE.md` already
says the warm-up is too short to reach steady clocks; this is the size of it.

It is the opposite direction from ⁵⁵'s M3, where a *hot* machine read 2.3x
slower (throttling and paging). A longer warm-up could therefore raise this
laptop's numbers and lower the M3's -- which is why the choice (frames or wall
time, how long, whether the gate's single run should follow it) goes to the
owner with these numbers rather than into the bench quietly. The rows of this
table so far all used 200 and stay comparable with each other.

⁷⁰ **Block-aggregate shading (F4) on the far terrain: no measurable cost.**
`--bench tune --target 100000` makes every quality try and fail, so it prints
a TRY line for each. It was run twice before (`ef4ae3d`, F3c) and twice after
(the same base plus F4), uncontended and with the lid shut (the bench is
headless). FPS:

| Quality | ground, before → after | hill, before → after | flight, before → after |
|---|---|---|---|
| High | 1,621 / 1,593 → 1,572 / 1,572 | 1,797 / 1,867 → 1,731 / 1,766 | 2,450 / 2,248 → 2,462 / 2,314 |
| Medium | 1,721 / 1,816 → 1,693 / 1,759 | 2,060 / 1,995 → 2,041 / 1,960 | 2,870 / 2,853 → 2,877 / 2,262 |
| Low | 1,933 / 2,033 → 1,914 / 1,891 | 2,430 / 2,206 → 2,386 / 2,424 | 3,338 / 3,351 → 3,469 / 3,313 |
| Off (unchanged code) | 2,306 / 2,492 → 2,303 / 2,506 | 3,436 / 3,518 → 2,651 / 3,035 | -- |

GPU/frame at High: ground 0.572 → 0.582 ms, hill 0.518 → 0.535 ms, flight
0.360 → 0.357 ms. The differences are the size of the Off row's, whose code
did not change. **It gets there by shading per vertex.** The same shading
per fragment cost the flight eye +0.37 ms, half its frame rate on every
quality (flight at High 2,450 → 1,254 FPS), and the table's arctangents
another 0.035 ms at ground. Both measurements are in
`docs/PROPOSAL_FAR_VIEW.md` §3.3. The M3 is where this matters most: it met
the gate at Low with ground at 1,090. It should be re-measured there.

⁷⁴ **What was loading while flying, and what it was.** The owner flew around on
2026-09-27 and saw "veel inladen". `--bench flight` (this PR) measures it:
both passes run the game's `NodeStreaming`, `FarStreaming` and `Renderer`, the
last pointed at a texture (`Renderer::offscreen`). The first pass starts from a
loaded world, as a player who has been standing there does. "Before" is this
PR with its three fixes switched back off and the measurement left as it is
(branch `bench/flight-before`), built as a separate binary and run alternately
with "after", battery 86–93%, not charging. Its first kept frame is the
measurement's own zero -- the start, loaded completely -- and read 0.00% in
every run here; flying at speed 0, so did every kept frame.

Three causes, in the order they were found:

1. **Unknown nodes were walls to the visibility search** (`cubara_world::visibility`).
   Crossing a ring's edge splits nodes into children nobody has meshed yet, so a
   curtain of unknown nodes stood across the view, and everything behind it
   left the visible set and was unloaded until the curtain had meshed: hundreds
   of blocks of ground turning to sky every second or so, then meshed again
   from scratch. Now an unknown node is searched as its parent drew it (split)
   or its children did (merged). Low: 3.75% → 0.30% loading, worst 25% → 8%.
2. **A dropped node left before what replaced it arrived.** The renderer
   dropped at once and uploaded paced, so a large swap left its ground undrawn
   for as many frames as the queue took. Drops now wait in the same queue,
   behind the uploads handed over with them (`crates/render/src/uploads.rs`).
3. **The upload pace was 32 nodes a frame**, chosen at 1,000 FPS. At 60 Hz that
   is under 2,000 a second, and dropping one chunk layer hands over about
   2,400 at once: 2,387 uploads queued a frame after crossing y = 112, over a
   second of ground at the wrong detail. Uploading is cheap -- 970 nodes
   (4.0 MB) in 3.7 ms on the M3 -- so a frame now uploads for a quarter of the
   last frame's time (at least 32), which is 4 ms at 60 Hz and 0.25 ms at
   1,000 FPS. It is why Work/frame p99 rose by up to a millisecond: that is
   the uploads, well inside a 60 Hz frame's 16.7.

**What is left.** The remaining frames over 1% are the detail changing a moment
after a chunk crossing -- the search, then the meshing of the finer nodes --
with the coarser nodes drawn meanwhile, never nothing. The 20.8% frame
descending is the whole ground below switching from 8-block to 4-block cells at
once as the ring's edge sweeps down through it; flying down, the rings close in
twice as fast as flying level (vertical distance counts double). Meshing ahead
of the camera would cut both, and is not done here.

**On Windows, 2026-11-09**, the same pair of binaries, alternating, two runs
each, on AC power: the same picture as the M3. The low flight's mean loading
fell 20x (4.2-4.5% to 0.21-0.22%), and the down flight's 40x (17.5-18.5% to
0.42-0.44%). The worst descending frame is 24.5% here against 20.8% on the M3:
the same ring edge, a frame later. No run logged "chunk arena full". The
review fixes in this PR (stale ops superseded per node, New World clearing at
once, an Insert the arena refuses retried rather than lost) came after these
runs and do not change what the flight measures: none of these flights
creates a new world, re-meshes a node or fills the arena.

⁷⁵ **The warm-up waits for steady clocks: the owner's decision, 2026-11-09.**
Note ⁶⁹ showed the 200-frame warm-up (~50 ms here) measuring a CPU and GPU still
clocking up, and left the choice to the owner. Asked, he said: *"pas gerust de
tests aan als je merkt dat wat je meet niet representatief is. Graag zelfs.
houd er dan alleen rekening mee dat je dat zo vroeg mogelijk in het proces
aanpast"*. So it changed before the next feature measured by the gate (F5).
The warm-up now runs until at least 200 frames **and** at least 1 s have
passed. A longer warm-up goes round the same first 200 frames of the camera
path, so the measured frames still start in the same place and see the same
scene. Wall time rather than more frames, so a slow machine is not held for
tens of seconds.

`--bench gate`, the same commit with and without the change, as separate
binaries, run alternately, on AC power: 2 runs before and 3 after. CPU/frame
after, at ground, is from the one run whose log kept it.

```
             200 frames (~50 ms)                  >= 200 frames and >= 1 s
ground   3,456 / 3,429 FPS, CPU 0.188 / 0.190  ->  3,596 / 3,633 / 3,721 FPS, CPU 0.104
hill     3,447 / 3,404 FPS, CPU 0.186 / 0.187  ->  3,631 / 3,593 / 3,628 FPS, CPU 0.090 / 0.087 / 0.088
flight   4,934 / 4,850 FPS, CPU 0.143 / 0.142  ->  5,430 / 5,424 / 5,428 FPS, CPU 0.064 / 0.071 / 0.066
```

FPS rises 6% (ground), 6% (hill) and 11% (flight). CPU/frame roughly halves,
and p99 CPU/frame falls from ~0.55 to ~0.23 ms. One second is 4,100–6,800 warm-up
frames on this laptop, and the spread between runs narrows to about 1%. The
M3 may move the other way (⁵⁵: a hot M3 read slower). It is re-measured when
the Mac runs the gate next, and its rows before this date stay as they are.

⁷⁶ **Haze replaces the edge fog (F5, #299).** The haze is one closed-form
evaluation per vertex (`haze.wgsl`: an `exp`, a divide, a `distance`) in the
voxel and far-terrain vertex stages, and per fragment for figures; the voxel
fragment stage still reads no uniform. `--bench gate` at High, main (the
warm-up build, ⁷⁵) against the branch, three runs each, alternating, on AC
power. The branch was measured at density 1/40,000 and H=2,000; the final
values (1/20,000, H=600) change two constants in the same formula, so they add
no work.

```
             main                          haze (F5)                      GPU/frame
ground   3,558 / 3,579 / 3,411 FPS   ->  3,483 / 3,457 / 3,493 FPS      0.232 -> 0.236 ms
hill     3,554 / 3,662 / 3,536 FPS   ->  3,627 / 3,586 / 3,590 FPS      0.234 -> 0.232 ms
flight   5,282 / 5,311 / 5,168 FPS   ->  5,352 / 5,409 / 5,405 FPS      0.150 -> 0.147 ms
```

FPS and GPU/frame move within the spread between runs (about 3%); CPU/frame is
within noise. The F5 gate (at most 2% cost at every eye) is met.

⁷⁷ **The warm-up change (⁷⁵) on Linux, 2026-11-09.** The GTX 1060 Max-Q laptop
from ⁵⁴, on AC power (charging, 75–99%), `--bench gate` at 1920×1080, High.
`b8a8550` (200 warm-up frames) and `main` at `5b29370` (#298's warm-up, plus
#297, #300 and #301, none of which changes what the gate draws: the same
nodes, draws and far triangles at every eye) as separate binaries, run
alternately, 3 runs each. The rows are the means.

```
             200 frames                             >= 200 frames and >= 1 s
ground   1,612 / 1,581 / 1,578 FPS, CPU 0.311 / 0.316 / 0.300  ->  1,623 / 1,621 / 1,609 FPS, CPU 0.159 / 0.181 / 0.160
hill     1,777 / 1,817 / 1,801 FPS, CPU 0.232 / 0.226 / 0.232  ->  1,810 / 1,794 / 1,775 FPS, CPU 0.147 / 0.146 / 0.147
flight   2,478 / 2,331 / 2,377 FPS, CPU 0.165 / 0.182 / 0.174  ->  2,435 / 2,466 / 2,416 FPS, CPU 0.076 / 0.080 / 0.075
GPU/frame (means)  ground 0.588, hill 0.512, flight 0.387 ms   ->  0.549, 0.504, 0.358 ms
```

CPU/frame falls as it did on Windows, by 46% (ground), 36% (hill) and 56%
(flight), and p99 CPU/frame from 0.73–0.95 ms to 0.15–0.55. FPS does not
follow it here: +1.7%, −0.3%, +1.8%, inside the spread between runs. This GPU
is busy for 85–90% of every frame (GPU/frame 0.55 ms at 1,618 FPS, a 0.62 ms
frame), so a shorter CPU submit has nothing to shorten. What the second of
warm-up buys here is a GPU that has clocked up -- GPU/frame about 7% lower at
ground and flight -- and steadier runs: the three runs of an eye span 2.1%
(ground) and 6.1% (flight) before, 0.9% and 2.1% after. One second is
2,986–3,096 warm-up frames at ground, 3,096–3,572 at hill and 3,941–4,465 at
flight. Draws per node are 2.24 at ground (1,325 for 592 nodes) and 2.32 at
hill (644 for 277), as on Windows.

**`--bench flight` on the same laptop**, the pair from ⁷⁴ (`bench/flight-before`,
`02e7643`, against `main` at `5b29370`), 1280×720, alternating, two runs each,
on AC power. The same picture as the M3 and Windows: the low flight's mean
loading falls 10–13x (4.6–5.0% to 0.37–0.44%) and the down flight's 28x
(21.8–22.8% to 0.79%), and no run logged "chunk arena full" or a start that
differed from itself. The worst descending frame is the same ring edge
(24.0%; 24.5% on Windows, 20.8% on the M3). The low flight is where this
machine is behind: its worst frame is 5.6–5.8% (3.2–3.3% on Windows and the
M3) and 10–14% of its frames are over 1% (5–8% there), at the same moment
in every run (2.5 s in, at (65, 111, 25)). Most likely that is the oldest CPU
of the three, six cores from 2018, meshing the finer nodes behind a chunk
crossing more slowly (⁷⁴'s "what is left"); not measured further here.
Work/frame p99 is 3.1–4.3 ms, well inside a 60 Hz frame.

⁷⁸ **Face groups in `Face::DRAW_ORDER` (D1), Linux, 2026-11-09.** `main` at
`5b29370` against this branch, separate binaries, run alternately, 3 runs
each, `--bench gate`, on AC power. Draws per node fall as the order predicts:
1,325 to 1,055 draws for 592 nodes at ground (2.24 to 1.78), 644 to 530 for 277
at hill (2.32 to 1.91). The triangles drawn are the same (165,711 and 99,170),
and so are the goldens. CPU/frame does not move measurably:

```
            main (5b29370)                                           D1
ground  1,626 / 1,614 / 1,623 FPS, CPU 0.159 / 0.169 / 0.169  ->  1,622 / 1,615 / 1,630 FPS, CPU 0.159 / 0.160 / 0.188
hill    1,800 / 1,774 / 1,784 FPS, CPU 0.146 / 0.148 / 0.147  ->  1,789 / 1,792 / 1,812 FPS, CPU 0.147 / 0.147 / 0.182
flight  2,045 / 2,425 / 2,414 FPS, CPU 0.180 / 0.080 / 0.077  ->  2,411 / 2,409 / 2,455 FPS, CPU 0.075 / 0.079 / 0.094
```

The third D1 run read high at every eye, flight included. Flight has no voxel
nodes, so D1 changes nothing there: that run's high reading is the machine,
not the order. The same goes for main's first flight. The medians are 0.169 to
0.160 ms at ground and 0.147 to 0.147 at hill. Here, 270 fewer indirect draws
a frame cost no CPU worth measuring. `prepare` writes fewer 20-byte records,
and one `multi_draw_indexed_indirect` submits them all either way. GPU/frame is
unchanged too (0.547–0.552 ms at ground). Whether a GPU's front end notices
fewer draw records is for the M3 to measure.

⁷⁹ **Holes while flying: the far terrain's hole moved before the voxels
arrived (block 3.0a), Linux, 2026-11-09.** The far terrain leaves a box around
the eye to the voxel nodes: inside it, it sinks its vertices out of sight. That
box was `covered_box_3d` of the eye's chunk, worked out every frame. When the
eye crosses a coarsest-node boundary it moves by a whole 128-block node on its
far side, about a kilometre ahead. The far terrain sank there at once, while
the nodes that draw that strip were still being meshed: sky, then the finer
ground. `NodeStreaming::far_hole` now hands the box over. It **shrinks at once**,
so the far terrain draws again wherever the voxels stop. It **grows only when
every node the latest search wants in the new part is resident and the upload
queue is empty**. The cost is a few frames of both drawing the strip, never a
frame of neither. A first frame, or a jump that keeps nothing of the old box,
takes the new box at once, as before. When the hole changes, the far terrain
reselects at once.

Measured with `--bench flight`, frames cleared to magenta (`set_clear_color`,
measurement only), every frame of the real-time pass read back. Before is this
branch with `far_hole` returning the nodes' own box (`main`'s behaviour plus
the measurement). Separate binaries, the after runs alternating with the third
before run. The CPU sat at 77–95 °C with the lid closed; the GPU at 55–76 °C.

What is left is not swapping. In nearly every frame a few dozen pixels
(0.001–0.03%) show nothing for a frame or two. Most likely these are cracks
where neighbouring nodes or the far terrain meet, which a frame's motion opens
and closes. They are the next step to the gate's "no frame shows sky where the
finished frame shows terrain". The loading figures of the same runs match
note ⁷⁷ (low 0.19–0.35% mean loading, down 0.70–0.73%), so the swap costs
nothing measurable there.

⁸⁰ **A hole is inside land (block 3.0a), 2026-11-09.** The first hole count
(⁷⁹) also counted skylines. Frames saved from the low flight showed every pixel
that went land, nothing, land within four frames sitting on the edge of a ridge
against the sky. A stepped ridge slides across pixel boundaries as the eye
moves, and nothing is missing there. So `HoleTracker` and the kept-frame
comparison now count a pixel only when it, and the pixels on all four sides of
it, showed land: in the frame before, for the real-time pass, and in the
finished frame, for the kept frames. Measured on `main` after #319 against the
same build with `far_hole` reverted, one run each, alternating, on AC power,
with the CPU at 53–92 °C. The swap holes are still caught: 19 and 23 visible
frames before, none after.

What is left is inside land. It is present in nearly every frame of the down
flight, which looks at ground only: a few dozen pixels (about 0.004%) where
the clear colour shows through the ground for a frame or two. These are cracks
in the surface, the kind a viewer sees as sparkles. They are the next step in
#318.

⁸¹ **Sealing the voxels' T-junction cracks (block 3.0a), Linux, 2026-11-09.**
Frames saved from the down flight showed the specks left after ⁸⁰ as single
pixels in the middle of flat grass. That is a greedy mesh's T-junction: a long
quad's edge passes a corner of the shorter quads beside it, the corner lands a
rounding error off the projected edge, and a pixel centre falls through to the
clear colour. Every vertex now records which side of its quad it is on along
the face's two in-plane axes (`Vertex::with_corner`, two spare bits beside the
node index). `mesh.wgsl` moves it out by `CRACK_SEAL` = 0.00005 of its
distance from the eye, which is 0.05 px at 1080p.

| Seal | Down: hole frames | Low: hole frames | Golden `lod_boundary` / `terrain` (`main`: 0.000% / 0.072%) |
|---|---|---|---|
| none (`main`) | 897, 898 | 673, 690 | -- |
| 0.000005 (0.005 px) | 203, 202 | 415, 448 | 0.038% / 0.095% |
| **0.00005 (0.05 px)** | **7** | **330** | 0.334% / 0.273% |

The smaller seal leaves a quarter of the down flight's frames cracked, so the
rounding error here is larger than 0.005 px. The chosen seal moves edges by a
twentieth of a pixel. The goldens still pass at their threshold of 0.5% and
were not regenerated; the tightest is `lod_boundary` at 0.33%. One pass with
CPU 52–94 °C and GPU 57–72 °C, with the lid closed.

The low flight keeps about 330 frames with a few pixels. The down flight shows
these are not the voxels' cracks. Saved frames show them on skylines of voxel
ridges: a coarse node replaced at the skyline drops the ridge by
a pixel, and the approaching ridge covers it again a few frames later. That is
an LOD swap's silhouette changing, not a hole; R1 and mesh-ahead shrink it
(#318, `docs/PROPOSAL_LOD_TRANSITIONS.md`).

⁸² **The work-time tail while flying (block 3.0a), Linux, 2026-11-09.**
`--bench flight` now reports the slow end of each frame's work: streaming
and drawing, without waiting for the display or the per-frame readback. It
gives p99, p99.9, the worst frame, and frames over one and two 60 Hz intervals.
`main` at `f3f37dc`, one run each, 1280×720, High, with the lid closed (CPU
52–94 °C):

```
           p99      p99.9    max       > 16.7 ms   > 33.3 ms
low        4.5 ms   6.7 ms   11.0 ms   0           0
high       4.4 ms   5.7 ms    7.4 ms   0           0
down       3.8 ms   5.1 ms    6.1 ms   0           0
toward a peak  3.7 ms   7.3 ms   10.4 ms   0           0
```

So streaming and drawing are not what stutters while flying here. The worst
frame is two-thirds of an interval. The exit gate's frame-time item (p99.9
under one interval, nothing over two) is about the whole frame, which this
does not measure: the simulation's tick, the GPU and the display's pacing. That
needs the game's own loop, which is the next measurement in #318.

⁸³ **The whole frame in the game's own loop (`--bench walk`, block 3.0a),
Linux, 2026-11-09.** The work time in ⁸² leaves out the simulation's tick and
the GPU. `--bench walk` runs the game's own loop offscreen: `Game::advance`
(the simulation and the server, in process), voxel and far streaming, and the
renderer. It times each frame from its start until the GPU has finished it,
paced at 60 Hz, once the spawn has loaded. The player either walks forward
for 30 s, jumping every second, or with `--fly` spectates (F4) and flies
forward. `main` at `562e3f4` (#322) with this PR, one run each, CPU 53–61 °C, GPU
up to 64 °C:

```
                   moved        p99      p99.9    max       > 16.7 ms   > 33.3 ms
1280x720  walk      26 blocks   6.0 ms   6.3 ms    8.6 ms   0           0
1280x720  fly      719 blocks   6.6 ms   7.3 ms    8.4 ms   0           0
1920x1080 walk      26 blocks   7.7 ms   7.9 ms    8.3 ms   0           0
1920x1080 fly      719 blocks   9.3 ms  12.4 ms   13.3 ms   0           0
```

On this machine the loop meets the gate's frame-time terms: p99.9 under one
60 Hz interval and no frame over two. The walk stops against the terrain
after 26 blocks, so it measures the tick more than the streaming; the flight
measures the streaming. Not measured here: the display's pacing (a window's
present mode), the start-up `--bench tune` child, and the other machines.
The owner's stutters, if they persist, are most likely in one of those.

⁸⁴ **Coarse cells one block tall (block 3.0b, R1b+R1c, #327), Linux,
2026-11-10.** Levels 1 and 2 of the voxel rings now have cells 2^L blocks wide
and 1 block tall, and level 3 has 4-block-tall cells, so a terrain step no
longer doubles at the 160 m and 288 m edges. AO on a coarse top face is scaled
to its cell's width. `--bench gate`: `main` at `244d9a1` against this branch,
separate binaries, alternating, 2 runs each. The CPU was at 52–92 °C with the
lid closed. CPU/frame was recorded for the ground eye only, which is why the
other rows show `--`.

```
            FPS             GPU/frame         voxel triangles drawn
ground   1,578 -> 1,429   0.563 -> 0.626 ms   165,711 -> 259,850 (+94,139)
hill     1,753 -> 1,548   0.513 -> 0.593 ms    99,170 -> 196,619 (+97,449)
flight   2,435 -> 2,417        (far terrain only, unchanged)
```

The ground eye's growth is under the issue's bound: M2 allowed at most +129k
(`docs/PROPOSAL_LOD_TRANSITIONS.md` §5.1), and +94k was measured. CPU/frame at
ground goes from 0.174 to 0.180 ms: no draws were added, and the cost lands on
the GPU. Generating and meshing a level-2 node takes 1.5–1.65× as long, with
2.5× its triangles. `--bench flight`, one run each (`main` → this branch):

```
           loading         frames with a hole pixel   work p99.9
low        0.29% -> 0.21%   334 -> 245                 6.6 -> 3.7 ms
high       0.18% -> 0.30%     4 ->   3                 5.3 -> 4.9 ms
down       0.69% -> 0.69%     6 ->  22                 5.6 -> 5.5 ms
to a peak  0.17% -> 0.18%     0 ->   0                 5.5 -> 4.2 ms
```

No frame has a hole over 0.1% of the screen in either. The low flight's
silhouette changes at LOD swaps (⁸¹) drop by about a quarter, as the
proposal expected. **On the M3** the extra GPU time measured here (11–16%)
would cost more than its 0.083 ms of headroom at Low on the ground (proposal
§2). Before this holds there, R3a (circular rings, about −35k triangles at
ground) and the ring-3 decision have to pay part of it back, and the Mac has
to measure it.

⁸⁵ **Circular rings for the split (block 3.0b, R3a, #327), Linux,
2026-11-10.** Rings were Chebyshev squares, so detail reached √2 farther
along the diagonals than along the axes. A node now splits by its horizontal
Euclidean distance. The vertical part stays `max`-combined, as in
`node_distance`, because folding it into the sum broke the one-level balance
under the vertical squash. The outer reach, and with it `covered_box_3d` and
the far terrain's hole, is the Chebyshev cube as before. `--bench gate`:
`main` at `79ceb55` (R1b+R1c) against this branch, separate binaries,
alternating, 2 runs each. The CPU was at 60–89 °C with the lid closed.

```
          draws          voxel triangles        FPS             CPU/frame        GPU/frame
ground    1,046 -> 836   259,850 -> 213,381     1,433 -> 1,504   0.179 -> 0.172   0.624 -> 0.593 ms
hill        530 -> 446   196,619 -> 160,291     1,550 -> 1,624   0.170 -> 0.162   0.591 -> 0.559 ms
```

That is −18% triangles and −19% draws, which pays back about half of R1b's
+94k at ground. `lod_probe`'s M1 over the full 72-yaw turn gives −35,514
drawn triangles at ground, which is the proposal's estimate of −35k. One
flight-eye run read 2,100 FPS with a GPU p99 of 1.16 ms, against 2,404–2,426
in every other run; the flight eye draws no voxel nodes, so this is most
likely heat. `--bench flight` (`main` → this branch, one run each): low has
loading 0.19% → 0.20%, frames with a hole pixel 277 → 220, and work p99.9
5.2 → 2.3 ms. Toward the peak has loading 0.19% → 0.24%, no holes in either,
and work max 8.7 → 5.6 ms. One golden changed, `lod_boundary` (3.52%): the
level-0/level-1 seam moves, and fewer trees stand in the diagonal corners,
because trees grow at level 0 only (M6 at the ground eye: 40 → 31). R2 (trees
beyond the first ring) answers that.

⁸⁶ **Trees beyond the first ring (block 3.0b, R2, #332), Linux, 2026-11-10.**
Levels 1–3 now draw the oaks that level 0 would grow, as instances on the
coarse nodes' drawn tops: the real oak (188 triangles) at levels 1–2 and two
boxes at level 3. Each model is one draw, culled per node with the node's box
grown to its trees. `--bench gate`, `main` at `ae87b22` against this branch,
separate binaries, alternating, 3 runs each. The machine was cooled to about
50 °C first and then ran at 47–92 °C. The ground eye was noisy on both sides,
so the best run of each is used. The hill eye was steady:

```
          GPU/frame (best / steady)      CPU/frame
ground    0.587 -> 0.618 ms (+0.031)     0.170 -> 0.209 ms (+0.039)
hill      0.552-0.556 -> 0.583 ms (+0.028)  0.160 -> 0.198 ms (+0.038)
flight    0.358 -> 0.358 ms              0.074 -> 0.074 ms (no trees in view)
```

Over this and the subagent's two earlier rounds, the extra GPU time is
consistently 0.023–0.031 ms, at the edge of #332's +0.03 ms. The CPU cost is
the per-frame visibility pass over the resident tree-bearing nodes and the
rebuilt instance list. The gate's camera turns every frame, so the list
changes every frame; a still camera skips the upload. `--bench flight` toward
a peak: no holes, work p99.9 2.6–3.4 ms on both. In the low flight, the count
of frames with a hole pixel is about twice `main`'s (238–276 → 496–548, worst
0.001% of the screen). Most likely these are trees appearing at the frustum's
edge; this is not confirmed. One golden changed, `lod_boundary` (0.41%):
trees now stand on the far slopes where there was a tree line.

⁸⁷ **The swap lag while flying -- does mesh-ahead pay (block 3.0a, #378),
Linux, 2026-11-10.** What remained of the owner's holes after #319–#321
(issue #318's progress note) was a silhouette changing at an LOD swap, not a
missing pixel, and mesh-ahead (meshing the finer level before the ring edge
arrives) only pays if that swap happens noticeably late. This measures
first. `NodeStreaming::swap_lags()` times a node whose replacement had not
landed: frames from the search that first found it stale to the frame it
actually unloaded (design decision 1 -- only nodes something replaces, never
one simply left behind or seen visible again first). No clock inside
`NodeStreaming` (rule 2): it counts its own `update` calls, and `--bench
flight` converts frames to ms and blocks at the frame rate the flight
achieved (frames drawn over seconds flown) and its speed (24 blocks/s).
Quiet machine (load average 2–4, nothing else compiling), 1280×720, High,
binary `8699d1d`; every flight ran at 59.6–60.0 FPS, so its nominal
conversion equals the achieved one. A third low run at the achieved-rate
conversion is the last line:

```
              n       p50      p90      p99      max     (blocks: p50/p90/p99/max)
low        16,197   133 ms   167 ms   183 ms   217 ms     3.20 / 4.00 / 4.40 / 5.20
low        16,197   133 ms   200 ms   233 ms   250 ms     3.20 / 4.80 / 5.60 / 6.00
high       21,822   133 ms   167 ms   233 ms   317 ms     3.20 / 4.00 / 5.60 / 7.60
down       19,240   117 ms   183 ms   350 ms   417 ms     2.80 / 4.40 / 8.40 / 10.00
to a peak  28,435   133 ms   167 ms   217 ms   233 ms     3.20 / 4.00 / 5.20 / 5.60
low (3rd)  15,630   151 ms   218 ms   268 ms   302 ms     3.62 / 5.23 / 6.44 / 7.25
```

**Decision rule (#378 decision 4): no prefetch on Linux.** Every flight's
p99 is at most 8.4 blocks, about half a chunk; the worst single swap in any
flight came 10 blocks late, against ring edges 160 m to 1 km away. Most of
a swap's lag is fixed: a search answer (tens of ms) plus meshing and the
paced upload, about 8 frames. The frame terms of the same flights are in
the rows above (work p99 2.1–3.2 ms). Windows and the M3 print the same
`SWAP LAG` line; they are the machines where it could still come out late.

A first measurement on this branch, taken while other sessions compiled
(load 10–13) and while the mutation check was rewriting
`streaming.rs`/`flight.rs` on disk, read low p99 18 blocks and high n = 0.
Both were artefacts: the quiet runs above count 21,822 swaps in the high
flight, and low's lag was its work time (p99 18.1 ms against 2.1 ms here)
under contention. A measurement taken on a loaded machine is not one.

⁸⁸ **The M3's gate and item 0's low flight (block 3.0, #386), macOS,
2026-11-10.** The first M3 numbers since 2026-09-27, and the ones #386 was
blocked on: the owner offered the runs himself, in the session he was typing
in, which is what that issue asks for. Conditions, because the last M3 row was
taken on 19% battery: AC power throughout (67% to 76%, charging), lid open,
Chrome, VS Code, Slack, Spotify and Google Drive closed, the release build
finished at 20:52 with nothing compiled or tested after it, and the machine
quiet from 20:59 -- `mobileassetd` was using a core when the session began, so
the script waited for it to finish rather than measure into it. Two runs of
each, both in the row: keeping the better of two is how ⁵⁵'s factor of 2.3
hides. `pmset -g therm` reports "No thermal warning level has been recorded" on
Apple Silicon, so the thermal evidence here is the idle protocol and the power
state, not a throttle level anyone read off the machine.

**The gate holds at Medium**, a quality step above the last M3 row: on
2026-09-27 the ground eye held 1,000 only at Low (1,090 FPS, ⁶⁷), and `--bench
gate` now picks Medium itself and reads 1,118 and 1,148 FPS there. Read that as
the state of the machine, not as a 3.0b delta. #298's warm-up change landed in
between, and ⁷⁵ says rows before 2026-11-09 read FPS low and CPU/frame high, so
part of the difference is the measurement and part is the engine, and nothing
here separates them. Run to run: ground +2.7%, hill +1.5%, flight +4.1%, the
second run higher each time -- the upward ramp that ⁵⁵ and ⁷⁵ describe, well
inside the 10% that would have meant throwing the pair away. The commit,
874c771, is #403, part 1 of 3 of #379's split; the session doing that split
says part 1 changes nothing that is drawn, so this is 3.0 with part 1 in rather
than a clean 3.0b number. Parts 2 and 3 -- ec0cae0 and 9c60b14, the f64 eye
and the render anchor -- landed within the hour after these runs, so the
split as a whole is unmeasured on the M3 even now.

**Chunks and triangles are `--` on purpose.** This binary's `--bench gate`
SUMMARY prints draws and nodes, not chunks and triangles, so those cells would
have had to borrow a number from another machine's row -- which is what ³⁰ is
about. What the M3 measured is in the milestone cell instead: 836 draws over
464 of 1,568 nodes at the ground eye, 446 over 230 of 779 at the hill. Both
draw counts are identical to the Linux rows at ⁸⁵ and ⁸⁶, which is what rule 1
predicts for the same fixed eyes.

**There is no GPU/frame figure, and it is not an oversight.** Every run printed
`GPU/frame n/a (disabled after warmup: 2 to 13 valid but about 1,020 invalid
warmup samples (a working backend produces zero invalid))`. That is the Metal
behaviour `bench.rs` already documents where it decides to disable timing
("found on Metal: every sample invalid, and the pass-scoped machinery itself
cost ~20% FPS and +30% CPU/frame there"), and `--gpu-timing auto` turning it
off is the deliberate response, not a failure of this run. `--caps` on this
adapter reports `Apple M3 (IntegratedGpu, Metal)`, `[yes] TIMESTAMP_QUERY`,
`[NO ] TIMESTAMP_QUERY_INSIDE_ENCODERS`, `[NO ]
TIMESTAMP_QUERY_INSIDE_PASSES`: the base tier the bench uses is advertised and
still returns unusable values. The consequence for this block is the part worth
remembering -- ⁸⁴, ⁸⁵ and ⁸⁶ express 3.0b's cost as GPU/frame, and the Mac
cannot be compared on that metric at all while this holds, which is why this
row argues from FPS and CPU/frame only.

**The flight** is item 0's low flight, run twice at 1280×720 so it sits beside
the Windows and Linux rows in the flight table, and twice at 1920×1080, which
is what `check-phase-gate.sh` measures (it passes no `--size`, and
`DEFAULT_SIZE` is 1080p). `--bench flight` prints no far-terrain quality and
none was given on the command line, so unlike the gate rows these two do not
record one. Against item 0's terms, at 1080p: the frame terms pass (p99.9 5.5
ms in both runs and nothing over 33.3 ms; run 2 had one frame over 16.7 ms, max
21.8 ms, which the term allows), the pop silhouette p99 is 0 against a limit of
2, and HOLES (7 and 6 frames) and STALE (12 and 11 kept frames) both miss their
`= 0` terms. Two things to weigh before reading that as an M3 failure. The
Linux low flight misses the same two terms at the nearest commit measured --
330 hole frames and 10 to 13 kept, ⁸¹ -- so it is not a machine difference. And
the term is resolution-sensitive: the same flight on this machine at 720p
counts 1 and 0 hole frames, while the gate script measures at 1080p and every
row in the holes table above was taken at 720p. Whether 3.0 closes on that is
the owner's call, not this row's.

⁸⁹ **The M3's gate and 1080p low flight again, at 0ab0cc3 (block 3.0, #386),
macOS, 2026-11-11.** The runs ⁸⁸ said were missing: the same machine, the same
commands, after the rest of #379's split and #405 landed. Conditions: AC power,
battery 100% and charged, lid open, display on during every run. The release
build finished at 01:25:46. A planning agent's Python estimate held one CPU
core from about 01:25:50 to 01:27:50 (the agent disclosed it afterwards); that
ended 4 minutes before any run, so it bears on the cool-down, not on a measured
frame. The quiet-machine check (no process above 25% CPU) passed at 01:31:46,
and the first run started then. `--bench gate` twice and
`--bench flight --eye 8,120,8 --look 1,-0.15,0.3 --seconds 20` twice, all in
the rows, "run 1 / run 2": neither pair is reduced to its better run.

**Gate run 1 is not a clean measurement.** While it ran, four read-only Claude
planning agents were active in the Claude app; they were stopped at about 01:33,
between the two runs. Run 2 and both flights ran on a quiet machine. Run 1 is
11.9% (ground), 11.0% (hill) and 14.2% (flight) lower in FPS than run 2, with
12.5%, 12.6% and 16.0% more CPU/frame (0.476, 0.475, 0.167 ms against 0.423,
0.422, 0.144 ms). ⁸⁸ measured the run-to-run ramp on this machine at +1.5% to
+4.1%, so an 11-14% gap is several times the normal spread and has a known
cause. The tail suffered far more than the mean: under agent load the p99
roughly doubled (ground 2.021 vs 0.974 ms). Run 1 is recorded because it
happened and is labelled, and **the comparison below uses run 2 only**. Run 1 still meets the
gate (1,018, 1,010 and 2,968 FPS), but only just on the ground and hill eyes,
which is worth knowing about a machine with other work on it.

**Against 874c771 (⁸⁸), run 2 of this table against both of that one:**
ground 1,118 / 1,148 -> 1,155 FPS and 0.444 / 0.424 -> 0.423 ms; hill 1,113 /
1,130 -> 1,135 FPS and 0.429 / 0.422 -> 0.422 ms; flight 3,269 / 3,404 -> 3,461
FPS and 0.149 / 0.145 -> 0.144 ms. Against ⁸⁸'s second run that is +0.6%, +0.4%
and +1.7% in FPS: inside the run-to-run ramp ⁸⁸ measured (+1.5% to +4.1%), so
nothing here shows a cost or a gain from the commits in between. What
`git log --oneline 874c771..0ab0cc3` adds to the engine: #404, the camera's eye
as f64 (#379, part 2 of 3); #407, the render anchor (#379, part 3 of 3); and
#405, mesh jobs holding a world snapshot so the tick no longer clones the world
(#387). The rest of the range is documentation. With #404 and #407 in, #379's
split is measured on the M3 for the first time; #405 is visible in the flight
below. Same caveat as ⁸⁸: #298's warm-up change landed before these rows and ⁷⁵
says rows before 2026-11-09 read FPS low and CPU/frame high, so a delta against
a row from before that is partly the measurement; 874c771's rows were taken
after it, so this comparison is not affected by it.

**GPU/frame is `--` because the bench disables GPU timing on Metal**, exactly as
in ⁸⁸: every run printed `GPU/frame n/a (disabled after warmup: ...)` with 2 to
18 valid and about 1,006 to 1,022 invalid warmup samples. Issue #410 tracks it.

**The flight is at 1080p, the bench's default size**, because gate item 0 is
judged at that size (`check-phase-gate.sh` passes no `--size`). Against item
0's terms, both runs, quiet machine, 20 s, 80 kept frames:
- Frames: loading worst 1.49% / 1.50%, work p99 2.6 / 2.7 ms, p99.9 3.1 / 3.2
  ms, max 6.1 / 5.8 ms, nothing over 16.7 ms or 33.3 ms.
- HOLES: 0 and 6 of 1,200 frames, worst 0.000% in both, none under a late swap.
  `HOLES == 0` holds in one run of two.
- STALE: 11 and 12 kept frames, worst 0.008%, none under a late swap. Item 0's
  `STALE <= 0` is still missed on the M3.
- POPS: 118 and 119 swaps, silhouette p50/p99/max 0/0/8 and 0/0/6 px. The p99 of
  0 px passes `POP_P99_PX=2`.
- SWAP LAG: p50/p90/p99/max 83/100/117/117 ms in both runs (2.0/2.4/2.8/2.8
  blocks), n = 16,584.
- WORLD CLONES: 0 in 20.0 s, 0.0 clones/s, 0 bytes/s, in both runs. That is
  #405 visible in the numbers.

For comparison, ⁸⁸'s 1080p flight at 874c771 counted 7 and 6 hole frames and 12
and 11 kept stale frames. main has moved since these runs (flight.rs,
streaming.rs and check-phase-gate.sh changed in #406 after 0ab0cc3), so these
rows describe 0ab0cc3 and nothing later.

⁹⁰ **#398 PR A against main on the M3, an A/B at 16d153f and cdc1d08,
macOS, 2026-11-11.** PR A is meant to change no behaviour (the far terrain's
streaming decisions moved out of the GPU path), so this measures whether it
did. A = `origin/main` at 16d153f; B = `refactor/398-far-plan` at cdc1d08, whose
merge-base with main is 16d153f. Both were built in release in one session and
copied aside; the two builds finished at 03:55:43 and the first run started at
04:01:02 (5 min 19 s later). Conditions: AC power in every pre and post
snapshot, battery 100% and charged, lid open, display on; `pmset -g therm`
recorded no thermal, performance or CPU-power warning (the platform reports
none, which is not proof of no throttling). Before every run the busiest process
was at most 14.4% CPU (`loginwindow`, before gate A-2 and gate B-2); all others
at most 1.8%. Design: `--bench gate` A, B, A, B, A, B, then `--bench flight
--eye 8,120,8 --look 1,-0.15,0.3 --seconds 20` (1080p, the default size) in
the same order, about 2 minutes between runs. Every run is in the rows, in run
order; none was dropped. GPU/frame is `--` because the bench disables GPU
timing on Metal (#410).

**CPU/frame is equal.** Medians of three, A against B: ground 0.421 / 0.421 ms,
hill 0.423 / 0.422 ms, flight 0.142 / 0.142 ms. The differences are at most
0.003 ms and the spread inside either variant is as large, so nothing separates
them. FPS agrees: 1,157 / 1,156 (ground), 1,140 / 1,140 (hill), 3,489 / 3,489
(flight) as medians. Every gate run printed `GATE: MET at Medium`; this note
does not judge the gate.

**The low flight's STALE is 11 kept frames in every run, A and B alike,** inside
the 11, 12 and 11 of #398 step 1's base runs. Loading (mean 0.10-0.11%, worst
1.49%), work p99 (2.5 against 2.6 ms), nothing over 16.7 or 33.3 ms, and swap
lag p99 (117 ms, 2.8 blocks) are unchanged. POPS silhouette p99 is 0 px in all
six; the max is 6 px except 8 px in B's third run.

**HOLES differed in these six runs and is intermittent on main too.** A: 0 / 0 /
0 of 1,200 frames. B: 7 / 5 / 7, each time at t of about 10.7 s, eye about
[253, 83, 82], first hole pixel (549, 391), 1-2 pixels, worst 0.000%, none under
a late swap. Afterwards, reruns by the PR A author: main (A binary) 5 and 0;
cdc1d08 (B binary) 0, 0, 0, 0; a logging build of cdc1d08 0, 6, 0, 0. Logging
builds of both commits produce the same select, remove and insert sequences
apart from timing-dependent batching. main's own earlier records agree: ⁸⁸
(874c771) 7 and 6, ⁸⁹ (0ab0cc3) 0 and 6. So 5 to 7 hole frames at about t =
10.7 s occur on main as well and come and go between runs of one binary; the
six runs above, three each, cannot attribute them to PR A.

**Judgement: PR A is neutral on CPU/frame and on STALE** on the M3. HOLES cannot
be assigned to either side from this data.

⁹¹ **Underground, the far terrain is neither seen nor paid for (#424), Windows,
2026-11-15.** The owner's play-test of 2026-11-14 found a striped curtain
underground and a lower frame rate in caves than above them. Issue #424's first
decision is to measure before building, so: `--bench 64 --eye X,Y,Z` without
and with `--far` (the far terrain Off and High), alternating, twice each, at
three eyes of the default world. The cave eye stands in a sealed cave of
16,260 air blocks found by flood fill, 42 blocks under the surface; the second
eye is 80 blocks under the ground gate eye, inside solid rock, as a spectator
is; the third is the ground gate eye itself. Each row is the mean of two runs.

| eye | far | `main` FPS | `main` GPU/frame | `main` far triangles | this PR FPS | this PR GPU/frame | this PR far triangles |
|---|---|---|---|---|---|---|---|
| cave (16.5, −24.4, 16.5) | Off | 13,426 | 0.045 ms | -- | 12,275 / 13,245 | 0.045 ms | -- |
| cave | High | 5,134 / 5,321 | 0.151 / 0.154 ms | 716,736 | 13,643 / 13,050 | 0.046 / 0.045 ms | 0 |
| in rock (8, −40, 8) | Off | 13,727 | 0.006 ms | -- | 30,496 / 28,019 | 0.005 ms | -- |
| in rock | High | 5,332 / 5,802 | 0.153 / 0.147 ms | 718,771 | 29,483 / 28,806 | 0.005 ms | 0 |
| ground (8, 40, 8) | Off | 5,005 / 5,709 | 0.138 / 0.126 ms | -- | 5,098 / 5,449 | 0.130 / 0.134 ms | -- |
| ground | High | 3,215 / 3,267 | 0.255 / 0.244 ms | 720,819 | 3,295 / 3,202 | 0.252 / 0.248 ms | 720,819 |

**What it confirms.** Off closes the gap, so the cost is the far pass and it
is on the GPU: 29 visible nodes and 4,409 voxel triangles, with 716,736 far
triangles drawn on top for +0.10 ms of GPU time and nothing seen. It is not
the visibility search or cave streaming. After the change the search says the
eye is shut in, the far pass draws nothing, and High is within noise of Off.
The ground eye, which is open to the sky, draws the same 720,819 triangles
for the same GPU time.

**What it does not confirm.** A cave *slower than the surface* was not
reproduced here: on the RTX 4060 the cave eye with High ran at 5,200 FPS on
`main` against the ground eye's 3,200. What is measured is the waste, not the
dip. On the M3, which is bound by the far terrain's triangles, the same waste
is a larger share of a frame; that row is the owner's to add there.

**Read GPU/frame and the triangle counts, not CPU/frame, across the two
columns.** The `main` runs shared the machine with other sessions' work (a
build was running before four of the twelve; where there was a choice the
table has the clean run, which is why two `main` cells hold one number), and
the runs of this PR had it to themselves. CPU/frame is lower in every one of
them for that reason (ground, High: 0.197 ms against 0.108 ms on identical
work), and the in-rock eye's Off going from 13,727 to 29,000 FPS is the same
effect, not this change.

**The curtain** is fixed in `far.wgsl` and is not a frame-rate matter on this
GPU; `golden.rs` counts it instead. From (8, −40, 8) with no voxels drawn,
looking level at a side of the voxels' box, 121,660 of 129,600 pixels were far
terrain on `main`; now 30,337 are, all of them skirts at and beyond the box's
side, and none in the lowest two fifths of the frame where `main` filled all
51,840.

⁹² **#432 (one ground rule for every level, #423) against main on the M3, an A/B at `df1aaf3` and `28f541a`, 2026-11-21.** Release builds, `--bench gate` twice per binary alternating A, B, A, B, then each flight twice per binary, all in one window: AC power with a charger attached (battery 80% and not charging, before and after), no thermal or performance warning recorded by `pmset -g therm`, the built-in display only, at brightness 0, the external monitor unplugged, no agents or builds running, and 5 quiet minutes before the first run (a Time Machine backup was waited out). Both runs of each are in the rows as they came out.

The gate holds at Medium on every eye. The hill eye is 4.6% slower and the ground eye 1.1%: #432 draws fewer nodes (388 against 446 on the hill) but its coarse cells are cut where the level-0 ground is, which costs triangles (the PR body has the census).

The two 1920x1080 flights from `scripts/check-phase-gate.sh`, both runs, main then #432:

| Flight | HOLES (frames) | STALE kept frames | POPS swaps | POPS px p50 / p99 | silhouette px p99 | SWAP LAG p50 / p90 / p99 / max ms |
|---|---|---|---|---|---|---|
| low, main | 8 of 1,200; 0 of 1,200 | 12; 13 | 118; 117 | 5,898 / 49,300; 5,915 / 56,074 | 0; 0 | 83 / 100 / 117 / 117 (both) |
| low, #432 | **0 of 1,199; 0 of 1,199** | 13; 14 | 173; 173 | 6,387 / 41,772; 6,503 / 38,018 | 0; 0 | 83 / 117 / 150 / 150 (both) |
| toward a mountain, main | 0; 0 of 1,800 | 0; 0 | 108; 107 | 11,227 / 57,966; 13,212 / 52,952 | 0; 0 | 83 / 100 / 133 / 150; 83 / 100 / 117 / 133 |
| toward a mountain, #432 | 0 of 1,798; 0 of 1,799 | 0; 0 | 186; 184 | **3,040** / 39,136; **3,712** / 43,942 | 1; 1 | 83 / 100 / 133 / 167; 83 / 117 / 133 / 167 |

Main's first low flight shows the hole #432 closes (a pit's floor seen as sky while the node under it loads, `docs/PHASE3_ARCHITECTURE.md` §9.5); it is intermittent there, which is why the second run reads 0. The cost of closing it is the swap lag's tail on the low flight (p90 100 to 117 ms, p99 117 to 150 ms): a split node is now searched as open, so the first search after a crossing asks for about 23% more nodes, each generated, found hidden and dropped. That drop counts as a swap, which is why POPS has more swaps (173 against 118) and a higher p50 on the low flight while its p99 falls; toward a mountain the swap pixels' median falls from 11,227 to 3,040. STALE (13 to 14 against 12 to 13) predates this PR and is not changed by it.

⁹³ **#437 (a coarse summit stands at its highest half's mean) and #436 (levels 0-2 morph their heights) against main on the M3, one A/B/C at `c3c862d`, `bf1dd42` and `35bc349`, 2026-11-21.** Release builds, `--bench gate` twice per binary alternating main, #436, #437, then each flight twice per binary, in one window: AC power with the battery at 100% and charged, no thermal or performance warning recorded by `pmset -g therm`, the built-in display only, at brightness 0, the external monitor unplugged, no agents or builds running, and 5 quiet minutes before the first run. Both runs of each are in the rows as they came out; #436's rows are in its own PR.

#437 changes only which height a coarse cell holding a summit takes, so it draws the same nodes (778 at the ground eye, 388 at the hill eye) and 0.3% fewer triangles at the ground eye (1,378,112 against 1,382,520); every eye is within 0.5% of main. The flights, main then #437, both runs:

| Flight | HOLES (frames) | STALE kept frames | POPS swaps | POPS px p50 / p99 | SWAP LAG p50 / p90 / p99 / max ms |
|---|---|---|---|---|---|
| low, main | 0 of 1,197; 0 of 1,198 | 14; 14 | 175; 173 | 6,409 / 42,349; 6,266 / 42,185 | 84 / 117 / 150 / 150; 83 / 117 / 150 / 150 |
| low, #437 | 0 of 1,199; 0 of 1,199 | 14; 15 | 171; 175 | 6,616 / 39,000; 6,422 / 38,452 | 83 / 117 / 150 / 150 (both) |
| toward a mountain, main | 0 of 1,799; 0 of 1,799 | 0; 0 | 185; 189 | 3,246 / 42,974; 3,704 / 44,849 | 83 / 100 / 133 / 167; 83 / 117 / 133 / 167 |
| toward a mountain, #437 | 0 of 1,799; 0 of 1,799 | 0; 0 | 186; 190 | 3,197 / 44,743; 3,282 / 44,805 | 83 / 117 / 150 / 167; 83 / 100 / 133 / 167 |

The mountain zoom pairs (a far view cropped and enlarged against the near view of the same ground, judged by a vision model) put level 3 against level 1 at severity 1 with this rule, against 3 ("pillars and spires along the crests") before it; the plain mean, measured as a reference, puts level 3 against level 2 at 4 (the peak sinks).

⁹⁴ **#436's two flights against main, from the A/B/C in footnote 93** (the same window and conditions; main is `c3c862d`, #436 is `35bc349`, both runs of each):

| Flight | HOLES (frames) | STALE kept frames | POPS swaps | POPS px p50 / p99 / max | SWAP LAG p50 / p90 / p99 / max ms |
|---|---|---|---|---|---|
| low, main | 0 of 1,197; 0 of 1,198 | 14; 14 | 175; 173 | 6,409 / 42,349 / 53,263; 6,266 / 42,185 / 52,976 | 84 / 117 / 150 / 150; 83 / 117 / 150 / 150 |
| low, #436 | 0 of 1,194; 0 of 1,188 | 14; 14 | 203; 198 | 3,852 / 39,621 / 66,724; 4,601 / 49,857 / 61,061 | 84 / 134 / 151 / 168; 84 / 135 / 168 / 168 |
| toward a mountain, main | 0 of 1,799; 0 of 1,799 | 0; 0 | 185; 189 | 3,246 / 42,974 / 71,682; 3,704 / 44,849 / 71,808 | 83 / 100 / 133 / 167; 83 / 117 / 133 / 167 |
| toward a mountain, #436 | 0 of 1,799; 0 of 1,799 | 0; 0 | 208; 208 | 3,223 / **22,347** / 25,887; 3,138 / **22,352** / 27,585 | 83 / 100 / 133 / 183 (both) |

Toward a mountain the morph halves the worst swaps (p99 22,347 against 42,974 pixels; max 26,000 against 72,000), which is what it is for: heights slide over a band instead of stepping in one frame. A swap still counts its pixels when only shading changes, which is the residual (riser materials and ambient occlusion per level, trees). The cost is 2.5% at the ground eye from the triangles the per-cell move keys add, and a longer swap-lag tail on both flights (max 168 and 183 ms against 150 and 167). No hole on either flight.

⁹⁵ **#438's quiet A/B and its two flights** (main is `b2fc847`, #438 is `cf9a623`, both built in release from the same worktree at 10:39 and checked distinct; the run waited for 5 quiet minutes, then gate A, B, A, B, then each flight A, B twice; both runs of each):

| Flight | HOLES (frames) | STALE kept frames | POPS swaps | POPS px p50 / p99 / max | SWAP LAG p50 / p90 / p99 / max ms |
|---|---|---|---|---|---|
| low, main | 0 of 1,194; 0 of 1,196 | 15; 15 | 202; 207 | 3,962 / 38,584 / 48,920; 4,035 / 36,655 / 65,378 | 84 / 134 / 168 / 168; 84 / 134 / 151 / 167 |
| low, #438 | 0 of 1,194; 0 of 1,187 | 16; 16 | 258; 254 | **1,650** / 39,233 / 45,777; **1,827** / 40,286 / 64,951 | 101 / 151 / 235 / 235; 101 / 152 / 253 / 253 |
| toward a mountain, main | 0 of 1,798; 0 of 1,798 | 0; 0 | 204; 214 | 2,984 / 24,937 / 34,100; 2,886 / 25,379 / 32,631 | 83 / 100 / 133 / 167; 83 / 117 / 133 / 184 |
| toward a mountain, #438 | 0 of 1,798; 0 of 1,799 | 0; 0 | 226; 227 | 2,821 / **17,819** / 32,721; 2,590 / **18,612** / 39,209 | 83 / 117 / 150 / 200; 83 / 100 / 150 / 200 |

A swap still counts every pixel whose colour changes, so the typical swap on the low flight now changes less than half the pixels it did (p50 1,650 and 1,827 against 3,962 and 4,035), and the worst swaps toward the mountain drop by a quarter (p99 17,819 and 18,612 against 24,937 and 25,379). The cost is 4.2% at the ground eye and 2.2% at the hill eye (CPU/frame +0.019 and +0.010 ms): the extra quads cut where the parent's quads are (+2.6% and +2.2% vertices at the two eyes) and the texture cross-fade's second sample over the band's second half; a padded 16-byte vertex on its own measured free before the build (PR #438). The longer swap lag on the low flight (p99 235 and 253 against 151 and 168 ms) is each sibling group's parent being generated and meshed once (`ParentCache`). No hole on either flight. Gemini's zoom pairs (the lead's check, not a test) put every level-0 to level-3 pair at severity 1 against main's 3 at the 700 m to 220 m summit and the 1,200 m to 700 m grey stone.

⁹⁶ **#435's quiet A/B/C, and three other builds measured in the same window** (main is `c5b37e6`; #435 is `098f81e`, run as built at x2.5 and with `--far-quad-scale 3`; all built in release at 17:1x and checked distinct; the run waited for 5 quiet minutes, then gate main, x2.5, x3, #439, and the far-mesh branch at 1.5 and 2, twice, then each flight in the same order twice; both runs of each). The gate tries High first: main 941 / 946 at the ground eye and 860 / 924 at the hill eye, x2.5 990 / 983 and 942 / 946, x3 1,034 / 1,033 and 995 / 989, so none holds High and all hold Medium. This window ran 2 to 3% below the morning's (footnote 95: main's code at 1,078 and 1,059) with the battery charging; compare within a window.

| Flight | HOLES (frames) | STALE kept frames | POPS swaps | POPS px p50 / p99 / max | SWAP LAG p50 / p90 / p99 / max ms |
|---|---|---|---|---|---|
| low, main | 0 of 1,193; 0 of 1,192 | 16; 16 | 258; 255 | 1,456 / 37,517 / 41,075; 1,757 / 33,378 / 44,778 | 101 / 151 / 235 / 235; 101 / 168 / 252 / 252 |
| low, #435 x2.5 | 0 of 1,195; 0 of 1,196 | **2; 1** | 254; 257 | 1,788 / 39,632 / 42,920; 1,642 / 37,819 / 40,495 | 100 / 151 / 251 / 251 (both) |
| low, #435 x3 | 0 of 1,194; 0 of 1,195 | **2; 1** | 258; 261 | 1,432 / 38,771 / 44,298; 1,615 / 36,779 / 44,515 | 101 / 151 / 251 / 251; 100 / 151 / 234 / 234 |
| toward a mountain, main | 0 of 1,798; 0 of 1,798 | 0; 0 | 229; 232 | 2,381 / 22,523 / 32,577; 2,339 / 18,040 / 35,949 | 83 / 117 / 150 / 200; 83 / 100 / 150 / 200 |
| toward a mountain, #435 x2.5 | 0 of 1,798; 0 of 1,798 | 0; 0 | 226; 226 | 2,309 / 20,445 / 39,048; 2,166 / 18,482 / 33,430 | 83 / 100 / 150 / 200; 83 / 100 / 133 / 200 |
| toward a mountain, #435 x3 | 0 of 1,783; 0 of 1,798 | 0; 0 | 225; 225 | 2,718 / 21,670 / 34,695; 2,272 / 20,680 / 33,687 | 84 / 118 / 151 / 202; 83 / 100 / 150 / 200 |

At x3 the blocks cost less than main's smooth far surface (+7.0% at the hill eye, the gate's lowest); at x2.5 they hold the gate by 3.5% and stand 1.6% below main at the hill eye, which is why #435 ships x3. The stale frames on the low flight fall from 16 to 1 or 2 with #435's reselect every block. The other builds in the window, for the record and not landed: #439 (trees as level 0 draws them; `2f577d3`) measured 1,019 / 1,022 at the ground eye and **988 / 990 at the hill eye: Medium not met** on main, so it waits for #435; the far-mesh branch (`45100d8`, shared vertices with cut risers) measured 913 / 909 and 860 / 860 at x1.5, 965 / 966 and 914 / 913 at x2, with holes on the low flight at x1.5 (2 and 1 frames) -- fewer vertices than #435 at x2.5 but twice the triangles, and slower: the far pass's cost follows its triangles.

⁹⁷ **#439's quiet A/B on the main #435 made** (main is `5f6cf5c`, #439 is `5e772aa` = `2f577d3` with that main merged in; both built in release at 21:2x and checked distinct; 5 quiet minutes, then gate A, B, A, B, then each flight A, B twice; both runs of each). On the main before #435 (footnote 96) #439 missed Medium at the hill eye (988 / 990); with the far terrain's x3 quads under it, it holds Medium in both runs. High: main 1,030 / 1,032 at the ground eye and 989 / 986 at the hill eye, #439 977 / 981 and 931 / 928, neither holds High.

| Flight | HOLES (frames) | STALE kept frames | POPS swaps | POPS px p50 / p99 / max | SWAP LAG p50 / p90 / p99 / max ms |
|---|---|---|---|---|---|
| low, main | 0 of 1,195; 0 of 1,160 | 2; 1 | 262; 236 | 1,643 / 38,309 / 43,042; 2,205 / 40,336 / 60,236 | 100 / 151 / 251 / 251; 86 / 138 / 207 / 241 |
| low, #439 | 0 of 1,196; 0 of 1,195 | 2; 2 | 253; 257 | 1,583 / 38,681 / 44,992; 1,711 / 35,559 / 47,303 | 100 / 167 / 251 / 251; 100 / 151 / 251 / 251 |
| toward a mountain, main | 0 of 1,797; 0 of 1,786 | 0; 0 | 228; 226 | 2,303 / 21,201 / 34,746; 2,828 / 27,991 / 39,612 | 83 / 117 / 150 / 200; 84 / 118 / 151 / 202 |
| toward a mountain, #439 | 0 of 1,788; 0 of 1,797 | 0; 0 | 227; 231 | 2,793 / 21,228 / 37,017; 2,289 / 21,281 / 34,719 | 84 / 117 / 151 / 218; 83 / 100 / 150 / 200 |

The trees cost 5.3% at the ground eye and 7.7% at the hill eye: level 3 now draws each tree as a silhouette of 110 triangles where two boxes had 24 (247 level-3 trees in view at the ground eye, about 27,200 triangles against 5,900), and six draws where there were two. The hill eye keeps 2 to 5% above the gate. What it buys: a tree's top, outline and shade no longer change at the ring edges (the forest's own pixels drawn by one side only: 160 m 18.6% to 9.1%, 288 m 10.1% to 2 pixels, 512 m 66.1% to 0.3%; section 9.7). The flight eye (far terrain only, no trees) moves by its own run-to-run spread (main 4,716 against 4,269).

⁹⁸ **A hole needs the finished frame to show it inside land (block 3.0a; what issue #384 decided), 2026-11-26.** ⁸⁰ counts a pixel "only when it, and the pixels on all four sides of it, showed land: in the frame before, for the real-time pass, and in the finished frame, for the kept frames", and #384 then confirmed each real-time candidate against the finished frame -- at the pixel alone. So a candidate on the finished frame's own silhouette edge counted as a hole, though #384's goal is that a silhouette change never does: a hole is geometry missing. The lead's quiet M3 runs of PR #441 (low flight, 1920×1080) found one: frame 326, t 5.48 s, pixel (211, 358), in one run of two. Reproduced without a flight -- the game's renderer at that eye, cleared to magenta, in the states the live pass can be in, and a CPU ray caster over the same triangles that agrees pixel for pixel. 0.2 s after the eye crossed x = 128 the voxel box had gained the strip x 1,152..1,280, whose level-3 nodes were not drawn yet, so the far terrain still stood in for it (`NodeStreaming::far_hole`). Through the stand-in the pixel looks at a sliver of sky a fifth of a pixel wide between two ridges -- a wall of a far patch of 16-block quads 1,216 blocks out, and another ridge's wall 1,698 blocks out -- which slides across it as the eye moves: land at 5.47 s, sky at 5.48 and 5.49 s, land at 5.50 s. The finished frame draws that strip with the level-3 cells, whose skyline covers (211, 358) with sky directly above it; the flight's own log has that pixel above, (211, 357), as a candidate the finished frame rejected. Nothing was missing: the frame drew the same ground at another level of detail, which is a pop. The same sliver is a candidate on `main` in both of that night's runs (frame 327, t 5.47 s, at (211, 356), rejected), and `main`'s finished frame at t 5.48 s (`--screenshot`) has the same pixels there, (211, 358) land under sky: a `main` frame at t 5.48 s would have counted it too. It is not #441's; only the frame times decided. Now a candidate is a hole only where the finished frame shows it inside land, by the one function that judges the candidates and the stale pixels too (`flight::inside_land`); under that rule that run's one hole frame is none (its candidate's upper neighbour is the rejected (211, 357)). What it gives up: a single missing pixel on the finished frame's skyline no longer counts. A missing node, or a crack in a face, has pixels inside land and still does.

⁹⁹ **#441's quiet A/B, and its flights under #443's hole rule** (gate: main `ca3f5bc` against #441 `e89e5c9`, 02:19-02:52 on 2026-11-26, alternating with #442's tiles and the two PRs merged locally; flights: main `9eba810` against #441 with that main merged in (`2a2cd7c`), 03:00-03:12, both with #443's rule; every binary built in release that night and checked distinct; both runs of each).

| Flight | HOLES (frames) | STALE kept frames | POPS swaps | POPS px p50 / p99 / max | SWAP LAG p50 / p90 / p99 / max ms |
|---|---|---|---|---|---|
| low, main | 0 of 1,189; **2 of 1,189** | 2; 2 | 254; 248 | 2,059 / 34,660 / 39,423; 1,811 / 35,971 / 40,974 | 101 / 151 / 235 / 235; 100 / 150 / 251 / 251 |
| low, #441 | **1 of 1,183**; 0 of 1,185 | 2; 4 | 294; 298 | 1,397 / 35,698 / 43,859; 1,326 / 33,003 / 42,472 | 101 / 184 / 268 / 285 (both) |
| toward a mountain, main | 0 of 1,789; 0 of 1,788 | 0; 0 | 229; 231 | 2,255 / 21,870 / 26,133; 2,787 / 19,770 / 35,886 | 83 / 117 / 133 / 184; 83 / 100 / 134 / 200 |
| toward a mountain, #441 | 0 of 1,780; 0 of 1,780 | 0; 0 | 267; 264 | 2,170 / 23,696 / 37,134; 1,957 / 18,583 / 31,345 | 84 / 117 / 150 / 234; 84 / 101 / 151 / 218 |

The pits cost 2.8% at the ground eye and 1.6% at the hill eye (4% more voxel triangles, §9.9). The holes are one pixel each and belong to the hand-over between the far terrain and a strip of level-3 nodes the voxels' box has just gained: main's at t 2.97 s, #441's at t 5.49 s on the far-left skyline -- the sliver PR #443's hunt traced to two far-terrain ridges 0.2 px apart, which main shows as a candidate at the same place; at this pose the finished frame has it inside land, so #443's rule still counts it. Drawing that strip's stand-in at level 3's own quads is the follow-up. The swap lag's tail grows (p99 268 against 235-251 ms) with the nodes' build cost (1.05-1.22x, §9.9); STALE stays within 2 to 4 kept frames.

¹⁰⁰ **#442's quiet A/B on the main #441 made** (main `2715b30`, #442 `458a2be` with that main merged in, both built in release at 03:4x on 2026-11-26 and checked distinct; 5 quiet minutes, then gate A, B, A, B, then each flight A, B twice; both runs of each; the flights count holes by #443's rule).

| Flight | HOLES (frames) | STALE kept frames | POPS swaps | POPS px p50 / p99 / max | SWAP LAG p50 / p90 / p99 / max ms |
|---|---|---|---|---|---|
| low, main | **3 of 1,182**; 0 of 1,180 | 4; 2 | 294; 294 | 1,490 / 35,122 / 45,275; 1,274 / 38,944 / 47,892 | 85 / 186 / 254 / 288; 102 / 186 / 254 / 339 |
| low, #442 | **1 of 1,180; 1 of 1,183** | 3; 3 | 297; 287 | 1,297 / 33,832 / 44,002; 1,261 / 36,672 / 40,923 | 102 / 169 / 254 / 271; 101 / 169 / 254 / 287 |
| toward a mountain, main | 0 of 1,779; 0 of 1,779 | 0; 0 | 269; 272 | 1,907 / 18,150 / 26,400; 1,704 / 20,300 / 39,941 | 84 / 101 / 152 / 219; 84 / 118 / 152 / 219 |
| toward a mountain, #442 | 0 of 1,782; 0 of 1,780 | 0; 0 | 270; 271 | 1,713 / 19,702 / 28,263; 2,013 / 20,328 / 26,081 | 84 / 101 / 152 / 236; 84 / 101 / 169 / 236 |

The tiles give the hill eye 6.7% (1,094 against 1,024 / 1,026 FPS) at the same quad size: main had 2.5% left above the gate after #441's pits, #442 leaves 9.4%. The low flight's holes are the far terrain's hand-over class on both sides (main 3 and 0, #442 1 and 1, one pixel or two for a few frames where the voxels' strip hand-over or a late far split leaves a notch; PR #442's probe and #443's hunt traced two of them): the far selection's lag, issue #398, which closing would also let the quads come down to 2.7 (at 2.7 one such split lands on a pixel in every run, PR #442).

¹⁰¹ **#444's quiet A/B, and the first high and down flights on the M3** (main `5f5fea7`, #444 `4831a0f`, and the two merged locally with #445 as a third build; built in release that afternoon and checked distinct; the other Claude sessions on this Mac held still for the hour, as CLAUDE.md asks; 5 quiet minutes, gate A, B, C twice, then each flight A, B, C twice, then on #444 the low flight at `--far-quad-scale 3` and the high (`--eye 8,400,8 --look 1,-0.35,0.3 --seconds 20`) and down (`--eye 8,450,8 --look 0.4,-0.8,0.2 --seconds 15`) flights on main and #444, twice each). Main's binary prints #443's HOLES and STALE; #444's adds FLICKER (land drawn before, missing now, inside land in the finished frame -- the owner's rule) and FIRST LOAD.

| Flight | HOLES (frames) | FLICKER (frames) | FIRST LOAD / STALE kept frames | POPS swaps | POPS px p50 / p99 / max | work p99 ms |
|---|---|---|---|---|---|---|
| low, main | 0 of 1,185; 1 of 1,183 | -- | STALE 3; 4 | 292; 290 | 1,323 / 32,831 / 42,057; 1,570 / 38,413 / 41,931 | 3.1; 3.0 |
| low, #444 (x2.7) | 1 of 1,182; 0 of 1,184 | **1; 0** | 2; 2 | 295; 285 | 1,370 / 37,098 / 43,225; 1,412 / 32,816 / 40,649 | 3.1; 2.9 |
| low, #444 at x3 | 0 of 1,184; 0 of 1,183 | **0; 0** | 2; 2 | 294; 297 | 1,344 / 33,051 / 41,672; 1,161 / 40,371 / 45,351 | 3.0; 3.1 |
| toward a mountain, main | 0 of 1,783; 0 of 1,779 | -- | STALE 0; 0 | 272; 271 | 1,694 / 23,128 / 27,832; 1,945 / 19,887 / 34,940 | 2.0; 2.0 |
| toward a mountain, #444 | 0 of 1,781; 0 of 1,782 | 0; 0 | 0; 0 | 276; 268 | 1,654 / 18,239 / 27,858; 1,593 / 22,425 / 29,376 | 1.9; 1.9 |
| high, main | 0 of 1,193; 0 of 1,191 | -- | STALE 0; 0 | 94; 92 | 14 / 7,738 / 8,267; 25 / 8,628 / 11,395 | 2.5; 2.5 |
| high, #444 | 0 of 1,192; 0 of 1,193 | 0; 0 | 0; 0 | 93; 93 | 0 / 7,507 / 8,200; 0 / 10,471 / 10,475 | 2.5; 2.5 |
| down, main | 0 of 890; 0 of 894 | -- | STALE 0; 0 | 106; 108 | 2,103 / 32,031 / 74,294; 1,199 / 33,110 / 79,395 | 3.6; 3.5 |
| down, #444 | 0 of 895; 0 of 893 | 0; 0 | 0; 0 | 105; 108 | 1,565 / 33,243 / 70,661; 1,651 / 32,719 / 79,833 | 3.5; 3.7 |

#444 brings the far quads back to x2.7 for 1.1% at the ground eye and 2.1% at the hill eye; the far selection no longer lags (its replay: 0 of 1,200 frames behind). The one flicker frame left at x2.7 on the low flight is the strip hand-over sliver (§9.10: a far ridge pair 0.2 px apart standing in for a voxels' strip until its nodes are drawn), which the follow-up branch `feat/strip-standin` closes; at x3 the low flight shows none. The high and down flights, gate item 0's other two, run clean on both sides -- their first record on this M3.

¹⁰² **#445 against the main it lands on (#444)**, from the window of footnote 101 (#445 merged locally onto #444's head as `64db509`; the deltas are against #444's rows there). Flights, both runs of each:

| Flight | HOLES | FLICKER | FIRST LOAD | POPS swaps | POPS px p50 / p99 / max | work p99 ms |
|---|---|---|---|---|---|---|
| low, #444 | 1 of 1,182; 0 of 1,184 | 1; 0 | 2; 2 | 295; 285 | 1,370 / 37,098 / 43,225; 1,412 / 32,816 / 40,649 | 3.1; 2.9 |
| low, #445 on #444 | 1 of 1,182; 1 of 1,184 | 1; 1 | 2; 3 | 295; 302 | 1,367 / 34,745 / 43,018; 1,174 / 36,087 / 51,279 | 3.2; 2.8 |
| toward a mountain, #444 | 0; 0 | 0; 0 | 0; 0 | 276; 268 | 1,654 / 18,239 / 27,858; 1,593 / 22,425 / 29,376 | 1.9; 1.9 |
| toward a mountain, #445 on #444 | 0 of 1,782; 0 of 1,769 | 0; 0 | 0; 0 | 273; 268 | 1,680 / 19,498 / 24,778; 1,815 / 25,875 / 50,439 | 2.0; 2.1 |

The true level-0 shade costs 2.4% at the ground eye and 2.5% at the hill eye: the AO now differs along chunk and node borders, so the greedy mesher merges fewer quads (3.1% more triangles, 6.8% at level 3, PR #445's census). The low flight's one flicker frame a run is the strip hand-over sliver of footnote 101 (the follow-up branch `feat/strip-standin` closes it), not a new class; FIRST LOAD and work p99 move within the runs' spread.

¹⁰³ **#446's quiet A/B, from the A/B/C with #447** (main `13b2138`, #446 `49dad53`, #447 `5aa559c`, built in release on 2026-11-26 at 22:5x and checked distinct; a first attempt at 23:07 overlapped another session's CPU job and was thrown away; this one ran 01:10-01:40 with every session on the Mac holding still). The arena sized from the selection costs nothing measurable (ground and hill within the runs' spread) and holds 13 MB more at the default setting; `ARENA OVERFLOWS: 0` on both flights in both runs. Low flight: main FLICKER 0 and 1 (the strip sliver of footnote 101), #446 0 and 0; toward a mountain 0 everywhere.

¹⁰⁴ **#447 from the A/B/C of footnote 103** (main `13b2138`). Nothing waits at the gate eyes, so the stand-in costs nothing there (ground and hill within the runs' spread). Low flight at the default x2.7: FLICKER **0 and 0** (main 0 and 1: the strip hand-over sliver the stand-in closes), FIRST LOAD 3 and 3, POPS p99 39,297 and 38,550; at `--far-quad-scale 3` FLICKER 1 and 0 (the run with the 1 also shows a hitch: POPS max 142,999, work p99 4.3 ms). Toward a mountain 0 everywhere.

¹⁰⁵ **Main `a2dc3b6` at the gate's three eyes, its flights, and #397's seal check** (main = #446 and #447 merged; every run kept as it came out; 2026-11-27: gate, low and toward-a-mountain flights 03:49-04:20, two runs of each, in the A/B window for #449, whose rows are not recorded here (that PR is being reworked); down and low flights 04:46-04:48, runs 1 and 2; down flights 05:29-05:31, runs 3 and 4). AC power and 100% charged at the start and the end of every window; `pmset -g therm` reports no thermal or performance level on Apple Silicon, so none is recorded; the owner was idle for over five hours; no agents ran during the measurements (one was paused at 03:36, the Mac was quiet from 03:49 for the first window and from 05:23 for the last), and the scripts checked AC power and the owner's idle time before every run. The deltas in the table are against footnote 103's main row (`13b2138`); against footnote 104's #447 rows (`5aa559c`, the same stand-in) they are ground 1,104 against 1,110, hill 1,068 against 1,068, flight 4,296 against 4,192 (means of the two runs). Gate flights, in the order the runs were made (the low flight's runs 1 and 2 are the first window's, 3 and 4 the second's; the down flight's runs 3 and 4 are the third's):

| Flight | HOLES (frames) | FLICKER (frames) | FIRST LOAD (kept frames) | work p99 / p99.9 / max ms | ARENA OVERFLOWS |
|---|---|---|---|---|---|
| low, 4 runs | 0 of 1,173; 0 of 1,171; 0 of 1,169; 0 of 1,173 | 0; 0; 0; 0 | 3; 3; 3; 3 | 3.6 / 5.8 / 13.0; 3.8 / 5.6 / 7.8; 3.7 / 5.6 / 10.5; 3.2 / 6.8 / 13.6 | 0; 0; 0; 0 |
| toward a mountain, 2 runs | 0 of 1,769; 0 of 1,768 | 0; 0 | 0; 0 | 2.2 / 4.4 / 6.4; 2.1 / 4.3 / 5.6 | 0; 0 |
| down, 4 runs | 0 of 892; 0 of 890; 0 of 884; 0 of 890 | 0; 0; 0; 0 | 0; 0; 0; 0 | 3.9 / 7.1 / 8.6; 3.6 / 5.3 / 5.6; 3.9 / 6.5 / 6.7; 3.9 / 5.9 / 14.3 | 0; 0; 0; 0 |
| down, the seal set back to 5e-5, 4 runs | **1 of 889**; 0 of 888; 0 of 885; 0 of 889 | **1**; 0; 0; 0 | 0; 0; 0; 0 | 3.6 / 6.2 / 7.7; 3.6 / 5.5 / 5.9; 3.8 / 6.0 / 7.0; 3.7 / 5.8 / 6.4 | 0; 0; 0; 0 |

The low flight shows what footnote 104 predicted: the strip stand-in holds, FLICKER 0 in all four runs (main before #447: 0 and 1), and the 3 FIRST LOAD kept frames are the same ones as there. The arena never overflows, and the work p99 sits at 3.2 to 3.9 ms on the low and down flights. **#397, the seal check:** the gate's down flight (`--eye 8,450,8 --look 0.4,-0.8,0.2 --seconds 15`) on main, where `face.wgsl`'s `CRACK_SEAL` is 0.00006 since #421, showed a hole in 0 of 4 runs. With the seal set back to 0.00005, the value before #421 and the only difference between the two binaries, 1 of 4 runs showed a hole: one frame in run 1 (one pixel, which is also that run's one FLICKER frame). So the old seal is caught rarely, not reliably: the gate's down flight is a check that can notice it, one run in four here, not a test that fails whenever the old value comes back.

¹⁰⁶ **#388's rows for the M3: `--bench walk --window`, main `a2dc3b6`, 60 s from process start, three suspects on and off, 3 runs each** (2026-11-27, 04:49-05:04 for the first five configurations, round-robin with a fresh world per run, and 05:23-05:28 for the two Fifo ones; `--world` on a scratch directory every run, so no save or settings file was touched). Conditions as in footnote 105: AC power, 100% and charged; no thermal or performance level reported (Apple Silicon); the owner idle for over five hours; no agents running (quiet from 03:49 and from 05:23). Fullscreen came out at 2940x1846 (the display's scaled mode), windowed at 2560x1500; every run is a 60 Hz panel. The measuring window presents Immediate unless `--present fifo` is given (Metal offers Fifo and Immediate, no Mailbox), so (a)'s rows and both "Immediate" rows run Immediate, and the fullscreen default start (`fs`) equals `fs-immediate`. Suspect (b) is therefore Fifo against Immediate, not Mailbox against Fifo. `--rebuild-at` cannot be combined with fullscreen, so (c) is windowed only; its rebuild is a window resize two pixels shorter, at 30 s. The columns give each run in order; "over 33.3 ms" and "over 25.0 ms" are the whole run's counts, with the count after the first 10 s in brackets. `over 16.7 ms` is left out: under Fifo it counts every second frame (about 1,700 of 3,500) and says nothing.

| Suspect | Configuration | Runs | Size and mode | max ms | p99.9 ms | over 33.3 ms (after 10 s) | over 25.0 ms (after 10 s) | Power / thermal |
|---|---|---|---|---|---|---|---|---|
| (a) tune child **on** | `fs`: default start | 3 | 2940x1846 fullscreen, Immediate | 69.1 / 66.0 / 116.3 | 3.0 / 13.4 / 3.4 | 3 / 4 / 2 (0 / 0 / 0) | 3 / 5 / 5 (0 / 0 / 0) | AC 100% / no level reported |
| (a) tune child **off** | `fs-notune`: `--no-tune` | 3 | 2940x1846 fullscreen, Immediate | 92.2 / 40.4 / 47.3 | 3.7 / 14.2 / 4.5 | 4 / 2 / 1 (0 / 0 / 0) | 7 / 5 / 3 (0 / 0 / 0) | AC 100% / no level reported |
| (b) **Fifo** | `fs-fifo`: `--present fifo` | 3 | 2940x1846 fullscreen, Fifo | 48.8 / 48.7 / 47.4 | 31.3 / 31.8 / 28.0 | 2 / 2 / 1 (0 / 0 / 0) | 6 / 8 / 5 (0 / 0 / 0) | AC 100% / no level reported |
| (b) **Immediate** | `fs` and `fs-immediate`, both Immediate (the two are one configuration) | 6 | 2940x1846 fullscreen, Immediate | 69.1 / 66.0 / 116.3 / 88.9 / 51.3 / 99.5 | 3.0 / 13.4 / 3.4 / 3.6 / 4.1 / 3.8 | 3 / 4 / 2 / 1 / 2 / 1 (0 in all six) | 3 / 5 / 5 / 1 / 5 / 3 (0 in all six) | AC 100% / no level reported |
| (c) rebuild **at 30 s** | `win-rebuild`: `--rebuild-at 30` | 3 | 2560x1500 windowed, 2560x1498 after the rebuild, Immediate | 464.0 / 72.4 / 99.6 | 13.8 / 6.6 / 15.7 | 3 / 3 / 2 (2 / 2 / 1) | 6 / 7 / 5 (4 / 4 / 2) | AC 100% / no level reported |
| (c) **no** rebuild | `win` | 3 | 2560x1500 windowed, Immediate | 67.3 / 33.2 / 66.6 | 8.7 / 13.2 / 15.6 | 3 / 0 / 3 (1 / 0 / 1) | 5 / 3 / 5 (1 / 1 / 1) | AC 100% / no level reported |
| extra: windowed Fifo | `win-fifo`: `--present fifo` | 3 | 2560x1500 windowed, Fifo | 50.1 / 29.4 / 33.5 | 18.9 / 18.8 / 18.5 | 3 / 0 / 2 (1 / 0 / 1) | 4 / 2 / 3 (2 / 0 / 1) | AC 100% / no level reported |

**Verdicts**, by #388's rule on the whole-run `over 33.3 ms` count (spread = max − min within a configuration; confirmed if the medians differ by more than the larger spread):

| Suspect | on / first configuration: runs, median, spread | off / second: runs, median, spread | difference of medians | larger spread | Verdict |
|---|---|---|---|---|---|
| (a) tune child | 3, 4, 2: median 3, spread 2 | 4, 2, 1: median 2, spread 3 | 1 | 3 | **refuted** |
| (b) Fifo against Immediate (six Immediate runs) | 2, 2, 1: median 2, spread 1 | 3, 4, 2, 1, 2, 1: median 2, spread 3 | 0 | 3 | **refuted** |
| (b) the same against `fs-immediate` alone | 2, 2, 1: median 2, spread 1 | 1, 2, 1: median 1, spread 1 | 1 | 1 | **refuted** (1 is not more than 1) |
| (c) rebuild at 30 s | 3, 3, 2: median 3, spread 1 | 3, 0, 3: median 3, spread 3 | 0 | 3 | **refuted** |

Three runs a configuration is a weak test, so these are pointers for follow-up issues, not proofs; the noise floor shows in the table itself: `fs` and `fs-immediate` are one configuration and their medians differ by 2 (3 against 1) with spreads of 2 and 1. A Fifo row also measures something else than an Immediate row (the display gates the loop, so a gap of two intervals is a missed refresh, where under Immediate it is the loop's own hitch). What the runs show, plainly:

- Every run but two has 1 to 4 gaps over 33.3 ms inside its first 10 s, the worst of them up to 116.3 ms (`fs`, run 3); the two exceptions, `win` run 2 and `win-fifo` run 2, have none over 33.3 ms (their worst gaps are 33.2 and 29.4 ms) and 2 over 25.0 ms in the first 10 s. In the fullscreen runs the worst gaps cluster at 0.7 to 4.0 s, with the first present 0.7 to 2.9 s after the process starts.
- Fullscreen after 10 s is clean: 0 gaps over 25.0 ms in all 12 fullscreen runs (all Fifo ones, so no missed refresh, with p99.9 at 17.0 to 17.6 ms, the refresh interval, and max 17.2 to 23.0 ms), and 0 over 33.3 ms in all the Immediate ones (max 4.7 to 20.2 ms).
- Windowed after 10 s shows occasional gaps of 25 to 60 ms: 1 over 25.0 ms in each of the three `win` runs (47.1, 33.2 and 60.6 ms; 2 of 3 over 33.3), and 2, 0 and 1 in `win-fifo` (50.1 ms at most).
- The rebuild frame itself costs 72.4, 464.0 and 99.6 ms in the three runs (the pipeline rebuild logged 15, 451 and 10 ms), so a resize is a confirmed cost of its own; by the rule it is not a cause of random stutter, since the whole-run count does not move.

¹⁰⁷ **#452 from the evening window of 2026-11-27** (20:25-22:19, quiet from 20:25; six binaries alternating: main `401aaad`, #451, #452, #453, #449 with trees on and off; every run kept as it came out; scripts in the lead's scratch: `night2.sh`, `bench_ab.sh`). The gate is within the runs' spread at all three eyes (the flight eye's -1.4% is inside the 4,082-4,309 spread of binaries that do not touch the far terrain). Flights, #452: low HOLES 0 and 0, FLICKER 0 and 0, FIRST LOAD 3 and 3; toward a mountain 0 and 0; down 0 and 0; work p99 3.4-3.9 ms, max 9.5 ms or less; swap lag p99 as main's. Main in the same window: low 0 and 0, toward a mountain 0 and 0, down 0 and **1** (one FLICKER frame of 1 px under a late swap, run 2 -- main's down flight is not always 0, cf. footnote 105). Geometry and meshing (the PR's census, radius 64): triangles +0.5% to +0.7% at the ground and hill eyes and the owner's spot, single-thread meshing time +6% to +11% (background work, not frame time).

¹⁰⁸ **#453 from the window of 2026-11-28, 00:50-01:40** (three binaries alternating: main `f9a83f1`, #451 `dc3baae`, #453 `bbf2314`; gate twice, low and toward-a-mountain flights four times, the down flight twice, every run kept as it came out). The gate is within the runs' spread. Flights, #453: HOLES 0 and FLICKER 0 in all ten (low 4, toward a mountain 4, down 2); FIRST LOAD 3 on every low flight, as main. **Frames over 16.7 ms** (the flight's `work`, which excludes the GPU): #453 1 in 10 runs (19.6 ms, low run 2); main 4 in 10 (19.6 and 20.4 ms toward a mountain, and **33.7 ms** on down run 1, over the gate's 33.3). In the evening window (footnote 107) the same count read #453 4 in 4 and main 0 in 6: the rare 20-34 ms frames are not #453's (its run-time change is one vertex field and the join's steps on corners in the box: +0.4 us per patch, at most 6 us a frame, in its PR) but come and go with the window, on main too -- an open finding of its own. The seam test: 0 of 208,896 side columns open at the tour's 12 stands, 1,080 and 1,846 rows (main 111 of 87,040 at five stands).

¹⁰⁹ **#451 from the window of footnote 108** (round 2, `dc3baae`). The gate is within the runs' spread (hill -0.7%). Flights, #451: HOLES 0 and FLICKER 0 in all ten (low 4, toward a mountain 4, down 2). Swap lag p99: low 204-206 ms (main 274-292), down 371-372 (main 694), toward a mountain 204-205 (main 170-171, **+20%**); work p99 toward a mountain 3.0-3.4 ms (main 2.0-2.1). Frames over 16.7 ms: 2 in 10 runs (23.2 and 17.6 ms toward a mountain; main 4 in 10, footnote 108). `--bench 64` at the tour's peak eye (-960.5, 243.62, -3335.5): 1,148 / 1,143 FPS against main's 1,194 / 1,206 (**-4.6%**): the slope under the peak is now drawn at level 0 instead of morphed level 1 (reachable triangles +14% there, the PR's census) -- the fix's own cost; at the foot of the face 3,278 / 3,432 against 3,412 / 3,414 (within spread). Round 1 (`a05eb36`, evening window of footnote 107) showed FLICKER 2 in one of two low flights and swap lag +47% toward a mountain: the added near-field nodes queued behind air and rock; round 2 skips the morph where the ground does not reach (the mesh byte for byte the same), asks the pool first for what a swap waits for, and searches visibility 24% faster.

¹¹⁰ **#458 (#454) from the window of 2026-11-30, 03:58-04:28** (quiet from 03:58; main `933c3fa` and #458 `889546d` alternating; the gate's four flights three times each, then the gate twice; every run kept as it came out; scripts in the lead's scratch: `night6.sh`, `bench_454.sh`). The gate is within the runs' spread at all three eyes. **Work per frame in the flights** (the flight's `work`, which excludes the GPU), #458 against main: p99 1.9-2.3 ms against 3.3-4.9, p99.9 2.3-4.5 ms against 6.0-9.7, max 2.8-11.8 ms against 7.1-14.8; frames over 16.7 ms 0 in 12 runs each. **Holes:** #458 FLICKER 0 in 10 of 12 (high, down and toward a mountain 0 in all nine; low 0, 2, 2), main 0 in 12; HOLES equal to FLICKER in every run; FIRST LOAD 3 on every low flight (main 3-4), 0 elsewhere; pop silhouette p99 0 px in all 24 (max 5 on low, both). The low flight's 2 frames are one pixel, (530, 369) at t 11.15-11.16 s, and #458 did not cause them. At the voxel box's move at t 10.91 s, §9.11's level-3 stand-in takes the strip from the far terrain, whose ridge stands higher there, and draws no trees, so that pixel is nothing until the strip's level-3 node lands with a tree on it. Main shows the same pixel as nothing for 13 frames (t 10.91-11.12 s, the tree at 11.14 s; crops of main, three runs), but its counter does not confirm those frames. #458 lands the tree two frames later (11.18 s), when the land round the pixel is drawn, and its finished frame confirms them. The fix belongs to the stand-in (#459). **Swap lag p99** +17% to +28% (low 251-268 ms against 205-220, high 801-817 against 610-641, down 450-483 against 372-373, toward a mountain 235-253 against 204-205): the cost of spreading the main thread's uploads and answers over frames and of waiting for replacements. **The first window** (2026-11-30, 01:25-01:54, #458 at `4888dc5`, `night5.sh`) gave the same work numbers and gate (ground 1,097 / 1,099, hill 1,071 / 1,070, main 1,099 / 1,099 and 1,072 / 1,073). But its down flight showed FLICKER 1, 6 and 5 frames (main 0): drawn underground nodes were kept behind a crack in a level-1 pit floor that main draws too (#460, §9.13). `889546d` keeps drawn land only where the search cannot be sure it is hidden, and the down flight reads 0 in three of three. **Slow machine** (the PR's ignored test: 1 mesh and 1 far worker, every job x10), worst FLICKER: low 14 px (all under a late swap: the coarser levels' lower skyline), down 1 px, high 0, toward a mountain 0. Before the drawn-stays rules, the low flight there was 931,256 px.

¹¹¹ **#460 from the window of 2026-11-30 to 12-01, 22:21-23:24.** Quiet from 22:21. Four binaries ran in turn: main `f04cf85` (a build of `889546d`, the same tree), #459 `7e7c91d`, #460 `0b4027b` and #449 `8ea3cd5`. The gate's four flights ran three times each, then the gate twice, and every run is kept as it came out. Scripts are in the lead's scratch: `night7.sh` and `bench_454.sh`.

- **The gate:** #460 is within the runs' spread at all three eyes.
- **Work per frame in the flights:** #460 equals main. p99 is 1.7-2.2 ms against main's 1.6-2.1, max 2.7-6.2 ms against 2.4-5.1, and no frame is over 16.7 ms in either.
- **Holes:** #460 reads FLICKER 0 on high, down and toward a mountain in all nine runs, as main does. On the low flight it reads 1, 1, 1, as main does. That is the stand-in's tree pixel (530, 369), fixed by #459, not by this PR.
- **The cost of the slab metric** is a floor, three maxes and a shift per vertex, and it measures as nothing.
- **#459 in the same window:** the low flight reads 0, 0, 0. But high and down show single holes main does not show: high 0, 1, 1 and down 1, 0, 0, at (704, 716) t 5.55 s, (748, 981) t 18.98 s and (1134, 967) t 0.90 s. Main's high and down read 0 in 12 quiet runs. That hand-over is being fixed in #463 before its rows are recorded.

¹¹² **#459 from the window of footnote 111**, the same runs. **The gate:** #459 is within the runs' spread at all three eyes. **Work per frame in the flights:** equal to main's, p99 1.7-2.0 ms against 1.6-2.1.

**Holes:**

- **Low** reads 0, 0, 0 against main's 1, 1, 1. That is the stand-in's tree pixel (530, 369), which this PR fixes.
- **High and down** read 0, 1, 1 and 1, 0, 0, against main's 0 in nine. These three single pixels are not #459's. A deterministic sweep settles the selection before each crossing and draws it from the flights' eyes at 0.02 ms steps. Main's code draws the same pixels at the same eyes:
  - (704, 716) at t 5.5542-5.5543 s, on level 3 (3, [5, 0, 0]);
  - (1134, 967) at t 0.9039 s, on (3, [0, 0, 0]);
  - (748, 981) at t 18.9820 s, on level 2 (2, [10, 0, 2]).

They are hairline cracks where a riser seen almost edge-on meets a step. The crack seal moves their T-junctions' corners by about 0.002 px, below the rasterizer's 1/256-px grid (issue #469). A flight counts one only between a chunk crossing and the swap, a window about 0.06 ms wide, so which runs hit it is chance: 3 of 12 against 0 of 12, Fisher p ≈ 0.11.

**The slow machine** (x10) passes, with no hole at the tree pixel. At x25 that pixel opens again, but not through the stand-in. The next strip's patches are not generated yet, so the far terrain draws that strip itself, with its mean tops and no trees. That is §9.13's late-detail class, which the owner's top-rule decision covers.

¹¹³ **#449 from the window of 2026-12-01, 03:52-04:38.** Quiet from 03:52, AC power, no agents running. Three binaries ran in turn: main `fc3d8ba`, #470 `c5c5658` and #449 `f89d597`. The gate's four flights ran three times each, then the gate twice; every run is kept as it came out (`night7.sh`).

- **The gate:** the far trees cost 3.4% at the ground eye and 3.6% at the hill eye; the flight eye is unchanged. At the hill eye the gate is still met, with about 3% to spare. The earlier window (footnote 111, `8ea3cd5` against #459) gave the same, 3.8%. Variant A (2.5 px) cost 5.6% there (run-1130b).
- **Holes:** FLICKER is 0 in all twelve flights. Main has one frame of 1 px on one down flight, #469's class.
- **Work per frame in the flights:** p99 1.6-2.2 ms, equal to main's.
- **Linux** (GTX 1060, throttling, not a quiet machine): ground and hill are about 5% below #459, and the flight eye is equal.
¹¹⁴ **#470 from the window of 2026-12-01, 03:52-04:38**, the same runs as #449's (main `fc3d8ba`, #470 `c5c5658`, #449 `f89d597` in turn). These are the default path's numbers, with the slide off as shipped.

- **The gate:** within the runs' spread at all three eyes.
- **Holes:** FLICKER is 0 in all twelve flights.
- **Work per frame in the flights:** p99 1.7-2.2 ms, equal to main's.
- **With the slide on** (`--swap-fade-ms 125`), the pop measure's worst frame changes 3,267 pixels against 7,230 with it off (2.2x, short of #380's 4x). Its cost per frame (`fade_cost_report`) has not been measured in a quiet window. Turning it on is the owner's call.
¹¹⁵ **The Linux laptop changed on 2026-12-02: compare its rows across that date with care.** Three things changed that day:

- the CPU's thermal paste was replaced;
- the worn battery was removed. It had switched between charging and discharging about every 28 s and reported AC offline each time, which set GNOME's power-saver hold (energy preference `power`) and an NVIDIA slowdown;
- GNOME's power saver on low battery was turned off.

The same pinned binaries (`34343a1`) ran through the same thermal script at three points:

| | 2026-11-10, old paste | 2026-12-02 03:05, new paste, battery in | 2026-12-02 12:56, new paste, no battery |
|---|---|---|---|
| CPU phase (three CPU-bound tests, about 40 s): package mean / max, CPU clock | 89.9 / 95 °C, 2,689 MHz | 67.4 / 95 °C, 2,916 MHz | 64.5 / 95 °C, 3,470 MHz |
| `--bench gate`: package mean / max | 91.5 / 97 °C | 68.1 / 85 °C | 73.5 / 89 °C |
| `--bench gate`: ground / hill / flight | 1,446 / 1,580 / 2,376 FPS | 1,277 / 1,591 / 2,410 FPS | 1,460 / 1,571 / 2,430 FPS |
| the sustained flight: work p99 / p99.9 | 2.5 / 4.8 ms | 2.3 / 4.9 ms | 1.9 / 3.5 ms |

The paste took about 22 °C off the package under load. Without the battery and its power-saver hold, the CPU phase ran at 3,470 MHz instead of 2,916; which of the two did that is not separated. Earlier Linux rows were measured with the old paste, and while the battery was failing, with a hold that came and went; neither is recorded per row.
¹¹⁶ **#471: #460's −23% at the gate's flight eye does not reproduce on the healthy laptop.** On 2026-12-01 (01:34-04:19, before footnote ¹¹⁵'s break), this laptop read 2,054 and 2,028 FPS at the flight eye for #460 `0b4027b`, against 2,649 and 2,666 for main `f04cf85`. The M3 and the RTX 4060 showed no difference (footnote ¹¹¹).

The re-run was on 2026-12-02, 22:21-23:22, on a quiet machine with no agents running:

- AC was online in all 3,166 one-second samples, and the power profile was balanced.
- The display was off; the gate renders offscreen.
- The same two pinned binaries as that night ran, plus main `518cfbd`.
- `--bench gate` ran in the order A B C C B A A B C C B A, settling to 55 °C before each run.
- Every run is kept (`ab471.sh` and `night-b.sh`, in the Linux session's scratch).

| Flight eye | Runs, in order | CPU/frame avg | GPU/frame avg |
|---|---|---|---|
| main `f04cf85` | 2,637 / 2,607 / 2,618 / 2,690 FPS | 0.159-0.170 ms | 0.314-0.315 ms |
| #460 `0b4027b` | 2,620 / 2,612 / 2,621 / 2,636 FPS | 0.152-0.173 ms | 0.314-0.315 ms |
| main `518cfbd` | 2,636 / 2,597 / 2,634 / 2,624 FPS | 0.157-0.160 ms | 0.316-0.318 ms |
| *2026-12-01, `f04cf85`* | *2,649 / 2,666 FPS* | *0.167 / 0.171 ms* | *0.315 / 0.315 ms* |
| *2026-12-01, `0b4027b`* | *2,054 / 2,028 FPS* | *0.288 / 0.299 ms* | *0.423 / 0.424 ms* |

- **#460 is within main's spread at all three eyes:** on the means, −0.6% at the flight eye, −0.4% at ground and −0.4% at hill. #471's experiment with swapped shaders is therefore not needed: there is no drop left to follow.
- **The drop of 2026-12-01 was the machine, not the engine or the driver.**
  - Both of that night's #460 runs were slower on the CPU *and* on the GPU side, drawing the same 49 far patches.
  - #460 changed no code that runs at this eye (#471's code reading), so it cannot have added CPU time there.
  - The same binary now reads the same CPU and GPU times as main.
  - The battery was failing that night. The first #460 run ended with AC reported offline and the GPU's `sw_thermal_slowdown` flag set; the second started with AC offline and the CPU at 883 MHz.
  - *The logs do not show why those two runs were hit and the others were not:* other runs also started with AC offline and were not slow.
- **Current main** reads about 6% lower at ground and hill than `f04cf85`: these are #449's far trees, the Linux line of footnote ¹¹³. Its flight eye is unchanged.

¹¹⁷ **#481 on the Windows laptop, 2026-12-08, 06:26-06:44 UTC.**

- **Conditions:** AC power at 100% charge, no agents running, no game window. Windows reports no thermal state.
- **Binaries:** `--bench gate` for main `45b50d0`, #481 `aa16beb` and #500 `e6ab1f7`, run in the order A B C C B A, with 90 s idle before the first run and 20 s between runs.
- **Run 2 is disturbed.** #481's second run (06:38-06:41) overlapped the session's own `gh` and `git` calls. It reads lower at the hill and flight eyes, with higher CPU/frame.
- **GPU/frame,** the steadiest figure, is within 2% of main at every eye:

  | eye | #481 | main |
  |---|---|---|
  | ground | 0.281 / 0.275 ms | 0.269 / 0.280 ms |
  | hill | 0.280 / 0.276 ms | 0.280 / 0.281 ms |
  | flight | 0.126 / 0.126 ms | 0.124 / 0.124 ms |

- **Verdict:** no regression at the gate eyes. The work this PR removes is on frames that draw nothing there, so no gain is expected at them.

¹¹⁸ **#500 on the Windows laptop, 2026-12-08.** The gate eyes come from footnote ¹¹⁷'s alternating session, 06:26-06:44 UTC.

- **GPU/frame against main:**

  | eye | #500 | main |
  |---|---|---|
  | ground | 0.289 / 0.277 ms | 0.269 / 0.280 ms |
  | hill | 0.277 / 0.280 ms | 0.280 / 0.281 ms |
  | flight | 0.124 / 0.124 ms | 0.124 / 0.124 ms |

- **Ground: possibly 1-3% more GPU time,** from the one `select` per vertex the mesh shader gains. That is inside main's own run-to-run spread of 4% here, and the hill and flight eyes show nothing.
- **Cold start (issue #491, decision 2), 06:45-06:50 UTC, AC power, no agents.**
  - Two runs of `--bench walk --world <fresh temp dir>`.
  - The `COLD START:` line read 8.99 and 9.09 s to the far terrain drawn to the horizon, and 12.85 and 12.98 s to everything loaded with the fog at rest.
  - So on main a fresh world shows the voxel box's hard edge against the sky for about 9 s on this machine. With this PR, that span is fogged instead.

¹¹⁹ **#388's rows for the Windows laptop: `--bench walk --window`, main `3185739`, 60 s from process start, 3 runs per configuration** (2026-12-08, 10:09-10:34 UTC).

- **How it was run.** Round-robin over the seven configurations, three rounds, each run in a fresh `--world` scratch directory, so no save or settings file was touched.
- **Conditions.**
  - AC power, 100% charged, at the start and at the end. Windows reports no thermal state.
  - No agents ran, and no other session ran anything on this machine. The release build finished 6 minutes before the first run.
  - The owner was not at the laptop.
- **Adapter and surface.** RTX 4060 Laptop GPU, Vulkan. The surface offers Fifo, FifoRelaxed, Mailbox and Immediate. The measuring window picks **Mailbox** unless `--present` is given. **The game itself does not:** with the frame cap at its default, `Vsync`, it presents **Fifo** (`present_mode_for`), so the Fifo rows are the surface a default start of the game plays on, and the `fs`/`win` rows are not.
- **Window sizes.**
  - Fullscreen came out at 2560x1440, 120 Hz.
  - Windowed is the game's default 800x600 here, 800x598 after the rebuild. This is not the M3's 2560x1500, so the windowed rows draw far fewer pixels than the fullscreen ones and are not comparable with the M3's windowed rows.

| Suspect | Configuration | Runs | Size and mode | max ms | p99.9 ms | over 33.3 ms (after 10 s) | over 25.0 ms (after 10 s) | frames |
|---|---|---|---|---|---|---|---|---|
| (a) tune child **on** | `fs`: `--fullscreen` (the measuring window's default, Mailbox) | 3 | 2560x1440 fullscreen, Mailbox | 25.2 / 29.1 / 23.3 | 18.6 / 18.8 / 19.3 | 0 / 0 / 0 (0 / 0 / 0) | 1 / 1 / 0 (0 / 0 / 0) | 14,035 / 13,996 / 14,053 |
| (a) tune child **off** | `fs-notune`: `--no-tune` | 3 | 2560x1440 fullscreen, Mailbox | 22.6 / 22.9 / 22.9 | 19.6 / 18.0 / 18.0 | 0 / 0 / 0 (0 / 0 / 0) | 0 / 0 / 0 (0 / 0 / 0) | 13,968 / 13,986 / 13,923 |
| (b) **Fifo** | `fs-fifo`: `--present fifo` | 3 | 2560x1440 fullscreen, Fifo | 29.0 / 28.1 / 27.4 | 23.5 / 23.3 / 25.5 | 0 / 0 / 0 (0 / 0 / 0) | 6 / 3 / 9 (3 / 3 / 7) | 7,025 / 7,014 / 7,028 |
| (b) Mailbox (the measuring window's default) | `fs`, as above | 3 | 2560x1440 fullscreen, Mailbox | as `fs` | as `fs` | 0 / 0 / 0 | 1 / 1 / 0 | as `fs` |
| (b) extra: **Immediate** | `fs-immediate`: `--present immediate` | 3 | 2560x1440 fullscreen, Immediate | 30.0 / 23.1 / 23.6 | 4.7 / 5.3 / 5.1 | 0 / 0 / 0 (0 / 0 / 0) | 2 / 0 / 0 (0 / 0 / 0) | 51,269 / 50,874 / 51,003 |
| (c) rebuild **at 30 s** | `win-rebuild`: `--rebuild-at 30` | 3 | 800x600 windowed, Mailbox | 68.6 / 40.3 / 52.0 | 17.0 / 16.7 / 15.8 | 2 / 1 / 2 (2 / 1 / 1) | 5 / 9 / 12 (3 / 3 / 2) | 70,391 / 73,953 / 75,055 |
| (c) **no** rebuild | `win` | 3 | 800x600 windowed, Mailbox | 41.9 / 27.0 / 30.5 | 16.2 / 16.5 / 16.1 | 2 / 0 / 0 (2 / 0 / 0) | 5 / 4 / 13 (3 / 2 / 2) | 70,372 / 74,020 / 73,001 |
| extra: windowed **Fifo** | `win-fifo`: `--present fifo` | 3 | 800x600 windowed, Fifo | 41.9 / 34.9 / 40.6 | 31.6 / 31.2 / 29.9 | 4 / 3 / 3 (2 / 2 / 1) | 44 / 38 / 32 (21 / 20 / 11) | 6,529 / 6,796 / 6,807 |

**Verdicts**, by #388's rule as in footnote ¹⁰⁶: the whole-run `over 33.3 ms` count; spread = max − min within a configuration; confirmed if the medians differ by more than the larger spread.

| Suspect | first configuration | second configuration | difference of medians | larger spread | Verdict |
|---|---|---|---|---|---|
| (a) tune child, on / off | 0, 0, 0: median 0, spread 0 | 0, 0, 0: median 0, spread 0 | 0 | 0 | **refuted** |
| (b) Fifo / Mailbox, fullscreen | 0, 0, 0: median 0, spread 0 | 0, 0, 0: median 0, spread 0 | 0 | 0 | **refuted** |
| (b) Fifo / Mailbox, windowed (`win-fifo` / `win`) | 4, 3, 3: median 3, spread 1 | 2, 0, 0: median 0, spread 2 | 3 | 2 | **confirmed** |
| (c) rebuild at 30 s / none | 2, 1, 2: median 2, spread 1 | 2, 0, 0: median 0, spread 2 | 2 | 2 | **refuted** (2 is not more than 2) |

**What the runs show:**

- **Fullscreen has no gap over 33.3 ms in any of its 12 runs**, from process start.
  - Under Mailbox and Immediate, nothing over 25.0 ms after 10 s.
  - The few gaps over 25 ms fall in the first 4.4 s: up to 30.0 ms. The first present comes 0.71-0.77 s after process start.
- **Fifo fullscreen** misses refreshes now and then: 3 to 7 gaps of 25-29 ms after 10 s, which is three 120 Hz intervals. It never misses four.
- **Windowed Fifo** is the one confirmed suspect.
  - p99 is 21.7-23.3 ms against the 8.3 ms refresh interval, with 11 to 21 gaps over 25 ms after 10 s.
  - Its acquire wait has a p99.9 of 26.7-28.9 ms, so the time goes to waiting for the surface (DWM composition of a windowed Fifo swapchain), not into the frame.
  - **This is the default game's surface in a window:** the frame cap defaults to `Vsync`, and under it the game presents Fifo. By decision 4, a confirmed suspect gets its own issue: #501.
- **Mailbox has the acquire wait in its tail.**
  - Fullscreen it runs at about 233 frames a second, where Immediate runs about 850. Its p99.9 of 18.0-19.6 ms is within 0.7 ms of its acquire wait's p99.9.
  - So the Mailbox fullscreen tail is the swapchain holding the loop for about two refresh intervals now and then, not the loop's own work. It stays under 25 ms after 10 s in all six Mailbox fullscreen runs.
- **The rebuild frame costs 68.6, 40.3 and 52.0 ms** (at 30.0-30.1 s), a confirmed cost per resize as on the M3. By the rule it is not a cause of random stutter.
- **Windowed Mailbox** shows 2 to 3 gaps over 25 ms after 10 s in each run, the worst 41.9 ms. That is like the M3's windowed rows, at a quarter of the pixels.

¹²⁰ **#501's levers on the Windows laptop: `--bench walk --window`, 60 s from process start, 3 runs per configuration, round-robin, a fresh `--world` per run** (2026-12-08). Conditions as in footnote ¹¹⁹: AC power at 100% at the start and end of both sets, no agents, the owner away. The second set overlapped a `gh` poll every 20 minutes (from 11:35), which retries GitHub's cancelled macOS jobs. The two commits were measured as built before they were rebased onto #502; the rebase changed only this file.

- **Set 1 (11:05-11:22, `0808696`).** Vulkan, 120 Hz, the default 800x600 window unless a size is given. It tests `--frame-latency 1` (wgpu's default is 2), `--present fiforelaxed`, and a 1920x1080 window.
- **Set 2 (11:30-11:47, `4c2a80d`).** Vulkan against DX12, chosen through `WGPU_BACKEND`.
  - On DX12 the surface offers Mailbox, Fifo and Immediate.
  - In each run the log names the backend it got (9 DX12, 6 Vulkan).

| Configuration | Set | p99 ms | max ms | over 33.3 ms (after 10 s) | over 25.0 ms (after 10 s) | acquire p99.9 ms | frames |
|---|---|---|---|---|---|---|---|
| windowed Fifo, Vulkan | 1 | 24.2 / 22.1 / 22.1 | 39.1 / 42.6 / 41.1 | 7 / 10 / 5 (6 / 4 / 2) | 48 / 44 / 39 (25 / 17 / 14) | 27.4 / 29.4 / 27.8 | 6,168 / 6,759 / 6,751 |
| windowed Fifo, latency 1 | 1 | 23.2 / 27.1 / 21.1 | 35.0 / 53.4 / 40.4 | 2 / 27 / 1 (0 / 26 / 0) | 38 / 88 / 20 (17 / 78 / 6) | 28.8 / 33.5 / 27.1 | 6,254 / 6,556 / 6,834 |
| windowed FifoRelaxed | 1 | 23.5 / 21.6 / 21.9 | 50.0 / 37.5 / 38.7 | 4 / 4 / 5 (2 / 2 / 1) | 42 / 32 / 38 (13 / 8 / 18) | 27.5 / 26.9 / 28.3 | 6,319 / 6,780 / 6,812 |
| 1920x1080 windowed Fifo | 1 | 22.0 / 22.1 / 21.9 | 39.8 / 43.2 / 44.2 | 12 / 4 / 6 (5 / 1 / 2) | 33 / 33 / 30 (15 / 13 / 12) | 30.7 / 26.3 / 28.0 | 6,697 / 6,753 / 6,772 |
| 1920x1080 windowed Mailbox | 1 | 8.3 / 8.3 / 8.2 | 47.9 / 39.5 / 37.7 | 3 / 1 / 2 (2 / 0 / 1) | 10 / 12 / 12 (3 / 6 / 2) | 16.7 / 15.5 / 15.4 | 60,870 / 60,710 / 61,809 |
| windowed Fifo, Vulkan | 2 | 22.7 / 24.3 / 25.5 | 45.1 / 39.1 / 42.0 | 7 / 6 / 5 (3 / 3 / 2) | 35 / 57 / 70 (18 / 26 / 33) | 30.0 / 30.0 / 29.9 | 6,679 / 6,139 / 6,089 |
| windowed Fifo, **DX12** | 2 | 17.7 / 19.6 / 18.6 | 35.8 / 35.1 / 52.9 | 1 / 2 / 4 (1 / 0 / 1) | 13 / 17 / 9 (5 / 5 / 5) | 18.2 / 20.5 / 21.6 | 7,027 / 6,968 / 6,972 |
| windowed Mailbox, DX12 | 2 | 9.0 / 9.1 / 9.2 | 34.3 / 32.1 / 30.9 | 1 / 0 / 0 (0 / 0 / 0) | 3 / 5 / 4 (1 / 1 / 1) | 9.9 / 9.8 / 9.6 | 46,954 / 43,703 / 43,832 |
| fullscreen Fifo, Vulkan | 2 | 16.0 / 16.6 / 16.6 | 26.5 / 34.1 / 25.0 | 0 / 1 / 0 (0 / 0 / 0) | 1 / 4 / 1 (1 / 3 / 0) | 20.9 / 21.6 / 21.2 | 7,026 / 7,015 / 6,993 |
| fullscreen Fifo, **DX12** | 2 | 21.0 / 19.9 / 19.7 | 32.7 / 29.5 / 30.1 | 0 / 0 / 0 (0 / 0 / 0) | 16 / 12 / 10 (15 / 12 / 10) | 11.1 / 11.1 / 12.4 | 7,090 / 7,100 / 7,097 |

**Verdicts**, by #388's rule: medians, compared against the larger spread.

| Lever, against windowed Fifo on Vulkan | Count | Medians | Larger spread | Verdict |
|---|---|---|---|---|
| frame latency 1 (set 1) | over 33.3 | 2 / 7 | 26 | not confirmed: run 2 is the worst of all |
| FifoRelaxed (set 1) | over 33.3 | 4 / 7 | 5 | not confirmed |
| a 1920x1080 window (set 1) | over 33.3 | 6 / 7 | 8 | not confirmed: 800x600 is not special |
| DX12, windowed (set 2) | over 33.3 | 2 / 6 | 3 | **confirmed better** |
| DX12, fullscreen (set 2, against fullscreen Vulkan) | over 25.0 | 12 / 1 | 6 | **confirmed worse** |

**What it means:**
- **No backend wins both modes.** DX12's windowed Fifo has about a third of Vulkan's gaps over 25 ms, but its fullscreen Fifo has 10-16 three-interval gaps where Vulkan has 1-4. The NVIDIA driver presents a windowed Vulkan swapchain through its own layer, and DX12 through the DXGI flip model. That is the likely reason, but it is not proven here.
- **Every Fifo gap is a whole number of refresh intervals:** 16.7, 25 and 33 ms at 120 Hz. Mailbox at the same size has a p99 of 8.2-9.2 ms, and still 1-6 gaps over 25 ms after 10 s.
  - So part of the Fifo tail is the walk's own frame work, rounded up to the next refresh: a 9 ms frame costs two intervals, a 17 ms frame three. The rest is the presentation path, which the backend moves.
  - Which part is which needs the per-frame trace (`--trace`) set against the frame's work. That is #501's next step, not done here.
- **Nothing in the game changed.** The levers are switches for measuring: `--frame-latency N`, `--present fiforelaxed`, and `WGPU_BACKEND`, the same way wgpu's other `WGPU_*` variables already apply.

¹²¹ **Where windowed Fifo's missed refreshes go: #504's split on the Windows laptop, 2026-12-08, 12:02-12:17 UTC, build `49ae839`.**

- **Runs:** `--bench walk --window --present fifo --trace`, 60 s, three rounds round-robin, a fresh `--world` per run. The backend is chosen with `WGPU_BACKEND`, the panel is 120 Hz (one interval is 8.3 ms), and the window is the default 800x600.
- **Conditions:** as footnote ¹²⁰. AC power at 100% at the start and the end, no agents, and a `gh` poll every 15 minutes that retries GitHub's cancelled macOS jobs.

| Configuration | over 25.0 ms per run | of those, own work over 8.3 ms | acquire or present | p99 ms | frames |
|---|---|---|---|---|---|
| windowed, Vulkan | 54 / 62 / 63 | 8 / 14 / 7 | **46 / 48 / 56** | 24.5 / 25.1 / 25.0 | 6,088 / 6,097 / 6,074 |
| windowed, DX12 | 12 / 14 / 21 | 3 / 5 / 5 | 9 / 9 / 16 | 18.7 / 19.7 / 19.3 | 6,949 / 6,979 / 6,952 |
| fullscreen, Vulkan | 2 / 2 / 1 | 0 / 0 / 0 | 2 / 2 / 1 | 17.0 / 14.6 / 11.7 | 6,986 / 7,056 / 7,099 |
| fullscreen, DX12 | 17 / 8 / 13 | 0 / 0 / 0 | 17 / 8 / 13 | 20.6 / 20.1 / 20.6 | 7,098 / 7,102 / 7,095 |

**What this shows:**
- **The tail is the presentation path, not the frame.** In a Vulkan window, 150 of 179 missed refreshes came after a frame that did its own work in under one interval. In fullscreen, all of them did.
- **So making the walk's frames cheaper would not remove it.** What the backend and the window mode decide is how long acquire and present hold the loop.
- **Fullscreen Vulkan is the cleanest Fifo here:** 1 or 2 misses a minute.
- **#504's own caveats apply.**
  - With two frames queued, a slow frame can surface one gap later and be counted as acquire or present.
  - A frame that is cheap on the CPU and slow on the GPU also counts there.
  - The GPU side cannot explain the windowed Vulkan figure, though. The same window under Mailbox presents about 1,200 frames a second (footnote ¹¹⁹), so the GPU finishes each frame in well under a millisecond.

¹²² **Mailbox paced on the CPU against Fifo on the Windows laptop, 2026-12-08, 12:33-12:48 UTC, build `14150d4`.**

- **Runs:** `--bench walk --window --trace`, Vulkan, 120 Hz, 3 rounds round-robin, a fresh `--world` per run. Fifo is what the game presents under its default frame cap. `--present mailbox --pace` paces the loop to the refresh after each present (sleep, then spin the last millisecond).
- **Conditions:** as footnote ¹²¹. AC power at 100% at the start and end, no agents, a `gh` poll every 15 minutes.

| Configuration | over 25.0 ms (after 10 s) | over 33.3 ms | over 16.7 ms | p99 ms | after 10 s: p99.9 / max ms | of over 25 ms: own work / acquire or present |
|---|---|---|---|---|---|---|
| windowed Fifo | 70 / 62 / 54 (25 / 28 / 26) | 7 / 7 / 6 | 609 / 615 / 635 | 25.4 / 25.0 / 24.3 | 32.2-32.9 / 39.0-40.6 | 7 / 63, 11 / 51, 6 / 48 |
| windowed paced | 19 / 30 / 11 (6 / 13 / 6) | 2 / 4 / 1 | 134 / 220 / 140 | 18.8 / 21.6 / 18.7 | 24.3-27.6 / 32.8-44.5 | 15 / 4, 17 / 13, 10 / 1 |
| fullscreen Fifo | 2 / 1 / 3 (1 / 0 / 3) | 0 / 0 / 0 | 37 / 13 / 57 | 14.0 / 11.0 / 16.3 | 16.7-22.4 / 23.5-30.1 | 0 / 2, 0 / 1, 0 / 3 |
| fullscreen paced | 1 / 3 / 0 (0 / 0 / 0) | 0 / 0 / 0 | 6 / 12 / 6 | 9.2 / 9.2 / 9.0 | **8.9-9.6 / 11.4-17.4** | 0 / 1, 0 / 3, 0 / 0 |

**Verdicts** by #388's rule:
- **Windowed: confirmed better.** Over 33.3 ms the medians are 2 against 7 with a larger spread of 3; over 25.0 ms they are 19 against 62 with a spread of 19.
- **Fullscreen: no difference** on over 33.3 ms (0 / 0). Over 16.7 ms the medians are 6 against 37, which does not pass the rule against Fifo's spread of 44. After 10 s, every paced fullscreen run has its p99.9 within 1.3 ms of the 8.3 ms interval.

**What it means, and what it does not:**
- **Paced, the windowed misses that remain are mostly the frame's own work:** 42 of 60 gaps over 25 ms. Under Fifo it was 24 of 186. So pacing moves the window's tail from the presentation path to the walk's own frame spikes.
- **This measures when `present()` returns, not what the display shows.**
  - Mailbox shows the newest frame at each refresh. A CPU clock that drifts against the display's can show a frame twice, or skip one, without any long gap here. That judder is not measured.
  - The schedule uses the monitor's rate rounded to whole hertz (#505's note). A 119.88 Hz display would be paced slightly fast.
- **Spinning the last millisecond of each wait costs about 12% of one core at 120 Hz.**
- **Whether the game should present this way under `Vsync`** (Windows, wherever Mailbox is offered) is the next step for #501. It needs a look at the real window first. The switch is there to try: `--present mailbox --pace`.

¹²³ **#392 (PR #506) on the Windows laptop, 2026-12-08, 16:43-17:27 and 20:02-20:14 UTC.**

- **Conditions:**
  - AC power the whole time, no agents running in any session on this machine, no game window.
  - Nothing had compiled for 8 minutes before the first run.
  - Windows reports no thermal state.
- **Binaries:**
  - main `cef14d7` (A) and #506 `29375e9` (C), measured in one session with #484 (¹²⁴) and #507 (¹²⁵).
  - Gate order: A C D E E D C A, then A C D at 20:02. The low flight: A C E E C A, then C A.
  - Each binary ran with the bench worktree checked out at its own commit, because the game reads its assets from the source tree.
  - An earlier run of the same binaries, at 13:42-14:11, is not used: agents were running then.
- **The trees' own CPU cost** (the `TREES:` line this PR adds; C only, main has no such line):

  | eye | cull | flatten | upload | sum |
  |---|---|---|---|---|
  | ground | 4.50 / 4.54 / 4.91 µs | 0.52 / 0.55 / 0.60 µs | 0.47 / 0.46 / 0.52 µs | 5.49 / 5.55 / 6.03 µs |
  | hill | 4.76 / 5.14 / 4.97 µs | 0.61 / 0.67 / 0.70 µs | 0.48 / 0.51 / 0.51 µs | 5.85 / 6.32 / 6.18 µs |

- **The budget is #392's decision 2, and nothing narrower.**
  - CPU/frame at the ground eye on the Linux machine at most 0.180 ms (⁸⁶'s 0.170 ms plus 0.010 ms), the hill eye held to the same relative bound, the median of three alternating runs with the temperature recorded, not the best run.
  - **It is not met or missed by this footnote.** These Windows runs measure no thermal state and are not the Linux machine, and the `TREES:` sum above times `prepare` alone: it leaves out the tree draws' encode (the binds and `draw_indexed` calls in `scene.rs`), so 5.5-6.3 µs says what `prepare` costs now, not what the trees cost the frame.
  - The measurement that settles it is the lead's quiet three-binary run in the PR (main, the first commit with the split, the head). B, the first commit, is what says how much of the old cost was in `prepare` at all.
- **CPU/frame against main** (medians):
  - ground: 0.184 against 0.201 ms (−8%); hill: 0.183 against 0.168 ms (+9%).
  - Each difference exceeds both sides' spreads, but they point opposite ways, and each is two to three times the new `prepare`'s whole cost.
  - That does not say they are not this change: the bound that matters for the ground eye's -17 µs is the *old* `prepare`'s cost, which only the first commit's `TREES:` line prints, and it was not measured. Open until the three-binary run.
- **GPU/frame is within 1% at every eye:** ground 0.277 against 0.276 ms, hill 0.278 against 0.278 ms, flight 0.126 at both.
- **The low flight** (`--bench flight`, three runs of each):
  - HOLES 0 and FLICKER 0 in all six runs.
  - Work p99.9: 6.8 / 9.5 / 5.9 ms (C) against 4.7 / 5.6 / 8.3 ms (main). The medians, 6.8 and 5.6 ms, differ by less than either side's spread of 3.6 ms, so the difference is not confirmed.
¹²⁴ **#423 (PR #484, way out c) on the Windows laptop, 2026-12-08, 16:43-17:59 and 20:02-20:14 UTC.**

- **Setup.** The same agent-free session on AC power as footnote ¹²³. The binaries are main `cef14d7` (A) and #484 `f0ff4f1` (D). Each ran with the bench worktree checked out at its own commit.
- **What it buys, on the slow machine** (×10, one run each, release `--ignored` test):

  | | main | #484 |
  |---|---:|---:|
  | FLICKER frames (worst) | 293 (13 px) | **68 (2 px)** |
  | HOLES frames | 290 | 68 |
  | STALE kept frames | 28 | 12 |
  | loading mean | 8.60% | 13.89% |
  | POPS max | 5,693 px | 18,473 px |
  | SWAP LAG p50 / p99 | 6.5 / 13.0 s | 6.4 / 13.0 s |
  | ARENA OVERFLOWS | 0 | 0 |

  - The 68 frames left are the far terrain's rows, which are #478.
  - The loading share and the one larger pop are measured, not explained.
- **What it costs at rest.** #484 draws no cover at rest, but its trees read how late their node stands, through one more vertex attribute and the origins group's second binding.
  - **GPU/frame:** +2.2% at the ground eye (0.282 against 0.276 ms, medians) and +2.4% in `--bench 64` (0.630 against 0.615 ms). Both exceed either side's spread. At the hill eye, +0.006 ms is inside main's own spread of 0.011 ms.
  - **FPS:** −1% to −3%.
  - **CPU/frame:** within the build-to-build spread of ¹²³.
- **Memory.** The arena holds the covers beside the meshes:
  - gate ground: 3,426,554 vertices against 3,044,042 (+12.6%);
  - hill: +17.8%;
  - `--bench 64`: 3,588,689 against 3,189,217 (+12.5%);
  - the slow flight: 9,573,375 against 8,586,438 (+11.5%).
- **Frame work in flight** (work p99.9, two runs each, A D D A):

  | flight | main | #484 |
  |---|---|---|
  | low (`--eye 8,120,8`) | 6.9 / 6.7 ms | 8.9 / 8.5 ms |
  | high (`--eye 8,400,8`) | 8.3 / 6.8 ms | 9.8 / 7.9 ms |
  | down (`--eye 8,450,8`) | 4.5 / 10.0 ms | 10.0 / 8.2 ms |
  | toward the peak | 8.2 / 8.7 ms | 16.9 / 12.8 ms |

  - Confirmed by the spread rule: the low flight, about +2 ms, and toward the peak, about +6 ms. Run 1 toward the peak had 3 frames over 16.7 ms.
  - HOLES and FLICKER are 0 in every flight on both sides.
  - The likely cause is the mesh worker's extra pass and the 9-19% more it uploads for a coarse node. That is not split out.
- **Walk** (A D D A): frame p99 7.5 / 7.5 ms against 7.7 / 12.4 ms. Cold start: 10.36 / 10.23 s against 10.31 / 10.37 s to the far terrain drawn. Both are unchanged.
- **Verdict:**
  - The slow machine's flicker falls by 77%, to the far terrain's rows.
  - Price at rest: about 2% GPU at the gate eyes, and about 12% more arena.
  - Price in flight: a heavier p99.9 tail toward the peak.
  - The at-rest GPU cost is the lever left: the trees could read how late their node stands only while some node does.

¹²⁵ **#340 (PR #507) on the Windows laptop, 2026-12-08, 16:43-17:50 UTC.**

- **Setup.** The same agent-free session on AC power as footnote ¹²³.
  - Binaries: main `cef14d7` (A) and #507 `2a6658c` (E).
  - Each binary ran with the bench worktree checked out at its own commit. This matters here: #507 adds `water.ron`, which main's binary cannot parse.
- **#340's budget** is generation at most 30% slower, and frame time within noise.
  - **Generation:**

    | | main | #507 | change |
    |---|---|---|---|
    | `radius_64_smoke`'s scan (the time the issue names), release, two runs each | 3.46 / 3.57 s | 4.20 / 4.02 s | **+17%** |
    | cold start, far terrain drawn to the horizon (`--bench walk` without `--world`) | 10.31 / 10.37 s | 11.37 / 11.30 s | +9.5% |
    | cold start, everything loaded | 13.34 / 13.41 s | 14.59 / 14.53 s | +9.0% |
    | swap lag in the low flight, p90 / p99 | 190 / 276 ms | 226 / 313 ms | +19% / +13% |

  - **Frame time:** at the gate eyes, CPU/frame, GPU/frame (0.273-0.282 ms on both sides) and FPS are within main's spread.
  - **Verdict: both parts of the budget are met.**
- **The cost**, per the PR:
  - Level-0 chunks go through the per-block path, which looks up four neighbour surface heights for every cave cell at or under sea level in a dry column.
  - Chunks and nodes that hold only sea are no longer empty, so they reach the mesher, which makes nothing of them.
  - Building level-0 chunks through `generate` is the lever not yet pulled.
- **Two cautions on comparing:**
  - **The walk is not comparable.** The spawn moved to the nearest dry column, so the scripted walk went 134 blocks instead of 26.
  - **These cold starts are not comparable with ¹¹⁸'s** 8.99 / 9.09 s. Those ran with `--world <fresh>`, and on a main before #472.
- **The low flight:** HOLES 0 and FLICKER 0 on both sides.

¹²⁶ **#511 against main on the M3, 2026-12-09, 02:46-03:05 CET.** Release builds kept apart: main `cef14d7`, and the branch's working tree that became `a1c4d41` (`3dbd15f` plus docs and a test, so the binary's code is `3dbd15f`'s). `--bench gate` twice per binary, alternating, with footnote ¹²⁷'s two water binaries between them; every run is in the rows as it came out. Quiet: 5 minutes with no build before the first run, no agents running on this machine, AC power with the battery at 100% and charged, no thermal or performance warning recorded by `pmset -g therm` before or after, the built-in display only, Chrome open in the background at 1-5% CPU. GPU time is n/a: 1,019-1,022 of Metal's 1,024 warm-up timestamps were invalid, so the bench turned GPU timing off, and the per-node test's extra vertex work shows only in FPS. The cost: -0.3 to -0.4% FPS at the ground and hill eyes at Medium (-0.4 and -0.8% at High), and +0.001 to +0.003 ms CPU/frame. The hill eye stays at 1,021-1,023 FPS at Medium, 2% over the gate (main 1,025-1,026).
¹²⁷ **#513 against #507 on the M3, 2026-12-09, 03:11-03:25 CET.** Release builds kept apart: #507 `825a65f` and #513 `78930e5`, which is stacked on it, so the difference is the water's drawing. `--bench gate` twice per binary, alternating; every run is in the rows as it came out. The conditions were footnote ¹²⁶'s, whose window came first: 5 minutes with no build before the first run, no agents running on this machine, AC power with the battery at 100% and charged, no thermal or performance warning recorded before or after, the built-in display only, Chrome open in the background at 1-5% CPU. In that first window #513 also ran twice beside main `cef14d7`, and agrees with this one: ground 1,035 / 1,035 and hill 1,013 / 1,009 at Medium. #507's binary failed there because of the measurement, not the PR. A release binary reads `assets/blocks` from its build worktree at run time, and that worktree had been moved back to main, which has no water block. The water's own draw is not in the draws column, which counts node draws. Metal's warm-up timestamps were invalid, so GPU timing was off, and the cost shows only in FPS and CPU/frame: -1.4 to -1.8% FPS at the ground and hill eyes (-0.9 to -1.4% at High), and +0.004 ms CPU/frame. The hill eye stays at 1,008-1,013 FPS at Medium, about 1% over the gate. The under-water check's per-frame cost (`World::block_at`) is not in these rows: `--bench gate`'s eyes do not ask it.

¹²⁸ **#513, #486, #506 and #484 against main on the M3, 2026-12-14, 19:33-20:26 CET.** Five release builds kept apart: main `e35394b` and the four branches as they stood then: #513 `4e987d6` (water drawn; its head was later merged with other work, so these runs are of the PR before it was stacked), #486 `b629141`, #506 `4f12a4d`, #484 `3f2b0f5`. `--bench gate` three times per binary, the five binaries in turn, so every binary has runs from the whole window; every run is in the rows as it came out, none left out. Quiet: 5 minutes with no build before the first run, no agents running on this machine (the Claude app included), AC power with the battery at 100% and charged, no thermal or performance warning recorded by `pmset -g therm`, no input for over 80 minutes. GPU time is n/a: 1,019-1,022 of Metal's 1,024 warm-up timestamps were invalid, so the bench turned GPU timing off; CPU/frame is the comparable figure. Medium medians against main's (ground 1,053, hill 1,025, flight 3,681; CPU/frame 0.458 and 0.475 ms):

- **#513 (water drawn, #341): -2.1% at the ground eye (1,031) and -1.7% at the hill eye (1,008)**, CPU/frame +0.007 ms and +0.005 ms (0.465 and 0.480). Both eyes stay over the gate at Medium (1,007-1,014 at the hill). The issue's budget is CPU/frame +0.005 ms: the ground eye is 0.002 ms over it, the hill eye on it. The water's draw is one `draw_indexed`; its GPU time could not be taken here (n/a above), so the issue's "water-pass GPU time at most 0.10 ms" and its Linux and Windows rows are **not** answered by this run. The flight eye reads +11.9% (4,118; the three runs 4,326 / 3,983 / 4,118 against main's 3,654 / 3,681 / 3,742); its CPU/frame is +0.004 ms (0.107-0.108 against 0.104), so a faster flight eye is not an effect this footnote explains, and the flight eye is the noisy one (main's own three runs differ by 2.4%, this branch's by 8.6%).
- **#486 (a node below its place loses every depth tie): -0.1% and -0.2%**, CPU/frame +0.001 ms. Noise: the compare, select and multiply per vertex cost nothing a run can see.
- **#506 (a changed tree list is written in one copy, #392): -0.2% at the ground eye, 0.0% at the hill eye**, CPU/frame ground 0.459 ms against main's 0.458 and hill 0.475 against 0.475. #392's budget, in its decision 2's relative form (CPU/frame at most main's pre-#506 value plus 0.010 ms, median of three alternating runs), is met on the M3 with 0.009 ms to spare at the ground eye.
- **#484 (the cover pass, #423): -0.4% at the ground eye (1,049), -0.5% at the hill eye (1,020)**, CPU/frame ground 0.459 ms against 0.458 (one run read 0.468: the 1,042 FPS one), hill 0.477 against 0.475. `--bench 64` (below): 509 FPS against main's 507, CPU/frame 0.949 against 0.950 ms. Footnote ¹²⁴ had measured +2.2% GPU time at the ground eye and +2.4% in `--bench 64` at rest on the Windows laptop; on the M3 the +2.4% of `--bench 64` is not there (509 FPS against 507), as expected now that the tree vertex shader reads nothing of lateness at rest. The GPU side was not re-measured (GPU time n/a on this machine).
- **High** (information; High has never held the gate on this machine): main 945 / 899, #513 929 / 883, #486 946 / 900, #506 947 / 896, #484 945 / 898, so the same picture, with #513 at -1.7% and -1.8%.
- **`--bench 64`** (main and #484 only; one run each): main 507 FPS, 0.950 ms CPU/frame (p99 2.395); #484 509 FPS, 0.949 ms (p99 2.195).
- **What this does not show:** these are the PRs one at a time against `e35394b`. The four were merged into one another before they landed (the stack of footnote ¹³⁰), so none of the commit hashes above except as noted is a commit on main (merged as #513 `02d39a6`, #486 `5f3ec24`, #506 `a2f2a7e`, #484 `3c8435b`); footnote ¹³⁰ is the measurement of what main became.

¹²⁹ **#510 against main on the M3, 2026-12-14, 23:32-00:0x CET.** Main `5f3ec24` (it has #507, #508 and #486) against #510 `6a10fe6`, which is #465's veil with main `5f3ec24` merged in. `--bench gate` three times per binary, alternating; `--bench reload --away 5000` and `--away 20000` once per binary; `--bench 64` once per binary. Quiet: 5 minutes with no build before the first run, no agents running on this machine, AC power with the battery at 100% and charged, no thermal or performance warning recorded, no input for over 100 minutes. Medium medians against main's (ground 1,051, hill 1,025, flight 3,572; CPU/frame 0.459 and 0.476 ms):

- **#510: 0.0% at the ground eye (1,051), -0.2% at the hill eye (1,023)**, CPU/frame 0.458 and 0.475 ms against 0.459 and 0.476. The ground eye's third run read 1,013 (CPU/frame 0.492 ms; one slow run of three, no cause found, the hill eye of the same run reading 1,024); it is kept in the row, and the median is what the 0.0% reads. The flight eye (3,646 / 3,755 / 3,501 against 3,779 / 3,572 / 3,573) reads +2.0% on a median and is inside the spread of both sets.
- **High:** main 941 / 947 / 943 at the ground eye and 886 / 895 / 901 at the hill, #510 945 / 945 / 945 and 900 / 895 / 899.
- **`--bench 64`:** 508 FPS against 508, CPU/frame 0.949 against 0.950 ms (p99 2.184 against 2.482, one run each).
- **`--bench reload`** (the veil's own subject, `RELOAD:` and `STALL:` lines): away 5,000 blocks: 0 of 342 frames outside-in on main and 0 of 344 on #510, frames with detail finished outside-in 263 against 281, settled in 5.72 against 5.76 s, the longest frame 4.03 against 3.82 ms of work; away 20,000 blocks: 0 of 353 and 0 of 354 outside-in, settled in 6.06 against 5.95 s, the longest 7.19 against 6.34 ms; 0 frames over 100 ms in all four.
- **Verdict:** #510 costs nothing measurable at rest at the gate eyes, and the jump is as quick as main's. What the veil gains (the far terrain no longer standing in front of drawn voxels while the box opens) is counted by the `--overlap` probe and is in the PR, not in these rows.

¹³⁰ **The final tree against main `5f3ec24` on the M3, 2026-12-15, 00:35-00:55 CET.** The tree main has once #506, #484, #513 and #510 have landed, as the head of the last PR of the stack: `73f2ace`; main's merge commit of #510, `fc7d3bc`, has exactly that tree (checked: tree = `73f2ace`, the measured one), which is the commit in the rows (#510 with #513 merged into it, with #484 merged into that, with #506 merged into that; each squash-merged in turn, with `git merge -s ours origin/main` between them so that each head's tree stayed what CI had passed). Against main `5f3ec24`, which has #507, #508 and #486 but none of the four. `--bench gate` three times per binary, alternating, then `--bench 64` once per binary. Quiet: 5 minutes with no build before the first run, no agents running on this machine, AC power with the battery at 100% and charged, no thermal or performance warning recorded, no input for 2.7-3 hours. **`GATE: MET at Medium` in all three runs**, ground 1,032 / 1,030 / 1,034, hill 1,008 / 1,011 / 1,011 (the hill eye's margin is **1.1%** over the 1,000 gate). Medium medians against main's (ground 1,051, hill 1,023, flight 3,742; CPU/frame 0.458 and 0.477 ms):

- **Ground -1.8% (1,032), hill -1.2% (1,011), flight +9.0% (4,078; the runs 4,078 / 3,971 / 4,331 against 3,463 / 3,749 / 3,742).** CPU/frame ground 0.466 against 0.458 ms (+0.008), hill 0.479 against 0.477 (+0.002); p99 1.042 / 1.081 against 1.036 / 1.086. The ground eye's cost is #513's water (footnote ¹²⁸: +0.007 ms) and the rest is inside the noise.
- **High:** ground 924 / 927 / 930 against 943 / 947 / 945 (-1.9%), hill 886 / 883 / 887 against 898 / 899 / 898 (-1.3%).
- **`--bench 64`:** **492 FPS against 509 (-3.3%)**, CPU/frame 0.961 against 0.950 ms (+0.011, +1.2%; p99 2.485 against 2.427), one run each. The FPS drop is larger than the CPU/frame change: this scene is submit-bound and its FPS is the noisier of the two figures; the CPU/frame is the comparable one and it moved by a hundredth of a millisecond. Not repeated.
- **Where the cost is, as far as these runs say:** #513's water (the ground and hill eyes, -2.1% and -1.7% alone, footnote ¹²⁸) is nearly all of it. #486, #506, #484 and #510 each measured within noise alone (footnotes ¹²⁸, ¹²⁹) and together add nothing that stands out of the water's. This is an inference from separate runs, not a measurement of the stack with one PR taken out.
- **Verdict:** the 1,000 FPS gate is met on the M3 at Medium at both eyes with the whole of block 3.0's remaining work in, with 3.2% (ground) and 1.1% (hill) to spare. The water's GPU time and the Linux and Windows laptops' rows (#341's done-when) are not in this footnote: the Windows laptop was off.

¹³¹ **#512, #515, #516 and #517 together against main `928d216` on the M3, 2026-12-16, 00:45-01:09 CET.** `1408b7e` is the head of #517, which has the other three merged into it: the tree main has once the four have landed. `--bench gate` three times per binary, alternating; `--bench reload --away 5000` and `--away 20000`, and `--bench 64`, once per binary. Quiet: 5 minutes with no build and no process over 30% of a core before the first run, no agents running on this machine, AC power with the battery at 100% and charged, no thermal or performance warning recorded, no input for over 170 minutes. Medium medians against main's:

- **Ground +0.7% (1,030 against 1,023), hill +0.2% (1,007 against 1,005), flight +1.7% (4,220 against 4,150): nothing measurable.** CPU/frame 0.465 against 0.466 ms at the ground eye, 0.481 against 0.482 at the hill, 0.106 against 0.108 in flight.
- **High:** ground 927 / 928 / 928 against 926 / 925 / 927, hill 882 / 881 / 882 against 883 / 879 / 886.
- **`--bench 64`:** 500 FPS against 500, CPU/frame 0.964 against 0.964 ms (p99 2.568 against 2.553).
- **`--bench reload`:** 0 frames outside-in on both sides, away 5,000 blocks (345 frames, main 338) and 20,000 (358, main 353); frames with detail finished outside-in at 5,000 blocks 40 against 285; the longest frame 6.52 against 6.17 ms and 5.84 against 5.62 ms of work; 0 frames over 100 ms in all four.
- **The window before it, 2026-12-15, 23:24-00:00**, the same runs on `3793409`, the four PRs before #512 was repaired: ground 1,027 / 1,029 / 1,023, hill 993 / 1,003 / 1,006, flight 4,209 / 4,232 / 4,168, against 1,029 / 1,029 / 1,029, 1,005 / 1,005 / 1,001 and 4,195 / 4,154 / 4,240 on main. **One hill run of three read 993, so that run's gate line said MET at Low, not at Medium.** No cause found; no run of the final tree is under 1,000. A third build in that window, `7ccac79` (#515 with #512 in it), read 1,029 / 1,029 / 1,031, 1,004 / 1,006 / 1,002 and 4,059 / 4,259 / 4,336.
- **What that window found:** away 5,000 blocks, 82 of 342 frames outside-in, against 0 on main. Repeated: a hole near the camera in 11 of 17 runs on the three builds with #512's first version, in 0 of 4 on main. The cause and the repair are in `PHASE3_ARCHITECTURE.md` §9.28; 8 runs on the repaired #512 and the one above read 0.
- **Verdict:** the 1,000 FPS gate is met on the M3 at Medium at both eyes, with 3.0% (ground) and 0.7% (hill) to spare. The hill eye's margin is as small as the spread between windows: the same code read 1,011 in footnote ¹³⁰'s and 1,005 in both of these.

¹³² **#392, decision 2, on the Linux laptop, 2026-12-15 23:42 to 2026-12-16 01:23 CET: the trees' CPU budget is not met.** The budget: CPU/frame at most 0.010 ms over the commit before R2, at the ground and the hill eye, medians of alternating `--bench gate` runs. It is read in two steps, because other work landed in between: what R2 added (R − P) and what #506 took back (C − B).

| | Commit | Ground, median (range) | Hill, median (range) | Runs |
|---|---|---|---|---|
| P | `4955e97`, the commit before R2 | 0.169 ms (0.169-0.170) | 0.160 ms (0.158-0.161) | 5 |
| R | `5fc5a4c`, R2 | 0.207 ms (0.207-0.208) | 0.198 ms (0.197-0.199) | 5 |
| B | `e44b0a6`, main `cef14d7` with the old `prepare`, timed | 0.2975 ms (0.292-0.298) | 0.260 ms (0.251-0.263) | 4 |
| C | `29375e9`, the same main with #506's `prepare` | 0.2865 ms (0.283-0.293) | 0.2545 ms (0.254-0.258) | 4 |
| D | `928d216`, main | 0.2975 ms (0.289-0.301) | 0.267 ms (0.266-0.267) | 4 |

- **Ground +0.027 ms and hill +0.0325 ms, against +0.010.** R − P is +0.038 at both eyes, C − B is −0.011 and −0.0055. The first three rounds alone give +0.030 at both.
- **The verdict holds; the size of C − B does not.** The budget is missed by 0.017 to 0.022 ms and the widest spread is 0.012 (D at the ground eye, B at the hill eye).
- **`prepare` cannot close the gap by itself.** Its three parts read 13.4 µs a frame before #506 and 9.9 after it at the ground eye (8.5 cull, 0.9 flatten, 0.5 upload). With no `prepare` at all the trees would still cost about 17 µs more than the commit before them, by subtraction. That part was not timed. The encode of the tree draws, which the `TREES:` line leaves out, is the candidate.
- **C − B is two to three times the 3.5 µs that `prepare` itself saves.** The rest is noise or something outside `prepare`; these runs cannot tell which.
- **The trees are not the big step on this machine.** D − P is +0.128 ms at the ground eye and +0.107 at the hill: everything else between the commit before R2 and today's main.
- **Conditions:** the laptop of footnote ¹¹⁵; the GTX 1060 in all 22 runs; mains power, power profile and governor at their defaults, display off, 75 s between runs. A window earlier that evening ran on the Intel GPU, after an unattended update of the NVIDIA driver, and is discarded. The GPU reported no slowdown at any of 44 readings. The CPU's throttle counter moved in R's runs and in B's third; their CPU/frame does not stand out from the others'. Rounds 4 and 5 were extra, because C and D spread more than 0.008 ms; the last three runs of round 5 were not made.
- **The gate on D is met at High in 4 of 4 runs.** The percentages in the rows are against main `518cfbd` in footnote ¹¹⁶, two weeks earlier. The p99 was not in the report.
- Every run is in [the comment on #392](https://github.com/talosprods/cubara/issues/392#issuecomment-7754634335).

¹³³ **The gate's eyes changed at #349: they are found by rules now, on the default world's seed.**

- **Why.** Coordinates written down today would stand in the air or inside rock once the land is reshaped. The rules (`crates/world/src/worldgen/eyes.rs`) find a valley floor, a pass, a peak and a flight eye on the default seed, over the 32 km square around the origin, and the points move with the terrain; every gate row records where they were.
- **Today's terrain:** valley `[-14015.5, 22.62, 11136.5]` (a dry shore at sea level 20), pass `[-11775.5, 111.62, -4095.5]`, peak `[-9980.5, 242.62, 12480.5]`, flight `[0.5, 3000, 0.5]`.
- **The old eyes** (ground `[8, 40, 8]`, hill `[8, 300, 8]`, flight `[8, 3000, 8]`) stay runnable: `--bench gate --old-eyes`. Every row before this footnote measured them; rows are comparable across the change only when taken with `--old-eyes`. The points moved again with the maps (¹³⁷).
- **Provisional:** whether the gate wants rules (this), coordinates fixed now, or rules until the Alpine forms land is the owner's open question on #349. Rules are used until he answers.
- **Rows at the new eyes:** the M3's are in ¹³⁵ (the peak is under the gate); the Linux and the Windows laptop's are not yet taken.

¹³⁴ **`--bench worldgen` on the M3, 2026-12-16, one run at the release build of #349 (second version of the bench).** Not a quiet machine: the Mac was building and running tests for other sessions, so the numbers are a baseline to be taken again on a quiet one, not a reference. Taken again: ¹³⁶.

- **Column:** 1,000 batches of 100, each divided by 100. One call is about 3 ticks of the M3's 24 MHz clock (41.7 ns a tick), so a single call cannot show a 20% change; the p99 is of batch means.
- **Chunks and nodes** are the ones that hold ground: in each of the 250 nearest chunk columns round an eye (25 level-2 node columns), the chunk (node) that holds the surface of the column's middle. The first version timed the eye's own layers, which are air at the flight eye, and read the median of an empty chunk.
- **Patches:** 50 distinct at every level. The first version timed 24 at levels 9 and 12, where the squares round the four eyes fall on each other.

¹³⁵ **The gate at the new eyes on the M3, 2026-12-16, 06:49-07:14 CET: not met, because of the peak.** The first quiet runs at the eyes of footnote ¹³³, on main `09e1f41` (#525; #527 after it changes documents and an example only). `--bench gate` twice: a run is four eyes at four far qualities and takes twelve minutes. Quiet: 5 minutes with no build and no process over 30% of a core before the first run, no agents or other sessions running on this machine, AC power with the battery at 100% and charged, no thermal or performance warning recorded, no input for about nine hours.

| Eye | High | Medium | Low | Far terrain off | Draws | Nodes drawn |
|---|---|---|---|---|---|---|
| valley | 1,134 / 1,129 | 1,213 / 1,210 | 1,303 / 1,301 | 1,645 / 1,655 | 712 | 414 of 1,502 |
| pass | 1,211 / 1,204 | 1,292 / 1,291 | 1,476 / 1,470 | 1,975 / 1,985 | 566 | 335 of 1,501 |
| **peak** | 735 / 731 | **757 / 760** | 854 / 847 | 1,013 / 1,010 | 1,052 | 546 of 2,206 |
| flight | 3,227 / 3,207 | 4,338 / 4,033 | 4,175 / 4,140 | nothing in view | 0 | 0 |

- **The peak is 24% under the 1,000 the gate asks, and no quality with the far terrain on holds it.** With the far terrain off it reads 1,013 / 1,010, so the voxels alone use up the whole frame there, and the far terrain at Medium adds 0.33 ms to it (1.32 against 0.99 ms a frame).
- **It is the heaviest of the four:** 1,052 draws, half as many again as the valley, and 0.677 / 0.678 ms of CPU a frame against 0.39 and 0.29.
- **Not a regression.** Nothing was ever measured there: the old eyes, ground and hill, read 1,030 and 1,007 on almost the same build six hours earlier (¹³¹).
- **No lever has been tried yet.** This is the old land. It changes when the game takes its height from the maps (`PHASE3_ARCHITECTURE.md` §12), and the eyes move with it. The gate's term in `ROADMAP.md` stays what it was.
- GPU time is n/a: 1,006-1,022 of Metal's 1,024 warm-up timestamps were invalid.

¹³⁶ **`--bench worldgen` and the cost of the maps on a quiet M3, 2026-12-16.** Three windows: 06:49 (main `09e1f41`, then #526 `3e70d8d`), 08:56 (the same two, then the climate's tool twice) and 09:03 (#526 and main `f3783d1`, which has the ranges, in turn, twice each). One run takes 5 to 16 seconds. Quiet before each window: 5 minutes with no build and no process over 30% of a core, no agents or other sessions running, AC power with the battery at 100% and charged, no thermal or performance warning, no input for nine to eleven hours. In the second window `mobileassetd` read 21% of a core right after the last run. Every run is in the rows as it came out.

- **The baseline of ¹³⁴ was about twice too high**, because the machine was busy: far patches 63.7 ms then, 32 to 35 now; a level-0 chunk 0.07 against 0.05. Budgets against "the baseline" are against these rows.
- **Compare within a window.** Both builds read 6 to 8% faster at 08:56 than at 06:49.

What the maps cost (the `MAPS:` line; median of 20 regions a level; the 09:03 window, #526 and the ranges in turn):

| | #526, plain land | With the ranges, #529 | |
|---|---|---|---|
| A region of map level 0 | 51.62 / 53.56 ms | 81.21 / 84.45 ms | +57% |
| of map level 1 | 8.67 / 9.00 ms | 14.21 / 14.70 ms | +64% |
| of map level 2 | 4.27 / 4.45 ms | 5.80 / 5.81 ms | +33% |
| of map level 3 | 3.75 / 3.90 ms | 5.94 / 6.00 ms | +56%, with a margin of 24 nodes instead of 16 |
| A cold start, the whole view, one thread | 3.53 / 3.64 s | 5.57 / 5.59 s | +56% |
| the same, four threads | 0.99 / 0.99 s | 1.51 / 1.51 s | +53% |
| the same, six threads | 0.99 / 1.00 s | 1.51 / 1.53 s | no better than four |
| until the first chunk can be made, four threads | 0.22 / 0.22 s | 0.33 / 0.33 s | |
| Memory for the whole view | 89.6 MB | 90.6 MB | |
| The ground of a column, in a tile | 0.01 to 0.02 µs | the same | the direct fit: 0.10 to 0.16 µs |
| `ground_lod` at a step of 16 / 512 / 2,048 | 0.58 / 0.42 / 0.42 µs | 0.58 to 0.62 / 0.58 / 0.62 µs | |

- **The design's estimate holds.** `PHASE3_ARCHITECTURE.md` §12.3 guessed 5.4 s of one thread for a cold start over the whole view; it is 5.6 s with the ranges in. Rock layers (#519) come on top of it.
- **The climate** (`climate_map -- time`, two runs alike): 1.5 µs a lattice point over a 16 km region (6.4 ms for its 4,225 points), 17 µs for a lone chunk, 6 ns to read a column from a view. The first call of a seed makes its map level 0 regions: 0.33 and 0.36 s.
- Not measured: the game's frame. Nothing in the game calls the maps yet.

¹³⁷ **The gate's eyes moved when the game took its height from the maps (#350).** The rules that find them, and the gate's own numbers, are as they were; only the points they find on the gate's seed changed, because the land under them did. Rows taken before and after this change are **not comparable** at those eyes: a different peak, valley and pass are looked at, a different amount of land is in view.

| Eye | Before (x, z, surface) | After (x, z, surface) |
|---|---|---|
| peak | -9,981, 12,480, 240 | -16,384, 448, 981 |
| second peak | -11,712, -4,160, 235 | -16,256, -2,624, 929 |
| valley | -14,016, 11,136, 20 | -12,416, -3,648, 413 |
| pass | -11,776, -4,096, 109 | -16,320, 512, 955 |
| flight | y = 3,000 | y = 3,000 |

Every row before this footnote at the rule-found eyes (¹³³, ¹³⁵) measured the old land's points; rows with `--old-eyes` (the fixed eyes of before #349) are unaffected by the points but not by the new land they now look over.

¹³⁸ **The new land on the Windows laptop, and the gate's flights over the ground again** (2026-12-21, i7-12650H / RTX 4060, Vulkan, on AC, nothing compiled for five minutes, no agents; thermal state not reported by the platform). Two runs of each, both in the rows.

- **The gate's thresholds and items are as they were. Only where three flights start moved.** They started at fixed heights (120, 400, 450) chosen on the old land, whose ground is at 16 at their column. On the new land (¹³⁷) it is at 125. The low flight was under it at every one of its frames, by 5 to 22 blocks, and reported 256 of 1,084 and 255 of 1,085 frames with a hole, the worst 15.1% and 15.6% of the screen. They now start as far over the ground as they always did: 104, 384 and 434 blocks (`flight::gate_flights`; on the old land the same starts to the bit). Over the ground every flight shows 0 holes, 0 flicker and 0 first load, twice.
- Low-flight numbers taken between #537 and this footnote do not count. High and down were over the ground, but nearer to it than on the old land.
- **The gate's eyes hold no voxel water**: 0 nodes with water at all four. With the water left out of the frame (a throwaway build, two runs alternating) the GPU time is within 0.007 ms, which therefore says nothing of what water costs (#341). CPU/frame is 0.004, 0.014, 0.011 and 0.012 ms more with it at the four eyes: a second write of the camera uniform a frame, whether water is in view or not, is the likely cause, not yet shown.
- The gate rows are from a build of `22ae428` with a switch for that comparison, left off.

¹³⁹ **#354, rivers in the blocks: the row is the lead's** (`--bench worldgen`, two runs on a quiet machine). What the crate's own example (`cargo run --release -p cubara-world --example river_cost`, 2026-12-22, on the head that merged main's speed train: one run inside the build lock, with other sessions' agents at work) says to expect, `docs/PHASE3_ARCHITECTURE.md` §12.20:

- **The column will not hold the issue's budget** (four times the #349 baseline). The example times the bench's own draw (200 of its batches of 100 random columns over the 32 km square): 36.1 µs a column (35.8 the day before), where the quiet baseline is 0.09. A column on land with no tile reads the river lines of the 64-block square that holds it, and random columns each fall in a square of their own; round a player the squares are kept, and a column asked again costs 0.41 to 0.45 µs beside a river.
- **Far patches** of quads 4, 8 and 16 (not the bench's levels): 6.18 / 14.3 / 16.4 ms at sea, 29.5 / 84.1 / 51.8 beside a brook, 33.4 / 71.3 / 55.1 over a wide river. The day before, on a head that also held the far patches' column memo (`perf/far-patches`, not in main): 5.07 / 9.91 / 18.1, 21.2 / 50.6 / 71.3 and 23.3 / 44.2 / 77.5.

¹⁴⁰ **The canyons in the game against main on the Windows laptop** (#348, PR 4c; 2026-12-23, 18:57 to 19:25, i7-12650H / RTX 4060, Vulkan, on AC, nothing compiled for five minutes, no agents; thermal state not reported by the platform). Main `aaef30c` and the branch at `53ceb2c`, in turn, two runs of each, both in the rows. What came after `53ceb2c` in the PR is a rule for saving, a test and a picture.

- **A frame costs what it did.** The four gate eyes draw the same nodes and stay within 2% of main, about what two runs of one build differ by. They see no canyon from near.
- **Making land costs more in two places.** A level-2 node takes 1.10 ms where it took 0.87, and a far patch of level 12 133 ms where it took 86. Levels 3 and 6 are the same. The slowest patches of level 9 take 2.0 s where they took 1.13: a canyon's walls are made once, by the first job that reads them. All of it is on worker threads.
- **The cold start of the maps is the same**: the first chunk after 0.71 to 0.74 s on four or six threads, everything after 3.35 to 3.42 s (main 3.31 to 3.39).
- **Between a canyon's walls** (`--bench flight --path canyon`, 2 runs, no main to compare with): mean 3.00 / 3.68 ms of work a frame, p99 14.9 / 15.3 (the gate's flights of ¹³⁸ had 3.4 to 5.6), 6 and 7 frames over 16.7 ms of 1,027 and 903, the longest 33.3 and 37.2. The far terrain's plan is the longest phase in most of them. On average 1.4 / 2.8% of the picture still loads, at worst 4.6 / 10.5%. One frame of the first run shows a hole, 0.000% of the picture, under a late swap; the second run shows none.

¹⁴¹ **The sky's colour behind every haze on the Windows laptop** (#368; 2026-12-23, 21:58 to 22:36, i7-12650H / RTX 4060, Vulkan, on AC at 97%, nothing compiled for five minutes, no agents; thermal state not reported by the platform). `768e9ae` against `db99b0d`, the same branch with the haze in the horizon's colour, in turn, two runs of each. Both have the canyons in the game.

- **Without an hour a frame costs up to 0.01 ms more on the GPU**: +0.008 in the valley, +0.010 at the pass, +0.004 at the peak, nothing in flight. The vertex hands on the haze's colour, which it did not before.
- **At 19:30, with the gradient, up to 0.02 ms more**: valley 0.184 / 0.187 ms (0.177 / 0.177 before), pass 0.235 / 0.242 (0.225 / 0.229), peak 0.270 / 0.273 (0.251 / 0.251), flight 0.102 / 0.101 (0.102 / 0.102). FPS 4,583 / 4,494, 3,710 / 3,626, 3,254 / 3,257 and 7,563 / 7,513, against 4,721 / 4,733, 3,790 / 3,818, 3,433 / 3,430 and 7,526 / 7,559.
- **The gradient itself** was measured earlier that evening: 0.010 to 0.015 ms on the GPU, on against off at the same hour.
- **The CPU's share goes both ways**, by up to 0.015 ms: more in the valley, less at the pass and the peak.
- The M3 is not measured.

¹⁴² **Between a canyon's walls, with the bound from a pyramid, on the Windows laptop** (#348; 2026-12-24, 00:41 to 01:07, i7-12650H / RTX 4060, Vulkan, on AC at 97%, nothing compiled for five minutes, no agents; thermal state not reported by the platform). Main `6f9054c` and `d628774`, in turn, two runs of each. What came after `d628774` is how the reading is written and tested; the count below was taken again with it and is the same.

- **What was slow.** For each far patch the plan asks how far a canyon lifts it, on the thread that draws, and read the canyon's whole lattice for a patch that holds it. One walk of the selection asks 841 patches at the narrow test canyon and 853 at the wide one: 6.9 and 7.7 ms in all. The plan walks twice in one frame at most.
- **From the maxima of its squares**: 0.24 ms at both, the same answers to the bit.
- **The flight** (`--bench flight --path canyon`):

| | Main, runs 1 / 2 | With the pyramid, runs 1 / 2 |
|---|---|---|
| Work a frame, mean | 3.06 / 3.30 ms | 2.04 / 1.95 ms |
| of which the far plan | 1.32 / 1.41 ms | 0.15 / 0.15 ms |
| Work p99 | 15.7 / 16.7 ms | 6.8 / 6.5 ms |
| Frames over 16.7 ms | 7 of 1,016 / 11 of 971 | 1 of 1,059 / 0 of 1,045 |
| Longest frame | 27.3 / 33.1 ms | 22.3 / 13.6 ms |
| Picture still loading, mean | 1.70 / 2.31% | 2.05 / 2.17% |

- **What is left**: up to 17 far patches are handed to the graphics card in one frame, 3.5 to 16.7 ms in the longest frames (#589).
- **Elsewhere a frame costs what it did**: the four gate eyes stay within 1.4%, and see no canyon from near.
- The M3 is not measured.

¹⁴³ **The quiet rows of the Mac on the new land** (2026-12-24, 08:34 to 09:48, Apple M3, 8 GB, Metal, on AC at 100%, no thermal warning recorded, nobody at the machine, no agents running and nothing compiled for a quarter of an hour before the first run). `55d3730e` is main with the canyons (#348), the hours of the day (#368), swimming (#343) and the look of running water (#347, L1 and L2); `64926875` is main just before that look. Everything ran twice, in turn.

- **The gate**: met at Low at all four eyes, all four runs. `--bench gate` tries High and Medium first; there the peak misses, as it did on 2026-12-16 (757 at Medium, 847 to 854 at Low). At Low it gained a fifth since then, with `09e1f41`'s far patches made cheaper and the new land under it, so the two are not the same picture.
- **Midnight against noon**: 0.7 to 1.7% at the three eyes that see land, 3.9% at the one that sees only sky and far land, where a frame is 0.24 ms.
- **Running water in the renderer**: 1.1% at an eye over open sea, which holds nothing that runs. That is what the wider vertex and the test in the shader cost everyone.
- **A column costs 37 µs where the old land took 0.09**: it now asks the maps, the rivers and the canyons. A chunk (0.05 ms) and a node (0.92 ms) ask them once for all their columns, and cost what they did at the median; their slowest hundredth, where a river or a wall is, went from 0.08 to 0.28 ms and from 1.4 to 3.3 ms. The far patches of level 6 and up cost four to eleven times as much, on the workers.
- **Between a canyon's walls** the Mac keeps up: no frame over 16.7 ms in 1,196, where the Windows laptop had up to one in a thousand (¹⁴²).
- `--bench 64` draws the whole region from above, 1,712 nodes at once: a load no player's eye has. It is here as the first row on this land.
- This backend gives no time of the graphics card's own (`n/a`), so the frame rates and the processor's time are all there is.

¹⁴⁴ **A strip's far patches cut from packed ones, and main at noon and at midnight, on the Windows laptop** (#589; 2026-12-24, i7-12650H / RTX 4060, Vulkan, on AC at 97%, nothing compiled, no agents; thermal state not reported by the platform). Two screens attached, the laptop's own and one of 5120x1440 at 120 Hz, the second on the RTX 4060. The flights and each first gate run: 03:36 to 04:01. The rest: 10:53 to 11:30, most likely with the screens off, each program kept off the efficiency cores from outside (see "How to record a run").

¹⁴⁶ **A fast flight while the far land answers a change of detail** (#492; 2026-12-24, i7-12650H / RTX 4060 Laptop, Vulkan,
a quiet machine). 12 s of `--bench flight` between a canyon's walls at 73 blocks/s. Main and the dissolve alone are one
run each; the two rows of this change are two runs each, both given. Taken on the land of #606, before the sky (#615)
and running water's look (#617) were in main, so they compare with each other and not with a later run. **Pending: the
rows of the Apple M3 and of the Linux laptop.** Runs of this flight have differed by up to a third.

- **The flight between a canyon's walls** (`--bench flight --path canyon`), before (`60ec5d7`) and after (`8660a8e`) in turn, three runs of each:

| | Before, runs 1 / 2 / 3 | After, runs 1 / 2 / 3 |
|---|---|---|
| Work a frame, mean | 1.92 / 1.96 / 2.03 ms | 1.92 / 1.94 / 1.99 ms |
| Work p99 | 6.0 / 6.0 / 7.6 ms | 5.4 / 5.6 / 6.1 ms |
| Work p99.9 | 14.6 / 12.4 / 12.0 ms | 10.6 / 8.6 / 10.3 ms |
| Longest frame | 18.9 / 23.6 / 17.1 ms | 11.3 / 17.7 / 12.1 ms |
| Frames over 16.7 ms, of about 1,055 | 2 / 2 / 1 | 0 / 1 / 0 |
| The frame that hands over 17 far patches | 9.90 / 18.33 / 12.34 ms | 6.69 / 7.64 / 5.86 ms |

- **The gate at noon and at midnight costs the same.** Main `eafaef1`, two runs of each in turn, noon against midnight: valley 4,596 / 4,585 FPS against 4,580 / 4,551, pass 3,708 / 3,786 against 3,782 / 3,817, peak 3,312 / 3,302 against 3,291 / 3,234, flight 7,640 / 7,663 against 7,646 / 7,672. On the GPU: 0.185 / 0.185 ms against 0.185 / 0.187, 0.237 / 0.234 against 0.233 / 0.230, 0.269 / 0.271 against 0.274 / 0.276, 0.102 / 0.102 against 0.102 / 0.102.
- **What the rock layers cost** (#570; off in the game), the `LAYERS:` line of `--bench worldgen` at `eafaef1`, two runs, without against with: a chunk 0.078 to 0.097 ms and 0.080 to 0.099; a node of level 1 +13% / +13%, of level 2 +6% / +6%, of level 3 +10% / +10%. At a canyon a chunk +0% / +0%, and the nodes 1 to 8% cheaper.
- **Runs thrown away**: the same measurements from 06:20 to 08:17 ran on the efficiency cores. One binary read 4,647 FPS in the valley at 03:51 and 3,081 at 06:24, and its work a frame in the canyon went from 4 to 20 ms.
- **Older rows of this laptop**: a gate row taken on those cores would read a CPU/frame about twice as high as its neighbours. None of the gate rows of 2026-12-21 to 2026-12-24 does.
- The M3 is not measured.

¹⁴⁵ **What the light of blocks costs a frame on the Mac** (#361; 2026-12-24, 13:32 to 14:26, Apple M3, 8 GB, Metal, on AC, quiet). `--bench gate` at 1920x1080, main `aeb15090` against `0eb051f0` (the light with main's running water not yet in it), two rounds each; frames a second.

- **With the light the Mac misses the gate at the peak at Low, by 0.7%** (993 where 1,000 is asked). Main had one frame in a thousand of room there (1,001). Taking that room back is a lane of its own.
- The other three eyes hold the gate at Low with the light.
- **The flight at Low fell to a quarter and is not understood yet**: the processor does the same work and draws the same triangles. At High it moved 1.6%. Measured again two days later¹⁴⁸ the same commit flew at 4,747 and 4,638: it was that hour, not the light. The peak at Low gave 1,018 and 1,014 then.

¹⁴⁷ **The gate's eyes moved with the mountains (#357, world version 18).** The rules that find them and the gate's numbers are as they were; the land under them is another. The highest ground of the gate's seed is a lone summit of 1,586 blocks now, and the eyes stand round it. So rows from before world version 18 are **not comparable** with rows after it at these eyes. No row belongs to this footnote: the first ones on this land are taken by the lead on quiet machines.

| Eye | Before (x, z, surface) | After (x, z, surface) |
|---|---|---|
| peak | -15,936, -2,688, 1,100 | 5,760, 6,861, 1,586 |
| second peak | -16,320, -6,080, 1,068 | -7,040, 5,120, 1,447 |
| valley | -11,783, -6,648, 511 | 7,788, 2,816, 201 |
| pass | -16,000, -2,624, 1,073 | 5,824, 6,784, 1,513 |
| flight | y = 3,000 | y = 3,077 |

¹⁴⁸ **The Mac on the land with mountains, on battery** (2026-12-26, 11:51 to 13:02, Apple M3, 8 GB, Metal, battery from 80% to 60%, Low Power Mode off, no thermal warning recorded, nobody at the machine, no agents running, nothing compiled for more than five minutes before the first run). `--bench gate` at 1920x1080, two rounds, in turn: main `a7969658`, then `0eb051f0` of 24 December as a control.

- **On battery the Mac is as fast as on AC.** The control at High: valley 1,441 / 1,445, pass 1,022 / 1,021, peak 993 / 986, flight 4,783 / 4,810, where it gave 1,399 / 1,407, 997 / 999, 967 / 964 and 4,500 / 4,575 on AC¹⁴⁵. Low: 1,535 / 1,543, 1,048 / 1,046, 1,018 / 1,014, 4,747 / 4,638.
- **Main and the control stand at other places**: the eyes moved with the mountains¹⁴⁷. So the difference between them is no price of the mountains, only what a player gets at the gate's points of either land.
- Far land is dearer than it was: from the flight's eye High draws 194 far patches where the control draws 134, with 65,487 far trees where it had 17,870, and the frame takes 0.32 ms where it took 0.21. The first far land takes 74 s of one thread where it took 29. Neither is near a limit in the game, where the workers share it; the second is worth a look when the land grows again.

¹⁴⁹ **The Mac with the woods of all lands, on battery** (#365; 2026-12-26, 21:55 to 22:18, Apple M3, 8 GB, Metal, battery from 22% to 18%, quiet but for one agent that wrote a few lines during each run). `--bench gate` at Low, 1920x1080, one run with `--biomes on` and one without. "Before" is the same land at `7c835c32`, with the lands switched on by hand for the measurement: the gate refused them then. Main is `a7969658`¹⁴⁸, the lands off.

- **What was slow, first: the near trees' haze.** Their fragment stage worked out fog, height haze and the sky's colour at every pixel, out of the frame's uniform. The voxels and the far terrain gave that up long ago, for the same reason⁶⁰; the trees had it still, and in open land with single oaks they cost a third of the frame. It is worked out at the corners of a face now.
- **Second, the far trees**: a frame handed over every one round the eye, those beside and behind it too, 13,818 in the valley where 2,551 are seen, and ran 32 corners for each. It hands over those in its view now, and a box's faces share its corners (`docs/PHASE3_ARCHITECTURE.md` §9.16). Far birches, giants and spruces, missing before, are drawn as well: 1,738 of the 2,135 far trees seen at the peak.
- **Third, the far side of the near trees**: half of a model's faces look away from the eye and were handed over all the same (§9.7).
- **The near trees by turns on one built scene** (`CUBARA_TRY`, five turns each, the middle one; FPS and ms a frame; triangles of near trees in the turns' last frame):

| | Peak | Triangles | Valley | Triangles |
|---|--:|--:|--:|--:|
| as before | 1,058, 0.945 ms | 31,968 | 1,334, 0.750 ms | 63,436 |
| the faces toward the eye alone | 1,069, 0.935 ms | 15,984 | 1,408, 0.710 ms | 31,862 |
| the haze at the corners alone | 1,571, 0.636 ms | 31,968 | 1,884, 0.531 ms | 63,436 |
| **the game: both** | **1,606, 0.623 ms** | 15,984 | **2,043, 0.489 ms** | 31,862 |
| no near trees at all | 1,695, 0.590 ms | 0 | 2,330, 0.429 ms | 0 |

- **So the near trees cost a tenth of what they did at the peak, and a fifth in the valley**: 0.033 ms where they took 0.355, and 0.060 where they took 0.321.
- **The far trees by turns**, an hour and a half before (`50d7100a`, battery 32%): as before 989 FPS at the peak and 1,141 in the valley; those in view alone 1,057 and 1,346; the shared corners alone 1,016 and 1,208; both 1,069 and 1,366. The gate gave 1,358, 1,567, 1,065 and 4,289 with the lands on then, and 1,781, 1,662, 1,088 and 4,452 with them off.
