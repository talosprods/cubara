# Lane `rivers`: the water of the rivers as data (#353)

Read first, fully: `common.md` beside this file, then issue #353 (`gh issue view 353 --repo talosprods/cubara`; its Design
decisions bind), PHASE3 §12.1, §12.3, §12.6, §12.8, §12.9, §12.11, §12.13, §12.15, §12.16, and the prototype
`docs/worldgen/worldmap.rs` (`water`, `compute`, `curve`, `river_w`, the constants on lines 40 to 50).

**Worktree:** `.claude/worktrees/rock`. Make the branch `feat/353-river-water` from `feat/519-rock` (6ad30f6, PR #531, which
contains main). Status file: `lead/scratch/status/rivers.md`.

## What the owner gets from this

The rivers of the world they chose on 2026-12-15: one line that always goes down, winds, reaches the sea, a lake or a basin,
is wide where much water comes together and dries up in a desert. This lane makes the data and the query; the next one
(#354) cuts the beds into the blocks and fills them. So the query has to be good enough to build on, and fast.

## What is already there

- `worldgen/map/`: the climb on four levels. Every node has its height (integer key), receiver, upstream area, steepness.
- `river_line.rs`: the line of a river, from the middle of one edge to the middle of the next, with a height at every point.
  **That is THE line.** The finer level climbs from it, so the query returns these same points. Do not make a second curve;
  decision 5's open question (node to node or middle to middle) is answered by this: middle to middle. Say so in the PR.
- `climate.rs` (#361): humidity, temperature, the rain shadow (reads map level 0 only).
- `maps.rs`: the one cache, the background workers, margins. No second cache.
- `ground.rs`, top comment: map level 3 keeps only the ground today, because all its river data would be 230 MB.

## Design, decided by the lead

1. **Water is a value beside the region, not inside its bytes.** The heights do not move: every existing region pin must pass
   unchanged, and that is the proof. Water gets pins of its own.
2. **Made in the same pass that sums the area**, with the same margins: area x runoff down the tree, less the loss in dry land
   (decision 3 of the issue). A child node on its parent's line takes the parent's water there, as it takes its area.
3. **The climate per node is too dear** (about 1.5 µs against a region budget of +25%, so about 0.1 µs a node). Take humidity,
   base temperature and aridity on a lattice of 16 nodes, aligned to the world, and mix between the corners; the part that
   follows from height is per node. One definition, whatever window asks. The rock lane did this with its folds
   (`fold_at`, `fold_mix` in `maps.rs`). Show what the lattice changes against the exact value.
4. **Kept per region: a list of river nodes only** (wet, or a dry bed), compact, on all four levels. By my reckoning one node
   in eight on map level 3: some 500 a region, 24 bytes each, about 12 KB. Count it and report the MB of a full view.
5. **Widths, flow, drops** as decisions 4 and 5 of the issue. **Decision 12** (less than one block above the sea is drawn at sea
   level) belongs to the query.
6. `Hydro::near(x, z, radius)` and `near_lod`: no allocation per piece where it can be helped, at most 2 µs median with a
   warm cache. The caller in #354 is a tile of a chunk or node, so also give it an area form (`min`, `max`), the way
   `View::tile` is for the ground.
7. The density (`QSTART`) and the desert numbers stay the prototype's, marked PROVISIONAL: they are the owner's questions.

## Steps, each committed and pushed

1. Port `water` from the prototype for plain land, without lakes. Compare with the prototype on its three seeds: water per
   river node, rivers started, dried up. Differences get a cause, as the rock lane did (`lead/scratch/climb/compare_rock.py`).
2. The property tests of the issue that need no lakes: `every_river_runs_down`, `every_river_ends_in_the_sea_or_a_basin`,
   `a_dried_up_river_does_not_start_again`, `a_finer_level_never_undercuts_its_parent` (zero is the requirement; where it is
   not zero, find the cause), `rain_makes_rivers`, the two-window test with water in it. Run them with and without rock.
3. The query, with `the_network_is_the_same_from_any_vantage_point` and `two_regions_give_the_same_water_at_a_river_mouth`.
4. `water_is_never_far`: report the number, do not tune for it.
5. A picture: the map from above at 64 km and at 8 km with the rivers drawn at their width and dry beds in another colour,
   beside the prototype's picture of the same place: `lead/scratch/frames-1216/rivieren-engine.png`. Look at it yourself, and
   ask `lead/gemini-look` what is wrong with it.
6. Defects injected (the issue's last test line), the design doc as §12.17, the PR against main, "Part of #353". It contains
   feat/519-rock until #531 has landed; the lead records main in it then.
7. Then, in a second PR on top: **lakes and basin levels** (decision 6). They change the climb, so they go behind a switch the
   way the rock does (`with_rock`), and the plain world stays bit for bit.

The map workers cost what they cost at start-up: the game lane is fighting for every millisecond there. Count the time of a
region with and without water (an example is enough), and say it in the PR. The lead runs the bench.

Tests: a world test of more than ten seconds in debug is cut to fewer places. A run that breaks your files on purpose blocks
your worktree until it ends: start it only when nothing is left to build.
