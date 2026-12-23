# Rock layers that wind through the ground: the prototype (step 1 of issue 570)

A stand-alone model in Python. The land in the pictures is made up (a plain, a range climbed through
the rock, a canyon in a lifted plain), not the game's maps; the range has no faults. Taken from the game to the
bit: the hash, the table of layers (thickness, hardness, `R`), the 2D noise and the folds of a range.
`Stack(1000)` gives the game's pinned numbers. Nothing in the repository was changed.

`core.py` is the rule, `scenes.py` the three grounds, `measure.py`, `heights.py` and `checks.py` the numbers,
`all.sh` makes everything again. `numbers_a.txt` and `numbers_b.txt` are the output behind this report.
Every number below is **measured in the prototype** unless it says **estimated**.

## The answer in short

The layers fold, stand upright, swell, thin out and end against others, thick beside thin. Three points of the
starting design had to change, or it would not have done what the owner asked:

1. A plain warp added to the height was replaced by **folding the place itself, step after step**.
2. Moving boundaries alone gave bands that were too thick and too even, so there are now **lenses**: thin layers
   inside a layer of today's table, of no thickness at all where the table shapes the ground.
3. Without a **slow rise and fall of the whole stack**, every world had ores at fixed heights after all.

## The starting design, point by point

| # | Point | Verdict |
|---|---|---|
| 1 | `s = y - tilt - W`, W from a coarse lattice, linear between corners, 1/256 block | **Kept; W is made differently.** At a corner the place is moved three times, each time by a vector of noise read where the step before left it. `W = y - (height after the steps)`. Each step is gentle, so layers bend and stretch and seldom break into closed rings, and three gentle steps stand a layer upright. A block still reads one value. Corners every 8 blocks: 0.4 to 0.5% of blocks in another layer than with corners every 4. Every 16: 1.7 to 2.3%, height off by up to 5 blocks. Use 8. |
| 1b | (new) the slow rise and fall | **Added.** Level layers over a whole world keep each rock at its own heights: in one world a rock's share per 500 blocks of height ran from 0.00 to 3.47 times its mean. A wave of 12,000 blocks, 4,200 high, brings that to 0.61 to 1.62. |
| 2 | W is 0 where the stack shapes the ground | **Kept, but by distance to the shaped surface**, not over all the land a canyon lifts, which would leave kilometres of flat layers. 0 within 24 blocks, whole 600 further. At 320 the change was too sudden: flat lids over bulbs. The slow wave comes in over 6,000. The moved boundaries and the lenses fade with the same factor, or cliff and band would part. Checked: of 123,000 blocks within 8 of shaped ground, 0 in another rock than the climb's own layer. |
| 3 | Boundaries moved by slow noise; highest layer whose boundary lies at or under the block | **Kept, cheaper.** A noise for each boundary would cost a lattice lookup each. Instead three slow noises for all, and each boundary mixes them with three hashed weights. They are read at the folded place, so a swelling follows its layer round a fold. Added: a layer under 2 blocks of the stack is left out, else its end is a dotted line. |
| 3b | (new) lenses | **Added.** One per about 32 blocks of a layer, at most 3, each two boundaries at the same height that open by 8 to 40 blocks where W is whole. At factor 0 they have no thickness, so the climb's table and pins do not move. |
| 4 | Pages without end; today's range as it is | **Kept.** A page is 26 layers and 1,424 blocks: one log-spread set of thicknesses that adds up to exactly the page, dealt in the page's own order. So no sum from a datum. About 107 boundaries a page with the lenses. |
| 5 | Rock from a shuffled deck | **Kept.** The deck goes by layer number, so today's table uses it too. Three layers in a row always differ (0 exceptions in 2,968), because where one is gone its neighbours touch. A page needs only its own deal and the raw deal of the page below. The lenses have a deck of their own, same cards. |
| 6 | The canyons' eight rocks, each to its nearest ore, new where none fits | **Kept, with three new blocks**, see the colours. |
| 7 | One candidate cluster a cell; blob along the layer, in the same layer | **Kept.** Cells of 16. "Along the layer" costs no direction: the blob measures distance plus the difference in `s`. Ore cannot leak: a block must have the cluster's own layer number. |
| 8 | Distance to the open in every direction, from a few columns | **Kept, asked once a cluster at its middle**, not once a block. A cluster is then whole and it costs far less. |
| 9, 10 | The seven ores, one rule for the block | Not tested here; nothing found against them. |
| 11 | Integers on the path to a block's id | **Kept.** Noise is f64 with only `+ - * /` and floor, rounded once at a corner. From there ints. |

## Parameters (all PROVISIONAL)

