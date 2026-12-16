# Draft: a volcano in the prototype (#351, decision 4)

Status: a trial in `docs/worldgen/worldmap.rs`, switched on with `VOLC=x_km,y_km,R_km,k[,s]` (centre, radius, Hv = k R, `s` = in the
sea). Without it every output is unchanged: `worldmap test 1` is line for line the same as before (timings aside).
Commands: `b` (map), `v` (ground view), `ov` (overview), `vmeas` (numbers), `vgrid` (does the grid show), `vloc` (locality).

## What was built
- Cone: steepness `2 Hv (1 - rho) / R` inside the disc (levels 1 to 3), so the climb from the foot is `Hv (1 - rho)^2`; `rho` is the
  distance over a radius that varies ~14% with the direction (gradient noise on the unit vector, faded in over 0.3 R so the summit
  does not jump from cell to cell). The ground's own steepness fades in over the outer 30%.
- Area factor faded to 1 inside the disc (to 0 at 1.25 R). The streams then run down the flanks as gullies.
- A node sits exactly at the centre on levels 1 to 3 (else the lines of the level above pass under the summit).
- Crater: the level 1 node at the centre becomes a sink 2 x 0.09 Hv under the height its climb gave it; levels 2 and 3 inherit it.
- Island: the land field is lifted inside the disc (zero at the foot, falling away outside it); level 0 does not see it.
- Inside the disc the two rules "a river is never above the land beside it" and "a cut-down river takes its course down" are off.
- Not done: the own rock (hardness 1, no layers inside the disc). Pictures were made with `ROCK` off.

## Measured (seed 1; land at -103,13 km, sea at 40,-70 km; R 5 km, Hv 1,600)
Height above the foot against `Hv (1 - rho)^2`: rho 0.5: 376 against 400 (0.94, both); 0.3: 0.94; 0.7: 0.97-0.98; 0.2: 0.94;
rho 0.1 is 0.90 (land) and 0.93 (sea) with the crater. The shortfall is the random part of the edge costs (cheapest of many routes).
Crater (land / sea): floor 965 / 938; lowest rim 1211 / 1190, mean 1253 / 1218; depth (lowest rim - floor) 245 / 252; rim radius
0.105 R / 0.099 R. Water: 683 of 685 (land), 606 of 606 (sea) crater nodes drain to the sink; 0 wet nodes run out of the crater.
Grid (steps across a 32 block cell border against inside, blocks): rho 0-0.1: 0.37 / 0.43; 0.1-0.2: 0.68 / 0.37 (1.6% of borders over
3 blocks); 0.2-0.4: 0.61-0.64 / 0.33-0.37. So a faint grid is left on the flanks; before the fade of the edge noise it was 1.1 / 0.43 at the summit.

## What went wrong, and why (the finding)
- Locality: with the volcano on, level 2 needs margin 24 (was 16) and **level 3 needs 96 (was 16)**: at 16 about 9,300 of 53,000 nodes
  differ between two windows (up to 74 blocks), at 32 2,250, at 64 461, at 96 none (24 places). Level 1 is clean from 16.
  Cause: a long steady slope. A finer level's cheapest climb is lower than the coarser one's (more routes, random cost part), and
  with the same steepness on all levels the land beside a line ends under the line; the lowering rule then pulls the line down and
  the chain runs down the whole flank, to wherever the window ends. With the two rules off inside the disc, far lower lines still win by cheap routes.
- Tried and worse: random part of the cost 0 inside the disc, levels x1.0/1.04/1.08, noise on `s`, rules on: level 3 had 38,855 wrong at margin 16 and 8,575 at 96.
  Tried and worse: exact cost = height difference of the cone (flat lines: lateral steps cost nothing, so the rule flattens every line).
- Lines of the coarse level cut across a summit that is smaller than their spacing: a node at the centre on every level fixes that.
- The ground function (`column`) lost the valley of a line beyond 5 cells; in the disc it looks 13 cells out.

## Second variant: the cone as a known function (`VA=1`, added to `VOLC=...`)
The idea: the cone is `A(x, y) = Hv (1 - rho)^2` (same direction noise), minus a bowl of 0.36 Hv inside rho 0.09 (the crater). The
climb only works on what is left: the cost from u to v is the ordinary cost plus `max(0, A(v) - A(u))`; a line is interpolated as
`h - A` between its ends and `A` is put back at every point (`curve`); a node's mid height likewise. Both lowering rules stay on,
but compare `h - A` ("a river is never above the land beside it" in the rest, not in the cone). The area factor, the node at the
centre and the crater sink stay; the sink starts at the height the climb gave the centre (A already holds the bowl). The ordinary
steepness inside the disc is x0.3 (`VSM=-0.7`); the valley model of `column` uses x2.5 (`VSV=1.5`) and takes the line off the cone too.
Two more things had to go with it: no lakes inside 1.15 R (a lake caps the ground around it at its own level, which on a flank made
a flat plateau with a cliff at the edge of its box), and the window margins go back to the normal `[32, 24, 16->24, 24]`.

Measured, seed 1, land (-103,13) / sea (40,-70), R 5 km, Hv 1,600 (`vmeas`, `vloc`, `vstep`, `vrise`, `vcost`):
- Height above the foot against Hv (1-rho)^2: 0.99 at rho 0.1 to 0.5 (land), 1.01 to 1.02 (sea); 1.00 to 1.04 at 0.6 to 0.8.
  The first variant gave 0.94. Height at R/2: 396 (land) / 406 (sea) against 400.
- Locality (24 places): clean from margin 16 on levels 1 and 2; level 3 has 21 nodes off by at most 2.4 blocks at margin 16 and 20,
  none from 24. The first variant needed 96 on level 3 (9,295 wrong at 16, differences up to 74 blocks). Sea: clean from 16.
- Flank columns (rho 0.15 to 0.9) with a step of more than 4 blocks to a neighbour: 0.023% land, 0.022% sea; the first variant 0.185%
  (0.249% before the lake and valley fixes). No cliffs and no grid in the ground views.
- Crater: floor 1,071 / 1,008, lowest rim 1,383 / 1,334, depth 313 / 325 blocks, rim radius 0.083 R / 0.085 R.
- Most the ground rises above any place within 1,152 blocks (square): 815 / 819 blocks (a plain cone gives at most 737; the rim adds
  the rest); the first variant 810.
- Cost of a level 3 region (64 x 64 nodes, lower levels cached): 9 ms inside the disc against 8 ms 3 R away, since the window margin is
  16 to 24 again; the first variant 72 ms against 74 ms with margin 96.
- `worldmap test 1` without VOLC is line for line the same as before.

What is worse or still open:
- The flanks are smooth: the ordinary steepness had to drop to x0.3 to keep the height within 3% of A (x2.5 gave +12%), so there are
  almost no gullies, only the few streams. The "2 to 3 times plain land for the gullies" and "within 3% of the curve" pull against each other.
- A river still runs out of the crater: 1 wet node on land, 3 in the sea (the sea crater picture shows one). 111 to 137 of ~440 nodes inside the rim
  do not drain to the sink (the nodes near the rim are climbed from outside). Forbidding edges from outside into the bowl in the final
  run changed nothing measurable, so it was not kept.
- The crater wall shows faint plates where the climb fronts from the sink and from the rim meet, and a small pit at the sink.
- Level 0 does not see the cone; the own rock (item 4) is not done, as before.
