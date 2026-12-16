# Hand-over, 2026-12-16, 12:40: from the session on the Mac to the session on the Linux laptop

The owner is using the Mac now. Everything that ran there is committed and pushed; nothing runs on it any more. This branch is
only a letter: read it, copy what you need, and delete it when the work in it has landed. It is never merged.

Files here: `game.md` and `rivers.md` (the two lanes, written by the agents that did the work), `brief-game.md` and
`brief-rivers.md` (what they were asked), `rivers-tools/`, `game-probes/`, `game-walkshots.sh`, `land-ref.sh`, `record-main.sh`.
`$LEAD` in them is the Mac session's own notes directory (not on GitHub), `$REPO` your clone.

## Where everything stands

Main is 0808a2a (#530). The world of PHASE3 §12 is on main as maps and machinery (#524, #526, #529, #528); the game still
runs the old terrain until the game lane lands.

| What | Branch, head | State |
|---|---|---|
| Rock layers, [#531](https://github.com/talosprods/cubara/pull/531) | feat/519-rock, 6ad30f6 | Reviewed by me, sound. CI run 49780835734 in progress at 12:40. Contains main. |
| Water closes with depth, [#532](https://github.com/talosprods/cubara/pull/532) | fix/water-depth, 387abd6 | Reviewed by me, sound. Holds #531 (merged in on purpose, so one CI run covers both). New CI run since 12:38. |
| The game on the new maps (#350 part 3, #351) | feat/350-game-uses-maps, 2fae798 | No PR yet. Last commit is WIP. See `game.md`. |
| The water of the rivers as data (#353) | feat/353-river-water, 285383c | No PR yet. On top of feat/519-rock. Step 1 done, last commit is a draft test. See `rivers.md`. |
| Every screen equal, [#468](https://github.com/talosprods/cubara/pull/468) | fix/394-viewport | Waits for the owner (question 9 below). Do not touch. |

## Order of work

1. **Land #531** when all five checks are green. It contains main, so a plain squash merge is right.
2. **Land #532** right after it. Main's tree is then exactly that of 6ad30f6, which #532 already holds: record main in it without
   changing a byte (`record-main.sh fix/water-depth 6ad30f6`, or `UNDER=6ad30f6 land-ref.sh 532 fix/water-depth <its CI run>`,
   which does both) and squash. Its PR changes one golden, `seabed_through_shallow_water`, with the reason in the body.
   If one of the two fails CI: the six rock pins were checked on the Mac only, so look there first.
3. **The game lane** (`game.md`): A wire the helping mesh workers (the WIP commit compiles, `with_helpers` is never called yet),
   B the land field on a lattice for map levels 1 and 2, C the 45 red tests and the pins, once, with A and B in. Then D. Take
   #531 and #532 in by merging main after they have landed. The aim of A: the horizon stands 15.6 s after the start against
   6.9 s on main; the near ground is fine now (about 5 s in the window, it was 28 s).
   Windows: the cold-start times are from the M3; measure main and the branch on your machine before you compare.
4. **The rivers lane** (`rivers.md`, `brief-rivers.md`): run `worldgen::map` first (not seen green after step 1), then the property
   tests, the query, the picture, the PR; lakes and basins in a second PR.
   **Decided by me on the climate lattice** (`LATTICE_NODES`, from the agent's table): level 0 exact per node (1), level 1 at 4
   nodes, level 2 at 8, level 3 stays 16. At 8 nodes level 0 has a median error of 36% in a trunk river's water, and the trunk's
   width comes from that. A level 0 region may cost up to 40% more for it: there is one per thousand kilometres. Levels 1 to 3
   stay within +25%; if level 1 does not, take 8 there and say so.
5. After those: rivers in the blocks (#354), then the far terrain of them (#355).

Two lanes at a time is enough for one laptop. Both lanes ran on Sonnet agents with the brief, the status line every five minutes
and a review of every diff by the lead before landing.

## The merge rule

Merge head H only if H contains origin/main AND a commit with the same tree passed all five checks. After a squash, main's tree
equals that PR's tree. GitHub starts no checks for a PR that conflicts with main: record or merge main first. Never bless a
golden silently, never force-push, delete a branch only after its PR reads MERGED.

## Measured, not yet in BENCHMARKS.md (next free footnote: ¹³⁷)

On the M3, only when the Mac is free again: gate and worldgen on the game branch; a map region with and without rock
(`map_ranges time plain|rock`, target at most +35% on 81 / 14 / 5.8 / 5.9 ms for levels 0 to 3); the water pass with water in view
(one extra pass, about 25 MB a frame at 1080p). The gate at the new peak eye reads 757 / 760 FPS at Medium on the M3: not met.

## Questions that are the owner's (they hold nothing up; keep the defaults)

1 share of sea (proposed 45%); 2 river density; 3 where a world starts (proposed: flat land with the sea within a few km;
`CONTINENT_SEED_MIX` is provisional until then); 4 which ores in which rock; 5 type and number of volcanoes; 6 flowing water after the
rivers (proposed); 7 drop the tree budget of #392 (proposed yes); 8 interface size on a large screen; 9 #468, every screen equal
(proposed yes); 10 how often an inland sea; 11 that many cliffs in the rock layers, and whether one-column ledges are smoothed
(proposed yes); 12 blend the colour of a far quad (proposed yes, build only on their yes); 13 how much of the world is cold or hot.

## Known and parked

- A one-pixel dark line on flat grass, on main too: a hidden west side face at x = 64, z = -3, seen only exactly along the axis
  (`--screenshot f.png --stand 60,0 --look 1,-0.05,0 --size 1600x900`, row 764). A side face on a node border whose neighbour is
  solid, lifted into view by `CRACK_SEAL`. Not worth a lane now.
- CI: an Ubuntu job can fail on `apt-get update` (packages.microsoft.com answered 403 today). Run the failed job again.
