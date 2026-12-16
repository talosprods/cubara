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
