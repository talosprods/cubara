Still water held by a bank (issue 354, faults B and C; `docs/PHASE3_ARCHITECTURE.md` §12.32; pull request 624): the same places before and after. No text in the pictures.

All on seed 2000, at noon, 1920 x 1080, radius 24, made with

`CUBARA_SHOT_SEED=2000 cargo run --release -- --screenshot <file> --eye X,Y,Z --look DX,DY,DZ --time 12:00 --radius 24`

The seed by the environment is in none of the commits: each was built with the five lines of `d92c6412` (branch `shots/354-faults`, `crates/app/src/caves.rs`) on top, not committed.

| Files | Before | After |
|---|---|---|
| `bank`, `walk`, `c` | main at `198bd67a` | `fix/still-water-banks` at `2e136f4f` |
| `shore` | main at `dbdb1bfc` | `fix/still-water-banks` at `224cb5f9`, the first form of the rule; not made again |

The islands (`b20f79e8`, world version 12) landed after `198bd67a` and are in neither picture. They do not touch these places.

| File | Eye | Look | What is seen |
|---|---|---|---|
| `bank` | -534335, 228, 1451170 | 0.1, -0.3, 1 | Fault C from 12 blocks over the lake (level 216), looking north along the shore to where its river leaves for the plain at 164 |
| `walk` | -534322, 218.6, 1451190 | -0.27, -0.05, 1 | The same from a player's height on the shore |
| `c` | -534123, 175, 1451190 | -1, 0.12, 0.1 | The same from the plain below, looking west at the cliff |
| `shore` | 497130, 293, 1688655 | 0, -0.3, 1 | Still water at 283 with a river 5 blocks under it |

The flaws first:

- **No waterfall.** The river leaves the lake through a gap of 3 blocks and stops at the cliff's edge as an upright face of water about 5 blocks tall (`walk`). The plain's river starts 52 blocks lower with nothing between them. That is fault A, not built.
- **From the plain (`c`) one thin strip of water hangs down the upper half of the gap**, some 28 blocks tall, with nothing under it. It hung there before too. Close by there is only the short face, so it seems to come from the coarser land that is drawn far away; that was not measured.
- **The outflow is much narrower than the river below**, 3 blocks against 21. From the shore it is easy to miss.
- **The bank has a squared, stepped outline** where it runs out into the lake.

What is better:

- **A shore, not a dike and not a pit.** The bank is flat grass level with the shore beside it, some 6 blocks out into the lake round the gap. The dry pit behind one block of grass is gone; there the lake is a lake again.
- **The wall of water** some 10 blocks wide down the whole cliff is gone; the gap is rock with earth on top.
- **The river no longer ends in a hole in the grass**: its water runs from the lake to the cliff's edge.

`shore` shows the other half of the rule: a basin's water takes the lower river in it, and the trench with its walls of water is gone.
