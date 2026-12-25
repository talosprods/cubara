Still water held by a bank (issue 354, faults B and C; `docs/PHASE3_ARCHITECTURE.md` §12.32 on `fix/still-water-banks`): the same places before and after. No text in the pictures.

All on seed 2000, at noon, 1920 x 1080, radius 24. "Before" is main at `dbdb1bfc`, "after" is `fix/still-water-banks` at `224cb5f9`. Made with

`CUBARA_SHOT_SEED=2000 cargo run --release -- --screenshot <file> --eye X,Y,Z --look DX,DY,DZ --time 12:00 --radius 24`

The seed by the environment is not in either commit: both were built with the five lines of `d92c6412` (branch `shots/354-faults`, `crates/app/src/caves.rs`) on top, not committed. Nothing else differs from the two commits.

| File | Eye | Look | What is seen |
|---|---|---|---|
| `c-before.png`, `c-after.png` | -534123, 175, 1451190 | -1, 0.12, 0.1 | Fault C from the plain below, looking west at the cliff: a lake at level 216 over a river at 164. Before, lake water stands in the gap as a wall some 10 blocks wide down the whole cliff. After, columns of rock with earth on top fill the gap up to the lake's level; the water that is left is the river leaving the lake |
| `bank-before.png`, `bank-after.png` | -534335, 228, 1451170 | 0.1, -0.3, 1 | The same lake from 12 blocks over its water, looking north along the shore at the place where its river leaves. After, a tongue of grass level with the water, some 17 blocks wide and 30 long, lies where the lake ran up to the gap |
| `walk-before.png`, `walk-after.png` | -534322, 218.6, 1451190 | -0.27, -0.05, 1 | The same bank from a player's height on the shore, looking north |
| `shore-before.png`, `shore-after.png` | 497130, 293, 1688655 | 0, -0.3, 1 | Still water at level 283 with a river 5 blocks under it (the river's column 497130, 1688686), looking north along the river. Before, the river is a trench one or two blocks wide with walls of water, and a second trench rings a lower pool on the right. After, the water is one sheet and the river's bed lies under it |

Said plainly:

- **Fault C.** The wide wall of water is gone. What stands in the gap is not a rim but the cliff itself, built up to the lake's level: square columns of rock, each with one to three blocks of earth on top, of uneven depth, so the gap looks like a bundle of pillars. Not a tower and not a dike: nothing rises over the lake. Still there: one strip of water one block wide and some 28 blocks tall on the left of the gap, a stepped notch of water some 10 blocks deep on its right, and one block of water alone on a ledge about two thirds of the way down. That is the river falling from the lake to the plain with no waterfall built (fault A).
- **The bank from above and from a player's height.** It reads as a shore: flat grass level with the water, the same as the shore beside it. It is not a dike. Two things are odd. A dry pit some 6 blocks deep with walls of earth and rock lies in the tongue right at the lake, with one block of grass between it and the lake's water, where the lake had its deepest place before. And the river that leaves the lake lies in a second pit with walls of earth, 3 to 4 blocks under the grass, and ends against the cliff's edge.
- **The water at level 283.** None of the three places looked at here (497130, 1688686; 499747, 1686661; 486428, 1688784) got a bank. Each is a river running through the middle of wide still water, not along a shore, and after the change the river's trench has taken the still water's level: in a square of 700 blocks round each, no column of still water became ground, and every column of river water and of lower still water became water at 283. So these two pictures show the other half of the rule (still water takes the lower river in it), and the trench with its walls of water is gone.

Not looked for: a lake with a river along its shore where the bank is the strip of 6 blocks the design describes. The one bank pictured is the plug at fault C.
