# Draft for PHASE3 section 12.5 and the table of 12.8: the rock, tried in the prototype (#519, step 1)

Status: a draft on branch `proto/519-rock`, for the lead. It is written from `docs/worldgen/worldmap.rs`, where the rock is
switched on with `ROCK=<mask>` (1 stack, 2 far tilt, 4 folds, 8 faults); `ROCK=13` is the proposal, with no variable it is
today's world, line for line. Nothing of it is in the engine. The pictures are in the lead's scratch folder (not in the repo):
`rock-overzicht.png` is the sheet, the rest is `rock-<what>-voor.png` / `-na.png`.

## 12.5 (draft): what was tried

One function used in three places. Rock is a stack of layers; `w = h - tilt(x, y)` is the height within the stack, `H(w)` the
hardness there, `R(w)` the sum of `dw / H` (a table, strictly rising, `O(log n)` both ways). A climb of cost `c` from height
`h` is `up(tilt, h, c) = max(h, tilt + Rinv(R(h - tilt) + c))`: in layer space it is today's climb, in blocks it is steep where
the rock is hard and flat where it is soft. It rises with `h`, so two climbs never cross and the search stays exact.

1. **The climb**, levels 2 and 3 only (levels 0 and 1 span the whole stack in one edge and are unchanged). Each half of an edge
   gets the tilt in the middle of that half; both halves are rounded once, as the sum is today. Shore start, the rule that a
   river is never above the land beside it, and the heights at the middle of an edge use the same `up`.
2. **The river's own profile** (`curve`, `part`, levels 2 and 3): the drop between the two ends is spread in `R` instead of by
   cost, so a river drops more where it crosses hard rock. Ends are exact.
3. **The column** (`column`): the plane through the nodes is fitted to their `R` values and turned back with the tilt of the
   column itself; the valley side is `up` from the river line. Ledges and cliffs come out sharp at the layer's own edge.

**The stack** (chosen, not derived): layers of 12 to 150 blocks, log-spread by hash of their index; a third soft (hardness
0.45 to 0.65), a third middling (0.8 to 1.2), a third hard (1.6 to 2.8); then scaled so that the mean of `1/H` over every ~600
blocks is 1 (peaks keep their height). **Tilt**: folds where ranges rose, `m * (0.3 + 0.7 * age) * (1300 * noise(7 km) + 450 *
noise(2.8 km))` along an axis warped by noise; the median dip in the ranges is 13 to 16 degrees, 90% under 21 to 25, 99% under 31.
**Faults**: lines of 12 to 45 km, a pure function of the 30 km cell they start in, bent by noise; the steepness is x 0.3 to 0.5
within 220 blocks (or 0.6 of a node), the tilt steps by 50 to 300 blocks across the line, fading to 0 at both ends and with
distance. (Faults are in `ROCK=13` and in all numbers below, but the pictures show them only where a line crosses the frame.)

## Why the far tilt is out (put this in 12.5 so that nobody puts it back)

A slow tilt of +-1,200 blocks over 150 km (bit 2) breaks the locality proof. Seed 3, level 2, `ROCK=3` (stack + far tilt):
wrong node heights at margin 12 / 16 / 20 / 24: 36 / 157 / 1 / 56 (of 51,230), not converging; with the far tilt scaled to 5%
the proof is clean, at 30% clean from 16 except 8 flow areas, at 100% erratic. With every hardness at 1 the same tilt changes
nothing, so it is the layers together with the tilt. What I think happens (inferred from that amplitude dependence, not traced
node by node): a tilt with one gradient over 100 km lets a soft layer run parallel to a long climb. A path whose gain keeps pace
with the rise of the layer stays inside the soft rock (hardness 0.45) for tens of kilometres and climbs at under half the cost,
so which route is cheapest depends on where it entered that layer, and that can lie far outside any margin; the window cuts the
conduit. Folds change dip direction every 3 to 7 km, so no conduit lasts and the proof holds. Whatever the tilt, a gradient that
stays the same over more than the margin (24 nodes = 6 km at level 2) is the thing to avoid.

## 12.8 (draft): the numbers

Three seeds (1000, 2000, 3000); the range is the strongest young range within 1,500 km of the origin, a 6 km square at 4
blocks, mountain columns only (range weight over 0.5), slope over 4 blocks.

