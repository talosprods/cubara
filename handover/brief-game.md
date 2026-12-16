# Brief: #350 part 3 (with #351's ranges): the game uses the maps

Lane name: **game**. Status file: lead/scratch/status/game.md. First `common.md` in this directory, then this.

## The goal, in one line

The owner starts the game and stands in the new world: continents, coasts, plains, mountain ranges, plateaus, in the real engine.
He has only seen it as trial pictures so far. **What counts in the morning (06:45): screenshots from the real engine and a clean,
pushed branch.** You will not finish the whole PR tonight and nobody expects it; it goes on after that, by you.

## Where

Worktree `.claude/worktrees/w380` (its branch, #525, is finished; leave that branch alone). There:
`git switch -c feat/350-game-uses-maps` from 7d98523 (#525, holds #524), then merge `origin/feat/350-maps-machinery` (part 2: `Maps`,
`View`, `ready`, `make_next`, `wanted`, `surface_bound`). Part 2 is still being finished by the climb lane, the ranges by the ranges lane
(`origin/feat/351-ranges`: `RangeSteepness`). Merge each of them **once more** when its PR opens (the lead tells you), not in between.
Read before you write: issue #350 (decisions 3 to 8, 10, 11), PHASE3 sections 12.1 to 12.4, 12.7, 9.2, 9.3, 9.28, 9.30, and
`worldgen/map/maps.rs`, `ground.rs`, `worldgen/mod.rs`, `far.rs`.

## Decisions (the lead's; the issue is updated with them)

1. **One change of the world, not two.** This PR puts part 2's ground *and* #351's ranges and plateaus into the game: one
   `WORLDGEN_VERSION` bump, one set of goldens. Today's hills and `MOUNTAIN_*` leave with it. Until the ranges are merged you work with
   plain land.
2. **The surface** is `SEA_LEVEL + floor(ground / 256)` with `ground` from `Maps`; everything else in `WorldGen` (caves, trees, ores,
   layers, water) keeps its rules relative to the surface and to `SEA_LEVEL`. Water as today: a column below sea level is filled to it,
   also in a closed basin (the basin's own water is #353's; a provisional look). Materials unchanged (decision 7).
3. **No lock per column.** A loop over columns takes one `View` for its area and reads that: a chunk, a node, a far patch, the trees near a
   chunk. Single questions (physics, a ray) may use `Maps::ground`. Budget against the M3 baseline of `--bench worldgen`: column at most 2x,
   far patches at level 6 and up not slower. Say what you expect; the lead measures.
4. **The far terrain's tops and the footprint function are one function** (Rule 5): a quad of width `q` reads `ground_lod(q)`. Section 9.2's test
   gets the tolerance q/16 (90%) and q/8 (99%) at the two switches q = 512 and 2,048 **only**; everywhere else it stays exact.
5. **Workers.** A chunk, node or patch whose regions are not made is *not started* (`ready(min, max, q)`), exactly as a node whose mesh is not
   made: its parent stays drawn. No new threads: a mesh or far worker first asks `make_next(&wanted)`. `wanted` is worked out when the eye
   crosses a level-3 region, not every frame. Nothing on the render thread ever makes a region or waits for one.
6. **The tick never waits either.** The regions under the player come first in `wanted`, so physics finds them made. Count it: a counter in `Maps` of
   regions made by someone who was not in `make_next`; after the cold start it stays 0 in a flight (a test). A spawn or a teleport may make
   them in place: that is a loading moment. The dedicated server has no workers and makes them in place (about 10 ms per 2 km, 0.2 s per 1,000 km);
   leave that, write it in the PR.
7. **Bounds.** `is_certainly_sky` and `far::patch_box` per area from `surface_bound`; `surface_range()` only for `select`'s roots. For a patch whose
   regions are not made the selection uses the range it knows (as `error_of` returns `None` today); never make a region to answer it.
8. **Spawn.** `world_spawn`: square rings of 256 blocks out to 65,536, in a fixed order, for a column at least 2 above `SEA_LEVEL`, then today's
   64-block search around it. Measured by the lead on 6,000 seeds: none without land in that reach; the coast is at 12 km (median), 33 km
   (90%), 84 km at most. Test `spawn_is_on_land`, 200 seeds.
9. **`CONTINENT_SEED_MIX`** (applied where `WorldGen` makes its `Maps`, so the maps' own pins do not move): chosen so that for the default seed the origin is
   dry, the coast lies within 16 km **and** there are mountains in view (at least 600 blocks above the start within 25 km: the meaning of
   `a_new_world_starts_in_the_hills_with_mountains_in_view`, which stays); for every other seed a test uses the origin is dry. Choose it after the ranges are
   in. The search program goes in the PR text.
10. **Tests find their places by rule** (the gate eyes since #523, `toward_peak`, `mountain_pixels`). When a place moves, check that the test still shows
    what it is about; fix the rule, never the assertion.
11. **Debug builds.** Making regions is 10 to 20 times slower without optimisation, and hundreds of tests make a world. Measure one test before and after;
    if it hurts, give `cubara-world` `opt-level = 3` in the dev profile (debug assertions and overflow checks stay on) and say what it costs in build time.
12. **Goldens last**, once, in labelled commits, after the lead has looked at old and new side by side. No bless before that.

## Order

1. `surface_height` from `Maps`, nothing else: does the game start, do the trees stand, is the sea there? Commit, push.
2. **Screenshots** with `--screenshot` (through gpu-serial), 1600 x 900, in lead/scratch/frames-1216/: `wereld-start.png` (the spawn, eye height),
   `wereld-kust.png` (a beach along the sea), `wereld-hoog.png` (from about 1,500 blocks, looking over land and sea), and as soon as the ranges are merged
   `wereld-bergen.png` (from a plain toward a young range, 10 to 20 km) and `wereld-dal.png` (in a valley between mountains). Look at each yourself; what looks
   wrong is worth more than what looks good: write it down. Tell the lead as soon as the first three are there.
3. Views instead of locks (3), the far terrain (4), bounds (7), workers (5, 6), spawn and mix (8, 9), then the tests.
4. The proofs below, the goldens, the PR.

Merge the ranges as soon as that PR is open (the lead tells you), also if you are in the middle of 3: commit first.

## Proofs for the PR (not all tonight)

- The slow-machine flight (x10) with region making slowed as well: no hole, no flicker (issue decision 11).
- A flight toward a young range, and one down from 3,000 blocks (there the voxels' box has its floor in the mountain: §9.28 "not measured"): nothing shifts
  at the two switches, no hole.
- `--bench reload --overlap` at 1500, 5000 and 20000 against #525's numbers (§9.30).
- `the_tick_never_makes_a_region_in_flight`, `spawn_is_on_land`, `surface_bound` really used (a mountain is never cut off: seen red with the bound halved).
- The mutation table. The bench commands for the lead.

## Not yours

Rivers and their water (#353, #354), rock layers (#519), volcanoes, materials by height or climate, the goldens' look. #385 is no longer a block before this
(measured; see the issue): only ROADMAP.md's order line changes.