| What | Value |
|---|---|
| Fold steps: wavelength, amplitude | 800, 520; 800, 520; 300, 110 blocks |
| Slow rise and fall | 12,000, 4,200 (twice as long upward) |
| Lattice | 8 blocks |
| Boundaries move | at most 40 blocks, over 420 (four times as long across the layers) |
| Lenses | one per 32 blocks of layer, 8 to 40 thick |
| Left out | under 2 blocks |
| Fade | 0 within 24, whole at 624; the slow wave at 6,024 |
| Deck of 26 | iron 4, coal 4, copper 3, gold 2, power ore 2, diamond 2, emerald 1; brown, cream, tan, pale 2 each |
| Clusters | cell 16, 160 of 256 kept, radius 1.3 blocks at the surface to 3.9 at 512, times 0.75 to 1.25 |
| Growth | `r0 + (r1 - r0) * d * (1024 - d) / 512^2`, level from 512 |

Contact sheet `sheet_2000.png`: winding A is (1000, 380) twice and (300, 60); B is the table; C is (620, 500)
twice and (240, 105). Layers 1 has no lenses; 2 is the table; 3 has one per 16 blocks, 6 to 24 thick.

## Numbers

**Directions**, share of the area of all boundaries under a plain (60,000 places a world):

| World | Level, 0-30 degrees | Slanting, 30-60 | Upright, 60-90 | Upside down |
|---|---|---|---|---|
| 1000 | 26% | 45% | 29% | 7% |
| 2000 | 26% | 45% | 29% | 7% |
| 3000 | 26% | 45% | 30% | 7% |

**No rock prefers a height**: 16 bands of 500 blocks, from 5,000 below to 3,000 above, places over 640 km.
Lowest and highest band over the rock's own mean: 0.00 to 3.47 without the slow wave, 0.61 to 1.62 with it.
Chance alone gives a spread of about 0.04, so **what is left is real**. A wave of 16,000 and 6,000 gave 0.66 to
1.44 (two worlds, an earlier deck). It is a plain's number: near shaped rock the slow wave is absent, and only
the range's own folds and relief mix the heights.

**Layers end**: at a given place 26 to 29% of the layers the stack passes are missing. In a cut of 3,000 x 700
there are 94 to 141 layers and 96 to 156 pieces that begin and end inside it; middle length 228 to 278 blocks,
one in ten over 494 to 694. Straight down, a layer is 9 to 14 blocks thick in the middle, one in ten under 3,
one in ten over 30 to 47, the thickest 391.

**Ore by distance to the open**, three worlds:

| Blocks to the open | Plain: of all rock | Plain: of rock that has ore | Canyon: of all rock | Canyon: of rock that has ore |
|---|---|---|---|---|
| 0-16 | 0.11% | 0.14% | 0.17% | 0.19% |
| 16-64 | 0.17% | 0.20% | 0.10% | 0.11% |
| 64-128 | 0.27% | 0.39% | 0.24% | 0.39% |
| 128-256 | 0.59% | 0.94% | 1.02% | 1.18% |
| 256-384 | 1.24% | 1.66% | 1.06% | 1.73% |
| 384-512 | 1.33% | 1.80% | 0.88% | 2.14% |
| 512-700 | 1.29% | 1.82% | 1.13% | 1.89% |
| 700-1,500 | 1.96% | 2.28% | - | - |

The radius is constant past 512; what still moves there is which layers the sample hit (the canyon's sample is
small near the surface: 1,171 blocks in the first row). Today's iron is about 1% of the stone under y 40.
A canyon's bare face shows 0.02 to 0.12% ore, in clusters of radius at most 1.7.

**The distance from a few columns**, against every column within 512 (canyon): the 129 columns of the prototype
read too far by 2 blocks in the middle and 33 at one in ten; 49 columns 5 and 62; 33 columns 9 and 81. With 49 the
radius is at most 0.5 block too large. **49 is enough.**