| | seed 1 voor | seed 1 na | seed 2 voor | seed 2 na | seed 3 voor | seed 3 na |
|---|---|---|---|---|---|---|
| over 45 degrees | 6.2% | 18.9% | 0.1% | 13.8% | 0.0% | 11.9% |
| over 60 degrees | 0.0% | 6.6% | 0.0% | 2.6% | 0.0% | 1.4% |
| valley depth p10/50/90, blocks | 39/97/355 | 44/124/349 | 38/103/292 | 38/107/324 | 39/84/306 | 38/102/334 |
| ridge distance p10/50/90, blocks | 344/720/1752 | 396/980/2220 | 412/848/2004 | 400/860/2256 | 372/776/2360 | 376/1008/2356 |
| highest peak of the large map, blocks | 2299 | 2310 | 3270 | 3268 | 2075 | 1994 |

Honest reading: cliffs are many more (the 45 and 60 degree shares). The spread of ridge distance did **not** widen (p90/p10
5.1 to 5.6, 4.9 to 5.6, 6.3 to 6.3); the median ridge is 0 to 36% wider, and the valleys are 0 to 28% deeper at the median. What
changed is the character (benches, cliffs, broad dip slopes beside narrow ribs), not the spread of the numbers. Peaks stayed
within -4% to +0.5% (so the mean of `1/H` does what it was meant to). Plains hardly differ (the plain pair): the stack is flat
there and a plain climbs through a layer in kilometres; one plain in 50 showed a step of more than 1.5 blocks per 4.

Cost (one thread, `worldmap test`, a machine that was not quiet, so ratios only): level 2 region 9.8 to 14.0 ms, level 3 8.6 to
15.0 ms (+40 to +75%: the tilt reads `relief` at every node, twice; the engine would hold it per node). Level 0 and 1 unchanged
by construction. Block column 877 to 5,300 us per 16 x 16 tile (`relief` per column; per cell in the engine it would be near
today's), cell preparation 27 to 57 us (river lines are taken from 5 nodes away instead of 3, see below).

## Proofs (`worldmap test`)

- No rock (no variable): the whole `test` output is identical to the output before the change, line by line, except the timings and
  the new check below.
- **8 hardness one**: all layers 1, the whole rock code on, tilt and faults off, against no rock: level 2, 38,917 of 38,930 land
  nodes have the same height, the rest 1/256 block apart; level 3, 55,291 of 55,296, the rest 1/256 apart; 0 differ in the way
  down. (Not bit-identical: the float step `tilt + (h - tilt + c)` is off by 1e-13 on a few nodes. In integers it is exact.)
- Downhill (`ROCK=13`, all seeds): 0 uphill, 0 stuck, 0 loops at levels 1 to 3. Undercut: unchanged at level 1, 0 at levels 2 and 3.
  Blocks: 0 of 10,051 banks lower than the water (today 1), 12,800 border columns, 0 differ.
- **Locality needs more margin with rock** (`the_same_nodes_from_two_windows`): level 2 needs 20, not 16 (seed 2: 27 wrong
  heights at 16, 0 at 20); level 3 needs 20, not 16 (seed 1: 2 wrong at 16, 0 at 20). 24 holds on all three seeds. Level 0 and 1
  unchanged. That is about +17% area per region at levels 2 and 3.

## What did not work, and what surprised

- The flat stack alone (`ROCK=1`) changes little: with no tilt it is a monotone remap of the heights. The look comes from the folds.
- Soft layers make a river's valley wall reach further than a cell's context holds: the first version had axis-aligned steps in the
  ground along cell borders (a river line 100 blocks away was missing from one cell and present in the next). The engine's
  context must take river lines from further out (here 5 nodes instead of 3), or the softness must be bounded (floor 0.45).
- The far tilt (above).
- Ledges: columns that stand out of their neighbours by 2 blocks or more are 0.17 to 0.85% (today 0.01 to 0.18%); on slopes under
  0.35 they are 3 to 5 times as many, and one-column ledges of 2 blocks appear (320 in a km2 at the plain, 0 today). They are the
  layer edge, sharp by design, but in blocks they read as loose blocks on a slope.
- The tilt of a layer shifts heights at low levels too: the valley floor in the plain pair lies 19 blocks higher than before
  (69.5 against 50.7), and the gorge floor 16 lower; the mean of `1/H` keeps the peaks, not every path.
- Hard layers make near-vertical faces, which print black in the picture; the proportion (6.6% over 60 degrees at seed 1) is a
  look decision for the owner.

## For the engine, if the owner says yes

`ROCK=13` only; constants as above; level 2 and 3 margins 20; river lines in the column context from 5 nodes; tilt cached per node;
integer layer table `R` (the prototype uses floats and `powf`: the table must be built in integers or from fixed-point constants).
The hardness-one test above, the locality test at the new margins (each seen red with the far tilt switched on), and `--bench worldgen`.