**A staircase down** from 200 places on a plain, one down and one on, three blocks a step, all faces seen, stone
pick, 34 ticks of 1/60 s a block (from the game's data). Digging alone, no walking, and the player never turns
to follow a layer. 1,000 steps are 28.3 minutes.

| Ore | Its rock: middle | Its rock: 9 of 10 | The ore: middle | Not met in 1,000 steps | Ore blocks seen in 1,000 steps |
|---|---|---|---|---|---|
| Iron | 2.2 min | 10.0 | 14.8 min | 22% | 31 |
| Coal | 2.5 | 12.1 | 20.1 | 33% | 24 |
| Copper | 3.7 | 15.4 | 22.3 | 38% | 20 |
| Power ore | 5.1 | 19.6 | 23.4 | 44% | 20 |
| Diamond | 3.9 | 15.9 | 24.0 | 41% | 18 |
| Gold | 3.5 | 16.1 | 25.1 | 45% | 14 |
| Emerald | 9.4 | 27.7 | over 28.3 | 76% | 5 |

The first ore of any kind comes after 5.5 minutes (middle). All seven within 1,000 steps: 1% of places. So a
layer is met soon and its ore late, which is the reason to turn and follow it. How much following gives was not
measured; **estimated** from the shares above, a tunnel of 1 x 2 that sees 8 blocks a step meets about 145 ore
blocks a kilometre in a layer 500 or more from the surface, and about 15 within 60 of it.

## Cost (estimated; nothing was timed in Rust)

Counted for a chunk of 16 x 16 x 16:

- **Corners**: 27 when a chunk makes its own, 8 when shared. Each asks 13 noises in 3D, 104 hashes. About 0.4 us
  a corner, so 3 to 11 us a chunk.
- **A block**: one cell of the lattice, five values mixed (additions along a row), one search, then 4.1 to 4.3
  boundaries looked at (measured), each three multiplications. About 10 to 15 ns, 40 to 60 us a chunk.
- **Clusters**: about 4 candidates reach a chunk, about 2 carry ore, each one place and 49 to 129 columns of
  ground. 2 to 25 us, depending on what a column costs there.

**Together 45 to 95 us a chunk of solid rock. A whole chunk costs 50 to 60 us today** (the repository's bench),
part of which is the ore noise this replaces. So a naive version can double a chunk of rock and step 2 has to use a
lever: 37 to 39% of the cells of 8 lie in one layer whole (measured) and need no search per block; in the others the
corners give the few boundaries that can occur, once a cell. A far cell asks one place, not eight blocks.

## The colours

- New blocks: **black** (72, 70, 76) for coal, **yellow** (226, 178, 62) for gold, **white-blue** (206, 222, 230)
  for diamond. None of the eight is near those (39 or more in Lab; under about 15 is hard to tell apart in a mine).
- Copper is orange `rock_4`, iron terracotta `rock_2`, the power ore dark red `rock_3`, emerald sage `rock_1`.
- **Too alike**: `rock_6` and `rock_8` (11, both without ore, harmless) and **`rock_3` and `rock_5` (12): the
  power ore's rock and an empty one.** Leave `rock_5` out of the deck, or make `rock_3` redder. Next are copper's and
  iron's rocks (17).

## Flaws that remain

1. **A cliff shows nearly straight bands.** Winding is 0 where the stack shapes the ground, and that is where a
   player sees the most rock. `view_canyon_2000.png` is the rule as designed. `view_canyon_wavy_2000.png` lets the
   rock of a canyon rise and fall about 70 blocks (2D, over 520 blocks), and the wall climbs that same tilt, so
   cliff and band stay together. Not proved against §12.15's locality.
2. In a range and beside a canyon layers stay calm for some hundreds of blocks. Lenses are absent there, so layers
   near a cliff do not end, and one can be 145 blocks thick (a whole mountain in one colour, world 1000).
3. A height preference of 0.61 to 1.62 is left, more near shaped land.
4. Level cuts are blobbier than vertical ones, `level_3000.png` most: a level plane through a fold is a ring.
5. In squeezed places a layer is one block thin and can break into a dotted line for some tens of blocks.
6. Under a thin cover of soil a plain shows nothing. Layers show in cliffs, river banks and pits.
7. Mountains in the pictures are my own ground: do not judge their shape.

## What step 2 should code

1. `Stack`: keep the table to the bit. Add pages of 26 layers and 1,424 blocks under and above it; `deal(layer)`
   from the deck; the lenses as pairs of boundaries with an opening; three weights a boundary from its hash, their
   sizes adding up to 1,024. A page is made once and shared.
2. `noise3` beside `gradient_noise`: twelve edge gradients, the same fade, `+ - * /` and floor only.
3. A corner every 8 blocks holds five ints: `W`, `F1`, `F2`, `F3`, `f`. With `f` and `g` (0 to 256) the fades of
   winding and slow wave: `W = (fold * f >> 8) + (roll * g >> 8)`, `Fi = (noise * f) >> 8`.
4. A block: `s = 256 y - tilt - W`, the sum over the cell in ints, half up. Boundary `k` lies at
   `B[k] + (open[k] * f >> 8) + (((c1 F1 + c2 F2 + c3 F3) >> 10) * 10240 >> 10)`. Start at the highest `k` with
   `B[k] <= s + (reach * f >> 8) + 512`, go down to the first boundary at or under `s` whose layer is at least 512
   thick there, against the lowest boundary passed (a layer left out does not count as passed).
5. The distance to shaped ground. A range: the lowest ground within 96 blocks of the corners of a lattice of 64,
   smoothed by a quadratic spline, which never lies above the ground. A canyon: sideways from the furthest a wall can
   reach, down from its floor. **Open for step 2:** at the edge of a range the fade must run out with the range's
   own weight; the prototype has no such edge.
6. The rule needs no cache of its own beyond corners and pages; every part is a pure function of seed and place.
7. Tests: those of the issue. For `no_rock_prefers_a_height` "the deck's share" cannot be exact per band in one
   world: ask 0.5 to 1.8 of the mean over at least 600 km, and see it red with the slow wave off (it falls to 0.00).
   For `layers_run_every_way` ask at least 15% each. Add: at factor 0 the layer is the climb's own.
