# The land as the owner decided it (#569): the design before building

Written 2026-12-23 against `main` at `09861ae` (`WORLDGEN_VERSION` 6), the branch
`feat/353-lakes-on` (basin levels, `lake_chance`) and `docs/BIOMES.md` on `design/biomes`.
It follows the issue's nine design decisions and `docs/PHASE3_ARCHITECTURE.md` §12.22. Where a
measurement of this design says something else than the issue expected, it says so in place.
Marks: **[M]** measured for this design (probes outside the repository, §11), **[R]** read in
the repository, **[E]** estimated, not measured.

## 1. In one page

1. **The sea is one constant and one new term.** `SEA_BIAS` goes from 0.045 to about 0.39 and
   the field loses *arms*: broad gulfs of sea, 220 km long in their bends, that reach up to
   about 100 km into a continent and end bluntly. Sea share 27.5%, measured over 8 seeds of
   2,048 km, not over the 512 km squares of today's test, which hold 3.6 points more sea than the
   world does [M].
2. **Land in sight is judged by height, not by distance alone**, and islands fill what the
   coasts leave: one candidate in every cell of 8 km of open sea, steep enough to show.
3. **The climb makes pans, the climate fills them.** Lakes and basins keep their place, shape
   and id whatever the climate; one rule of water against evaporation says full lake, small
   lake or dry pan, from the humidity the rivers already read (`ClimateView`, §12.16). There are
   many more pans than today's lakes. No second humidity, and a test that proves the heights
   do not move with the climate.
4. **A range already has a way up everywhere; what has to be held down is the walls**, because
   this design puts the rock into the climb. The tables `OLD` and `YOUNG` stay, the stack the
   maps climb with gets a lower top for its hard layers than a canyon's walls keep, a
   pass field lowers a young range to an old one's slopes at intervals, and plain land gets
   hillier. A large river's mouth gets a flat delta, given to the biomes as `delta_at`.
5. **One `WORLDGEN_VERSION` step, shared with the climate of `BIOMES.md` step 2.** Everything
   lands behind one switch of rules (`LandRules`), so that today's pins stay untouched until
   the last pull request and prove that nothing else moved.

## 2. What stands today [M]

| | Today | Wanted |
|---|---|---|
| Sea, 8 seeds x 4,096 km | 45.1% (44.4 to 46.0) | 25 to 30% |
| Sea, the test's 8 squares of 512 km | 48.7% (37 to 55) | the squares are not the world |
| Sea to the nearest land, median / p99 / worst | 31 / 114 / 200 km | land in sight in three minutes |
| Sea with land within 3,488 blocks | 5 to 6% | |
| Sea with land *in sight* (rule of §4) | 42 to 51% | 100% |
| Lakes of map level 0 that hold water | 0.02 to 0.04% of the land; 16 to 28 in 1,049 x 1,049 km | follows the humidity |
| Lakes by humidity class | no relation; 1 dry of 16 to 28 | dry land dry, wet land wet |
| Land that rises under 24 blocks within 2 km | 38 to 44% | "most of it hills or mountains" |
| Land in a range | 11 to 20% | |
| Young range, no rock (the game): over 45 / 60 degrees | 0.3 to 1.1% / 0.0% | |
| Young range, with rock: over 45 / 60 degrees | 7.7 to 18.5% / 2.7 to 4.7% | fewer walls |
| Blocks to take away on the best way to a range's top | 0, young and old, with and without rock | a few now and then |
| A region of map level 0 / 1 / 2 / 3 (water in, CPU time) | 311 / 37 / 17 / 21 ms | inside §6's budgets |

Two readings matter for what follows. **The game has no walls today**: its maps are made
without rock, and a young range is slopes of 40 degrees. The owner's "fewer vertical walls"
answers the rock's pictures (§12.15), so it binds the step that puts the rock into the climb:
step 5 of this design (§6.2). And **lakes
are far rarer than the constant suggests**: `LAKE_CHANCE` 0.10 on map level 0 ends as one node
in a hundred, because a lake also needs four cells of catchment, gentle land and 24 km to the
coast.

## 3. The sea: share and arms

### 3.1 What changes in the field

`LandField` (`map/land.rs`) keeps its eleven octaves. Two things change, both in
`sample_with`:

```
c = base(q) + SEA_BIAS - ARM_DEPTH * arm(q)        then inland seas, then islands (§4)

arm(q)  = mask(q) * ease(clamp01((1 - |n(q')| / w(q)) / 0.55))
q'      = q bent by 77 km at a wavelength of 198 km             (two noise reads)
n       = noise(q' / 220 km) + 0.35 * noise(q' / 81 km)         (two)
w       = ARM_WIDTH * (0.25 + 2 u^2), u from a noise of 176 km  (one)
mask    = clamp01(1.5 * noise(q / 484 km) + 0.55)               (one)
```

`ARM_DEPTH` 0.9, `ARM_KM` 220, `ARM_WIDTH` 0.24, all in `provisional.rs`. Only `+ - * /`,
`floor`, `abs`, min and max, as §12.3 item 5 asks.

- An arm lies along the zero line of `n`: a long curve that winds. `w` makes it a strait in
  one place and a basin of 80 km in another. `mask` leaves a third of the world without arms.
- The field rises by about 1 in 130 km inland [R], so a depth of 0.9 lets an arm reach about
  100 km into a continent and no further: the middle of a continent is untouched, as decision 3
  asks.
- **The head is blunt.** `ease` is flat over the inner 45% of the arm's width, so where the
  land gets too high the arm stops at a width, like a gulf, and not as a hair. The first shape
  tried (depth falling off to the edge) ended every arm in a thread of sea some hundred metres
  wide: that is what a parent's river would cross.

The issue's decision 3 proposed a term of 30 to 120 km that is strong near the coast. **Tried,
and it does not wind [M]**: at amplitudes of 0.18 to 1.1 it makes bays and loose seas, because
the base field already holds those wavelengths (octaves of 130, 65 and 32 km); the coast's
length stays 14 to 17 km per 1,000 km² of land. A stronger bend of the field (50 to 80 km)
curls the coast and leaves the continents as closed as before. The arms are the one variant
that brings sea *into* the land:

| 8 seeds x 512 km, sea 27.5% | Coast, km per 1,000 km² land | Land to sea, median | Sea to land, median / p99 | Sea within 10 km of land |
|---|--:|--:|--:|--:|
| As built (48.7% sea here) | 24.0 | 32 km | 31 / 114 km | 20% |
| Only the constant moved | 13.6 | 49 km | 19 / 62 km | 29% |
| Decision 3's term, 0.5 at 100 km | 15.3 | 43 km | 17 / 55 km | 34% |
| **Arms (built)** | **19.3** | **41 km** | **13 / 52 km** | **42%** |
| Arms of 160 km | 21.0 | 36 km | 13 / 51 km | 43% |

Moving the constant alone gives him the opposite of what he asked: half the land then lies
more than 49 km from any sea.

### 3.2 The share, and how it is measured

`SEA_BIAS` is found once, by bisection in the probe, and written down; the test then holds it.

| Field | Constant for 25% / 27.5% / 30% sea (8 seeds x 4,096 km) | By seed at 27.5% |
|---|---|---|
| As built, no arms | 0.245 / 0.217 / 0.191 | 26.4 to 28.4% |
| **With the arms** | 0.426 / **0.390** / 0.356 | 26.4 to 28.5% |

- **Built: 0.39, for 27.5%**, the middle of his range. Islands add about 0.2 points of land
  and inland seas take about 0.2 [E], so the constant is found again at the end of step 2
  with everything in.
- **The test measures 2,048 km a seed, every 4 km**: the same 2.1 million samples as today.
  There the seeds stand at 25.4 to 30.2% and their mean within 0.2 points of the wide one [M].
  The test's own squares of 512 km round the origin cannot say what the share is: at the
  constant that gives the world 27.5% they hold 30% and single seeds 21 to 38% [M].
- `a_world_of_continents_and_seas` asserts: the mean of 8 seeds in 0.26 to 0.29, every seed
  in 0.23 to 0.32, and nothing about a sea 150 km across (with the arms the median sea of a
  512 km square is 239 km across, 142 at the least: a number to print, not to hold).
- **Inland seas stay as rare as they are**: 57 to 70 in 2,304 cells today. With the new
  constant and the disc as it is they are 173 to 199 [M]: more land, so the rule (a disc of
  100 km on land) fires three times as often. `INLAND_DISC_STEPS` goes up from 6 (8 gave a
  seventh as many on today's land [R]) until the count is back in 50 to 80. The disc asks the
  field with the arms in.

### 3.3 Which map level says land or sea, and how narrow an arm may be [R]

Every map level decides for its own nodes: `compute_window` asks the field at each node's
place. Map levels 0 and 1 also ask it **along every edge** (`edge_costs`: 16 places on level 0,
8 on level 1 within 13 km of a coast), and an edge with sea on it is cut in two shores. So a
river of map level 0 cannot cross water wider than about 1.4 km, one of level 1 water wider
than about 360 blocks. Levels 2 and 3 see their nodes only, 256 and 32 blocks apart.

Where a finer level finds a parent's line at sea, the river ends there. The rest of that line
still starts the climb beyond the water, at the parent's height and with the parent's water: a
whole river born on a beach. That, and not "a river must end", is the defect a thin arm makes.
So: **no arm narrower than 2 km.** The flat core of the narrowest arm is about 5 km wide where
`n` has its usual slope and about 1.6 km where it is steepest [E]; `no_river_crosses_an_arm`
(§8) counts what is left, and the floor of `w` (0.25) goes up until it counts none.

### 3.4 Cost

A sample of the field costs 274 ns today; the arm adds six noise reads, 110 to 135 ns where it
is asked [M]. It is asked only where the base field, after its early exit, lies between -0.15
and `ARM_DEPTH` + 0.6: deep sea and deep inland skip it. Where an arm takes the field within
0.25 of zero the base is summed again without the early exit, so the coast of an arm is as
exact as any other.

**A region costs what it did [M].** The copy of `main` with the arms and the constant in, the
same example and seed, CPU time, best of five, twice: map level 0 to 3 with water 298 / 36 /
16 / 20 ms against 311 / 37 / 17 / 21 as built; without water 221 / 32 / 13 / 17 against 228 /
33 / 14 / 18. No difference outside the noise of two runs: with less sea, more samples leave
the base field early, and that pays for the arm. `--bench worldgen` before and after is still
owed (steps 0 and 6).

### 3.5 What the map tests say about it [M]

The 108 tests of `worldgen::map` were run on the copy with the arms and the constant in, and
nothing else changed: 81 pass, 27 fail. Twenty of the 27 are what a new field must move: the
pins, the bounds written from today's land (the share, 173 inland seas, `MEAN_LAND`) and
searches that find other places. **Seven are real, and step 1 starts with them:**

- **One site in the tests' set is not the same from two windows** (seed 2000, map level 1,
  region 0 -1: ten nodes are land from one window and sea from the other; four tests see it),
  one node of map level 1 lies 1.7 blocks under its parent's river, and one step in 3,763
  goes uphill. The cause is not proved. The likeliest is §3.3's: a line of map level 0 is drawn
  as a curve between two nodes, the *straight* edge was sampled dry, and the curve swings over
  the steep side of an arm. Remedies, in this order: a point of a parent's line that lies at
  sea is pulled back to the straight edge; a wider side for the arm; more margin on map level
  1 (24 used, 20 needed on today's land).
- **The far terrain's coarse land lattice misplaces an arm's shore** by up to 4 pixels at quads
  of 2,048 blocks and wider (`the_land_lattice_stays_under_a_quarter_pixel`; a quarter pixel
  today). An arm's side is about six times as steep in the field as an open coast. The
  lattice gets finer where the arm term is not zero, or the bound is met by the wider side.
- **An arm's shore rises faster than an open coast's**: the steepness eases in from the shore
  by the field's value (`coast * 130` km), and beside an arm the field climbs fast. Of the
  places 1 km in from a coast 70% stand under 40 blocks where the test asks 80%
  (`coasts_descend_gently`). Built: the ramp reads the base field's distance or the arm's own,
  whichever is nearer, so an arm has the shore of any other sea. Left as it fell out, arms
  would be fjords.

## 4. Land in sight, and the islands

### 4.1 The rule

A point at sea has land in sight when, within three minutes of sailing, some land stands high
enough over the water to show:

```
height of the land >= SIGHT_SLOPE * (distance - BOAT_BLOCKS)
BOAT_BLOCKS = 180 s * 8 blocks/s = 1,440        SIGHT_SLOPE = 6 blocks in 1,000
```

- **Why height.** The world is flat and the far terrain draws 262 km, so a coast with hills
  behind it shows from 20 km and a mud flat does not show from 3. Six in a thousand is five
  pixels of a 1,080-row picture at 70 degrees [E]. A rule by distance alone (the issue's
  decision 4 read literally) would call a range on the horizon "no land" and ask for islands
  in front of it.
- Both constants are PROVISIONAL. The boat's speed is the classic voxel game's. `SIGHT_SLOPE`
  is checked in step 0 by pictures at the lowest far quality: an island of 40 blocks from 2, 4
  and 7 km. If it shows from less, the slope goes up and the islands get higher or closer.
- Measured with the heights of map level 1, 82 km round each sea node, 3 seeds: **today 42 to
  51% of the sea has land in sight**, where 5 to 6% has land within 3,488 blocks [M].
  **With the arms and 27.5% sea: 50, 73 and 88%** on the same three seeds, and land within
  3,488 blocks for 9 to 12% [M]. The islands are for the rest.

### 4.2 The islands

One candidate in every cell of 8,192 blocks, a pure function of `(seed, cell)`:

- a centre in the middle 60% of the cell and a radius of 200 to 700 blocks (weighted to the
  small), with a wobbled outline, so an island never leaves its cell and a sample looks at one;
- **it exists where the field at its centre is under -0.03**, about 4 km off the coast. That
  is "only where it is needed" as far as the field can know, and it keeps every island clear
  of a river's mouth, which lies at 0. It holds for inland seas too. The sight rule cannot
  decide it: sight needs heights, the heights come from the climb, and the climb needs to know
  where the islands are;
- the field there is `max(c, 0.25 * (1 - d / r))`, and inside the disc the steepness of map
  levels 2 and 3 is at least `ISLAND_STEEP` (0.12 and 0.25), so an island of 200 blocks stands
  about 40 high and one of 700 well over 100 [E]. Without that floor a plain island of 300
  blocks would be 10 high and show from 1.5 km.

From any point of open sea an island's centre is at most 6 km away; one of 40 blocks shows
from 8 km by the rule. Of the sea 73% lies more than 6 km from land [M], so islands stand over
most of it: about one in 67 km² of open sea, some 800 in a square of 512 km [E].

Who sees them: map level 3 (32 blocks between nodes) and the far quads up to 14 km at the
lowest quality, which read level 3 [R]. Map levels 0 to 2 do not, and need not: an island has
no river of theirs. It climbs from its own shore, as any coast does.

**An island in a lake** (*"in elk stuk water"*): a lake with a radius over 600 blocks has one
by its id, one time in three, off the line from its inflow to its outlet (`Lake::sdf`). Smaller
water has none.

## 5. Water by humidity

### 5.1 The order, and the one humidity

```
field -> climb (heights, pans, basins) -> climate (reads map level 0's ground) -> water -> biome
```

The water of the maps reads the humidity and the warmth of `ClimateView` today, mixed on the
lattice of §12.17, after each climb. That stays the only source: nothing in this design makes
a humidity. `BIOMES.md` §4.1 names the same functions (`Climate::wet`, `Climate::t_sl`), and
its two changes are taken in here:

- the climate at half its scale (four constants) is in **before the table of §5.4 is
  measured**, and in the same version step (§7);
- `map/water.rs` writes the fall of the warmth with height twice as `0.0065` (`runoff` and, on
  the lakes' branch, `evaporation_ppm`). Both become the shared `climate::LAPSE` (150
  centi-degrees in 100 blocks). Rivers in high land get less evaporation and more water.

### 5.2 The climb makes pans

A lake of #353 is already land first: a node where climbing is free, chosen by a hash, the
catchment, the steepness and the coast. `lake_chance` keeps reading only those. What changes
is **how many**, since a pan that the climate leaves dry costs nothing but a flat:

| | Today | Built (PROVISIONAL) |
|---|---|---|
| `LAKE_CHANCE`, map levels 0 / 1 / 2 | 0.10 / 0.05 / 0.03 | 0.5 / 0.4 / 0.3 |
| `LAKE_MIN_CELLS` | 4 | 2 |
| `LAKE_MIN_COAST`, node spacings | 1.5 | 0.75 |
| `LAKE_RADIUS` | 0.09 to 0.13 spacings (least and greatest, `sp * (.0 + (.1 - .0) * hash)`; the prototype's own formula `0.09 + 0.13 x hash` reads 0.09 to 0.22, and an earlier version of this table said so) | unchanged: no giant lakes |

**What the larger radius did (#583, measured, 1,051 wet lakes of map levels 0 to 2 in seeds 1000, 2000 and 3000, counted by `the_lakes_edges_measured`):** at 0.09 to 0.22, 136 lakes had a river line over their water within 60 blocks of the outline (worst 17 blocks over), and two stood behind a dam (land 2 or more blocks under their water 40 blocks out of the outline) on more than half of their 16 rays, one of them on all 16 (seed 1000, level 0, radius 2,790 blocks, water 47 blocks over the sea; why was not looked into). At 0.09 to 0.13 the number of lakes behind a dam on more than half of their rays is 1 (the table of section 12.28). **#569 chooses the size with pictures of both sizes, and with a rule that no lake stands behind a dam on most of its rim.**

That is a pan of 3 to 7 km about every 50 km on gentle land, one of 400 to 900 blocks every
6 km, and a pond every kilometre [E]. In a desert they are the same flats, dry.

Closed basins (`Basin`, map level 0) stay as they are: `BASIN_CHANCE` 0.039, a floor from a
hash.

### 5.3 The climate fills them

One rule, where the lake's `dry` is set today (`level::compute_window`, after `make_water`),
from the values the node's water already has:

```
loss  = pan * (evap - 300) / 1000      pan = 3 r^2 / 1024 cells; evap = NodeWater::evap
                                       (what open water loses there, thousandths a cell)
no wet river flows in                  -> dry pan
loss <= 0, or q >= loss                -> full lake; q - max(loss, 0) flows out
q >= loss / 16                         -> small lake: radius r * sqrt(q / loss), nothing flows out
else                                   -> dry pan (a river ended here: the salt flat)
```

- It is today's rule (§12.19 item 4) with the middle case added. `Lake` gains `wet: u8`, the
  share of the pan under water; `dry` stays and means `wet == 0`. **`id`, place, radius and
  height do not change with the climate**: `BIOMES.md` §9.1 makes an oasis of a dry lake of map
  level 2 by its id, and counts on that. Its `SPRING` is set by its own test after this lands,
  since there are about ten times as many dry pans as it counted on.
- A small lake is the same outline at the smaller radius, round the same middle and at the
  same height; the pan round it is flat bare ground, which the river crosses in its bed.
  `hydro::lake_ground` and `lake_top` take the radius from `wet`.
- **The humidity enters three times and nowhere new**: the runoff that makes `q`, the loss on
  dry land along the way (`KAPPA`), and `evap`. In wet and temperate land `evap` is at its
  floor and every pan with a river is full. What then differs between a wet and a middling
  land is where the brooks begin (`QSTART`): in wetter land smaller catchments carry water, so
  more of the small pans are lakes.
- **A closed basin**: `Basin::level` of the lakes' branch already is this rule for a basin (the
  lake just large enough to evaporate what flows in, a salt flat under one node). It is taken
  as it is. Its `inflow` and `evap_ppm` come from `make_water`, so from the same humidity.
- **How wide a river is** is not the climb's either. The climb reads the area a river drains
  (`area^-0.4`); the width is read where the bed is cut, from the water: `1 + 0.55 *
  sqrt(q / 488)` blocks (§12.17 item 5), unchanged. A river out of wet hills through a desert
  loses water every kilometre and gets narrower downstream; one of the same catchment in wet
  land is several times as wide.
- **Where a river falls** is not this design's. The climb gives a river's line its slope and
  nothing more. `MOUNTAINS.md`, in its section "Where a river falls", says which record holds
  a fall, on which map level, and how often; `WATER_FLOW.md` builds the fall from that record
  (its step G0).

### 5.4 The table that replaces "95% within 1,500 blocks"

`water_follows_the_humidity`: 8 seeds, land columns by ten classes of `Climate::wet`. Per
class: the share of columns under water (lakes that hold water, basin lakes, wet channels), and
the median and the 90th percentile of the distance to water.

| Bound | Starts at (PROVISIONAL) | From |
|---|---|---|
| Wettest class, share of water | 2% to 30% | his "max about 30%"; 2% is what §5.2 should give [E] |
| Any square of 4 km anywhere | at most 30% | the same sentence, read as a cap |
| Driest class, share of water | at most 0.3% | |
| Driest class, distance to water, p90 | at most 10 km | *"10 kms zonder goed water"* |
| Driest class, distance to water, median | at least 1.5 km | so that dry is dry |
| Wettest three classes, distance, p90 | at most 800 blocks | |
| Class to class | share never falls by more than a fifth, median distance never rises by more than a fifth | "no class out of order" |

**Thirty percent is a cap, not an aim.** Lakes alone cannot bring a whole class near it
without giant lakes, which he does not want, and with that much water *"kan je ook niet de
hoogte in"*. Today wet land is about 0.5% water, nearly all of it rivers [E]. What makes wet
land read as wet beyond 2% is the ground: the swamp and the mud of `BIOMES.md` §5.

Step 0 prints this table for today's land; step 4 tunes §5.2 against it, on the climate at
half scale.

### 5.5 Under a canyon's lift and under a cone

A giant canyon's lift (§12.21) and a volcano's cone (`VOLCANOES.md`) win over a lake.

- **What refuses them is a closed basin or the sea, never a lake.** A canyon's candidate asks
  `canyon::basin_free`: no node of map level 1 under the land it lifts is part of a closed
  basin, a basin's floor, or sea. A lake of §5.2 is none of those, on any map level, so the
  many pans of this design take no canyon and no volcano away. `VOLCANOES.md` §4.1 asks the
  same test for basins.
- **Where the land is lifted or a cone stands there is no lake water.** A lake whose pan (its
  middle and radius, whatever `wet` says) meets the rectangle a canyon lifts, or comes within
  1.3 `R` of a cone's middle, holds no water: `hydro::lake_ground` and `lake_top` take its
  radius as 0. What is left is the flat bare pan of §5.3, which a river crosses in its bed.
  It is the whole lake or none of it: half a lake kept at the lift's edge would stand with
  its water against lower dry ground.
- **The maps do not hear of it.** The lake's record, its `wet` and the water it passes on stay
  what `make_water` gave them. So the river below such a pan is as wide as it was, and a
  canyon, which is chosen by a river's water (§12.21.3), never reads a water it changed
  itself: no circle. A pan asks the canyons and the volcano of its own cell of 64 km, and of
  at most three more where it lies on a corner.
- **Counted, not assumed.** Step 6 counts the canyons and the cones a cell of 64 km on 8
  seeds, under `AS_BUILT` and under `DECIDED` (27.5% sea, the arms, the pans), and the lakes
  they left dry, and writes what it found in the pull request and in §11. The canyons aim at
  one to two a cell of land and had 1.3 on today's (§12.21.3); a cone stands in 0.57 of the
  cells of land and 0.25 of those that are mostly sea (`VOLCANOES.md` §4.2). No rule changes
  by that count alone: fewer than the aim is reported with the numbers.

## 6. Ranges, hills and the delta

### 6.1 What a way up is

On the columns of the game, a step to a neighbour (four ways) is **free when it rises one block
or less**, and costs `rise - 1` blocks otherwise: the blocks a player takes away to make the
step. A way up is a path from the foot of a range (its lowest twentieth of columns) to its
ridge (the highest 0.5%), and its cost is the sum. `check::way_up` is one shortest-path search
over a square.

**Measured [M]**: 3 seeds, a young and an old range each, squares of 4 km at a block, with and
without rock. Every one of the twelve: **cost 0**, in both fronts of 2 km, and every column of
the highest tenth can be reached for nothing. A range is valleys, and the climb gives every
node a way down that rises less than a block in a block.

So decision 7's second number is met before anything is built, and the test that holds it is
cheap. What his words ask beyond it is the first number, the walls.

### 6.2 What is built

- **`OLD` and `YOUNG` stay.** The heights stay (he keeps them), old ranges are the gentle ones
  already (0.30 on map level 3, 17 degrees) and young ones steep (0.88, 41 degrees).
- **The rock goes into the climb, with a lower top for its hard layers.** `LandRules::ranges`
  says whether the maps climb with the rock's stack (`Steep::with_rock`): off in `AS_BUILT`,
  on in `DECIDED`. This design owns that switch, and `ROCK_LAYERS.md` §9 points here.
  The stack takes the top of its hard class as a parameter (`Stack::new` in `rock.rs`):
  **1.6 to 2.2 for the stack the maps climb with, 1.6 to 2.8 for the stack a giant canyon's
  walls climb** (`walls::Climb`, made in `canyon/mod.rs`). The walls' stack stays what it is:
  that wall is approved (§12.21.2) and no ledge may move, and `a_canyon_is_pinned_at_1000_places`
  (§8) holds it. Layers, thicknesses, classes and edges come from the same hashes in both, and
  the scaling that keeps the mean over 600 blocks at 1 touches the hardness alone. So a bed's
  edge on a mountain is the edge the same bed has on a canyon's wall (`ROCK_LAYERS.md` §2);
  what differs is how far a hard bed stands out of a slope.
  Target, held by the test on the game's own maps: a young range at most 3% over 60 degrees
  and 14% over 45, over thirty ranges, an old one next to none over 60 (first 2.5% and 12%, over
  six; `MOUNTAINS.md` §8 says why it moved). Measured with the top at 2.8: 2.7 to 4.7% and 7.7
  to 18.5% [M]. What a region of each map level costs with the rock in the climb is measured
  in this step, before step 6 turns it on (§11).
- **Passes.** A noise of 34 km, `pass`, 0 over most of the land and 1 in about a sixth of it.
  Where it is 1 a range's age counts as 0.15 of itself: the young range has an old one's slopes
  there, and stands lower, because the climb gains less height across it. One more noise read
  where the range weight is over 0. Bound, `a_range_has_a_pass`: from any place on a young
  range's crest, within 40 km along it, a crossing whose highest point is under 60% of the
  crest's median height. **Step 0 measures today's ranges first**; if they meet it, the pass
  field is not built.
- **Hills.** The plain's roughness goes from `0.45 + 1.5 h^2` to `0.7 + 2.0 h^2` (`steepness.rs`,
  `roughness`). Today 38 to 44% of the land rises under 24 blocks within 2 km; the aim is
  under 20%, with `most_land_is_hills` to hold it. Plains get about half as high again
  inland; the ranges' own heights do not change.
- **The delta.** A river's mouth on map level 0 whose first climb drains at least
  `DELTA_CELLS` (40 nodes, about 10,000 km²) makes a record `Delta { x, z, r, id }`, `r` 4 to
  10 km by a hash. It is handed down like a lake: every finer level takes it from its parent
  regions, so it is one delta from every window. Inside it the steepness is times 0.15, easing
  back to 1 at 1.5 `r`. The river stays one line.
  `Maps::delta_at(x, z) -> 0..=1000` gives `BIOMES.md` §9.3 its number: 1,000 inside `r`, 0
  from 1.5 `r`. **It is a shape and reads no climate.** "In wet land" is the reader's: a delta
  in a desert is a flat dry fan, and the biome sees that it is dry.

## 7. The switch, the pins, the goldens, the version

**One value says which land.** `LandRules { field, islands, climate, pans, ranges }` with two
named values, `AS_BUILT` and `DECIDED`. `Maps::new` takes `AS_BUILT` until the last step; each
step fills in a part of `DECIDED` and is tried through `Maps::with_rules`. The comparison with
the prototype keeps `AS_BUILT` for good, as it keeps `ranges_only` today.

| Pin or golden | Moves in | Why |
|---|---|---|
| Region pins (`a_region_of_each_map_level_is_the_same_on_every_system`, `a_region_of_ranges...`, `the_plateaus_are_the_same...`, `rock_regions_are_the_same...`, `the_ground_is_the_same...`) | **never**: they stay on `AS_BUILT` | they prove steps 1 to 5 changed nothing but the rules |
| The same five, a second set on `DECIDED` | added in steps 1, 2 and 5, each re-blessed once more in step 5 (hills move every region) | the new land's own guard |
| `WATER_PINS` (the prototype's climate, lakes off) | never | neither the climate's scale nor the pans reach it |
| `MEAN_LAND` and the bounds of `a_world_of_continents_and_seas` | step 1 | §3.2 |
| The climate's own pins and `zones_are_large` | step 3 | `BIOMES.md` §13 |
| `KNOWN_SURVIVAL_HASH`, the hashes of `determinism` and `save_load`, the fixture's `worldgen_version` | step 6 | the world's start moves |
| Goldens on the game's land: `maps_coast`, `maps_horizon`, `maps_mountains`, `fresh_world_before_the_far_terrain`, `fresh_world_with_the_far_terrain` | step 6 | listed in the pull request, old and new picture and the reason for each |
| Goldens on the test land (all others) | never | `test-land` is a frozen formula |
| The gate's four eyes (`worldgen/eyes.rs`) | step 6: found by rule, so they move by themselves; looked at again | the issue's scope |

**`WORLDGEN_VERSION`**: one step, in step 6, with the number the lead gives. `main` stands at
6; the lakes going on (#353) and the canyons going on (#348) take one each before or after.
The climate of `BIOMES.md` step 2 goes on in the same step and takes no number of its own.
Floats: `+ - * /`, `sqrt`, `floor`, `abs`, min and max, nothing else.

## 8. Tests, and the defect each catches

Each is seen red once, with the injected defect in the pull request's table.

| Step | Test | Goes red when |
|---|---|---|
| 1 | `a_world_of_continents_and_seas` (8 seeds x 2,048 km; mean 0.26 to 0.29, a seed 0.23 to 0.32) | the constant, the arms or the islands move the share; or somebody measures 512 km again |
| 1 | `the_sea_winds_inland` (coast at least 17 km per 1,000 km² of land; median land within 44 km of sea; at least 38% of the sea within 10 km of land) | the arms are lost, or replaced by a term that only makes bays |
| 1 | `an_arm_ends_bluntly` (no sea 1 km wide with land 3 km either side over 8 squares of 512 km at 500 blocks) | the flat core is taken out of `arm` |
| 1 | `no_river_crosses_an_arm` (on map levels 1 to 3, no parent's line has a point at sea and a point on land after it; 8 coasts with arms) | an arm narrower than the edge samples; a river born on a beach |
| 1 | `inland_seas_are_as_rare_as_before` (50 to 80 in 2,304 cells) | the disc is not raised with the land |
| 1 | `the_land_sampler_is_the_field`, the two-window tests, `every_river_ends_in_the_sea_or_a_basin` on `DECIDED` | the arm is left out of one of the two paths; a window sees another coast |
| 2 | `land_is_in_sight_from_every_sea` (8 seeds, sea points every 2 km of 512 km, the rule of §4.1 on the ground of map level 3 near and level 1 far; none without) | no islands, islands too low, a cell too wide |
| 2 | `no_island_blocks_a_river` (no island within 2 km of a mouth of any map level; every mouth's sea node is still sea) | the -0.03 is dropped |
| 2 | `an_island_is_a_function_of_its_cell` (the same from two areas and from the shared path) | a memory that decides |
| 2 | `an_island_shows` (the ground over the middle of every sampled island is at least 0.1 of its radius high) | the steepness floor is lost |
| 4 | `the_heights_do_not_read_the_climate` (the same seed under the lattice climate and the prototype's: every node's key, every lake's place, radius, height and id equal; only `wet` and the water differ) | the humidity leaks into `lake_chance`, a pan or a cost |
| 4 | `a_pan_is_full_small_or_dry` (the rule's three cases and its two borders, on made values) | the middle case rounds to full or to dry |
| 4 | `a_small_lake_passes_nothing_on`, `a_full_lake_passes_on_what_it_does_not_lose` | water made or lost at a lake |
| 4 | `water_follows_the_humidity` (§5.4) | lakes in the desert, a dry wet land, a class out of order |
| 4 | `the_lapse_is_written_once` (a grep in `check-architecture.sh`, with its fixture: no `0.0065` and no `0.015` under `map/`) | a second copy of the number |
| 4 | `a_dry_lake_keeps_its_id` (ids of 3 seeds under two climates) | the id takes the water in |
| 4 | `a_lake_under_a_lift_is_a_dry_pan` (§5.5: every lake whose pan meets the land a test canyon lifts holds no water in a column, a coarse cell or a far quad; a lake beside it is whole; the river below keeps the maps' water) | the lake is kept and the lift tips it; half of it is kept and its water faces dry ground; the maps' water is changed and the canyon reads it |
| 5 | `a_range_has_a_way_up` (10 young and 2 old ranges of each of three seeds, on the game's own maps: 600 blocks of height for a young one, at most 16 blocks to take away and none in nine of ten; 200 for an old one, none) | a wall closes a valley |
| 5 | `a_range_has_few_walls` (§6.2's shares, with rock) | the maps climb with the walls' top of 2.8 |
| 5 | `a_canyon_is_pinned_at_1000_places` (the ground, its cover and its top at 1,000 columns on the walls and benches of the test canyons; recorded before the parameter comes in, the same numbers after it) | the lower top reaches the stack the walls climb, and a ledge moves |
| 5 | `a_range_has_a_pass` (§6.2) | the pass field is lost |
| 5 | `most_land_is_hills` (under 20% of the land rises under 24 blocks in 2 km; at least 12% over 120) | the roughness goes back |
| 5 | `a_delta_is_flat_and_one` (inside `r` the ground rises under 8 blocks in 2 km; the same record from two windows and on four levels) | the factor is not handed down |
| 5 | `delta_at_is_zero_away_from_a_mouth` (and 1,000 at one) | the number is read from the wrong place |
| 6 | the existing proofs on `DECIDED`: a region from two windows, every river runs down and ends, a cold and a warm cache agree, `surface_bound_holds`, `reach_covers_the_climb_of_the_finer_levels` | the new land needs more margin or reach than the old |

### 8.1 As built: steps 0 to 2

What was built differs from the sections above in the places below. Each is a choice we filled
in; the numbers are from 8 seeds unless a line says otherwise.

**The field (§3).**

- **The gentle shore is in the field's value, not only in the ground.** An arm's side is some
  eight times as steep in the field as an open coast, and everything that reads the field as a
  distance from the shore (the climb, the far lattice) took it for a cliff. `Arm::carve` gives
  the field the slope of an open coast for `ARM_STRIP_KM` either side of the arm's shore.
- **An arm's shore takes the field's fine octaves** (from 32 km down), so that it is as ragged
  as an open coast and not the smooth curve of its own noise. The design had the arm's noise
  alone.
- **An arm's width, and how fast its shore stands up, vary** along it (`ARM_WIDTH_KM`,
  `ARM_STRIP_KM`): a strait here, a basin there, a flat strip here, a steep shore there.
- **An arm ends over a short stretch** (`ARM_TAIL`) where the field comes up to its depth. With
  its full depth to the last it ended in a row of pools across a plain. That stretch goes by the
  whole field: by the broad shape alone it left 70 km of shore as one arc
  (`no_shore_is_cut_with_a_knife`).
- **The ease is two parabolas** with a square root as its inverse (no other function of floats
  is allowed in the maps).
- **Inland seas** are stretched 1.4 to 2.6 times, turned, and their edge is pulled at harder at
  half the wavelength. The disc is 7 steps and two candidates in three are kept
  (`INLAND_DISC_STEPS_DECIDED`, `INLAND_KEEP_DECIDED`): 47 to 67 a seed (before: 57 to 79).
- **A plateau** (#351) on the decided land is stretched 1.3 to 2.1 times, turned, its ring
  pulled at by three noises, and a range that would cross it shows as low rises on its floor.
  `AS_BUILT` keeps the round one bit for bit.
- **The far lattice's coast zone** follows the rules (`LAND_ZONE_ARMS`): 0.15 on map level 1,
  0.015 on level 2. The cost of the wider zone was not measured.

**The islands (§4.2).** The design's island, one to a cell of 8 km and round, read on a map as
an even grid of dots. What stands now:

- **Groups and chains** (`group`): a slow mask leaves two thirds of the water empty; inside it
  islands stand along drowned ridges (the zero line of a noise, read in a turned frame and bent,
  so that no chain runs along an axis) and as blobs of four octaves, from rocks of tens of
  blocks to islands of some km. They keep near the land and thin out in the open sea. Map
  levels 2 and 3 see them.
- **Lone islands**: one cell of four (16 km) holds one, a hash says which of the four. Each is
  380 to 520 blocks in half width, up to 1.6 times as long, turned, its outline pulled at by
  three noises; two in five have a smaller one beside them and one in five has two. None stands
  where high land is in sight anyway, or on a group's ground. Only map level 3 sees them. They
  are what keeps land in sight far out.
- **No island within 2 km of land** is tested by water all round (16 directions, to 2.9 km for
  a lone island, to 3 km for a group's), not by the field at its middle being under -0.03: the
  field falls off a coast at very different rates, and that rule left an island within 2 km of
  116 mouths in 1,436. A group's island that may not stand is a shoal.
- **Repaired in world version 12 (#614).**
  - **The beach is a shelf, as on any other coast.** The owner's words are "as on any other
    coast"; the numbers are filled in by us. Off an island, a lone one or one of a group, the
    sea floor goes down by the distance to the shore and not by the sea's own depth: 0.07 block
    for each block out (`SHELF_FALL`, which is the middle of the mainland's beaches) for 64
    blocks (`SHELF_WIDE`), then it eases down to the sea's own floor by 300 blocks
    (`SHELF_END`), without a jump. All three stand in `map/provisional.rs`. The open sea's own
    floor does step, far down, where its field stops early; what lies that deep is eased in from
    twice as far out, so no step comes within 100 blocks of the surface
    (`no_island_far_out_at_sea_steps`). **The target:**
    at 4, 8 and 16 blocks off, the middle island's beach is no deeper than nine in ten of the
    mainland's, nine in ten no deeper than the mainland's deepest, and none more than a block
    for each block out (`the_sea_off_every_kind_of_beach_is_a_shelf`).
  - **An island of a group is at least 32 blocks across.** It stands within 40 blocks of a
    world-aligned place (every 16 blocks) where the field is over the water's edge there and at
    the eight places round it (`GROUP_WIDE`, `LandField::standing`). What the field lets over
    the water elsewhere is a shoal some two blocks deep.
  - **The field of the groups is continuous.** The land is `GROUP_PEAK * (v - GROUP_LEAST)`,
    zero at the shore as the shelf is. How open the sea is comes from the field's three broad
    octaves (the whole field stops early far out and steps there, and so did the shores), and
    at the edge of the waters with islands the noise goes down instead of stopping.
  - **An island's streams end in the sea**: the shore on an edge from an island's land node to a
    sea node is found by halving the edge on the field (`LandSampler::shore_along`).
  - **What is asked of a place is kept for its cell** of 128 blocks: where an island stands, one
    bit for each of 64 places, and at the cell's corners whether land lies near. Between a
    corner that has land near and one that has not the limit winds.
- **The steepness floor** is 0.55 on a lone island and 0.16 on a group's, on map level 3
  (`ISLAND_STEEP`, `GROUP_STEEP`): a lone island is at least 0.29 of its half width high.
- **A bound over the sea** from a map level that does not see the islands is raised to the
  highest an island can stand (`Maps::over_islands`).
- **The lake's island** is a rule only (`lake_island`: one large lake in three, by its id); it
  is not in the ground yet.

**Tried and taken out:** pulling a parent's river line back from an arm it crosses (it moved
the mouths and broke more than it mended); an island rule by the field's depth.

**Open ends.**

- Land in sight: 99.4% of sea places (449 short in 79,818); the even grid of round islands reached 99.9%. The places short lie 3 to 8 km off a flat shore, in water too narrow
  for an island with clear water round it.
- One river step runs up: seed 2000, map level 2, node (1149, 127), by 1.5 blocks between two
  nodes on parents' lines at a flat shore. `every_river_ends_in_the_sea_or_a_basin` allows that
  one and no other.
- A parent's line crosses a narrow inlet on 16 to 20 lines in some 1,850 (the land the game has:
  6 to 11 in 2,200).
- Not done from step 0: the table of §5.4 on today's land, the young range from its foot, the
  passes of today's ranges, the two runs of `--bench worldgen`.

**Measured.**

| | The land the game had | The decided land |
|---|---|---|
| Sea (2,048 km a seed) | 45.5% (43.8 to 48.7) | 27.6% (25.7 to 29.5) |
| Coast for every 1,000 km² | 20.0 km | 24.1 km |
| Half the land lies within this of a sea | 32 km | 34 km |
| Half the sea lies within this of land | 29 km | 11 km |
| The sea within 10 km of land | 19.2% | 48.8% |
| Sea places with land in sight within three minutes of sailing | 50.6 to 68.5% | 99.4% (449 short in 79,818) |
| Inland seas in 2,304 cells | 57 to 79 | 47 to 67 |
| Mouths with an island within 2 km | none (no islands) | 0 of 1,475 |

**Seen red.** Each test with the mistake that turned it red (runs of `try.yml`):

| Mistake put in | Test that caught it |
|---|---|
| The constant left at the old one | `a_world_of_continents_and_seas` |
| No arms | `the_sea_winds_inland`, `a_world_of_continents_and_seas` |
| The flat core taken out of the arm | `an_arm_ends_bluntly` |
| The disc not raised with the land | `inland_seas_are_as_rare_as_before` |
| The arm left out of one of the two paths | `the_land_sampler_is_the_field` |
| The shore left raw in the field | `coasts_descend_gently`, `the_land_lattice_stays_under_a_quarter_pixel`, `the_land_lattice_is_out_by_less_than_its_zone` |
| The old coast zone | `the_land_lattice_is_out_by_less_than_its_zone` |
| No islands | `land_is_in_sight_from_every_sea` |
| No steepness floor on an island | `an_island_shows` |
| No lift of the bound over the sea | `an_island_shows` |
| No clear water asked round an island | `no_island_blocks_a_river` |
| A group's refused island left as land (a slip of ours, not put in) | `no_island_blocks_a_river` |
| An arm that ends by the broad shape alone (ours too) | `no_shore_is_cut_with_a_knife` (run 51571539095: 5.9, 5.9 and 6.8 blocks) |

All but the last two in run 51533930408, by a test that put each mistake in through a switch in
the code; the switch was a `static` and is taken out again (ARCHITECTURE Rule 2). **Not seen
red:** an arm 0.3 times as wide against `no_river_crosses_an_arm`; a memory that decides
against `an_island_is_a_function_of_its_cell`; the two-window tests, the undercut test and
`every_river_ends_in_the_sea_or_a_basin` by a mistake put in (the last went red by itself, on
the step named above).

**On in the game as world version 9 (#605), and what that showed.** The game's
maps take the decided rules; `Maps::new` stays on the as-built land until step 3.
The switch turned 50 tests red. Most stood on a place or a seed of the old land
and were moved; the pins and three map pictures were made anew (the pull request
lists each, old and new). Five things were loosened or left out and are open:

1. The coarse light on map-level-2 cells is too bright on steeper ground (100
   of 1,165 cells; the line was 1 in 20 and is 1 in 10 for now).
2. A river's top block of water stands a block over a bank at the sea's level,
   its side open, on the flat strip before a mouth (1 face in 41,644 cells of
   water on the tested coasts).
3. One lake of 1,101 has a river bed that steps up 5.05 blocks at a joint
   (seed 2000, at (113340, 76152)).
4. A coarse cell with a river's column in it is carved as cave though the
   river's bed is sealed at level 0.
5. Three tests of the seams between levels do not pass on this land and stand
   on the land before it: the level-one ring's morph (it wants a place of its
   own), one pixel of sky at the foot of a steep face, and the mean colour of
   level 1 against level 0 (8.4 to 11.9 off, 6 allowed).

The bound of a wide area over the sea is raised by an island's height only
where a lone island stands in it (`LandField::lone_in`), so a far patch over
open sea keeps the water's own box.

## 9. Build steps

```
0 before --> 1 share and arms --> 2 islands and sight ----------------.
             3 climate at half scale (BIOMES step 2) --> 4 pans -------+--> 6 on in the game
                                    5 ranges, hills, delta ------------'
```

Each step is one pull request. Steps 1 to 5 change nothing in the game.

| Step | What | Files | Needs | He sees |
|---|---|---|---|---|
| **0. Before** | The pictures of decision 1 (3 seeds: 512 km, a cut-out of 64 km, a young range from its foot), the table of §5.4, the sight rule's pictures, the passes of today's ranges, two runs of `--bench worldgen` | `examples/land_map.rs` (new), `map/check.rs` (`way_up`, `sight`, `water_table`), ignored tests that print | nothing | pictures of today's land |
| **1. Share and arms** | First the seven failures of §3.5, reproduced from `copy/`. Then `LandRules`, `arm`, the constant, the disc, the far lattice | `map/land.rs`, `map/provisional.rs`, `map/maps.rs` (`with_rules`), `map/maps_tests.rs`, `map/check.rs` | 0 | the same three maps, after |
| **2. Islands and sight** | the island cell, its steepness floor, the lake's island | `map/land.rs`, `map/steepness.rs`, `map/lakes.rs` (`sdf`), `map/check.rs` | 1 | a sea with islands, on the map and from a boat's height (`--screenshot` on `DECIDED`) |
| **3. Climate at half scale** | `BIOMES.md` step 2's four constants and `LAPSE`, behind the same switch | `worldgen/climate.rs` | nothing here; it is the biomes' pull request | the climate map |
| **4. Pans** | the chances, the rule of §5.3, `wet`, the dry pan under a lift (§5.5), the lapse in `water.rs`, the table | `map/lakes.rs`, `map/level.rs`, `map/water.rs`, `map/basin.rs`, `hydro/mod.rs`, `scripts/check-architecture.sh` | 3; the lakes on (#353) with `Basin::level` merged | the table of §5.4 and the 64 km cut-outs with water, a wet and a dry one |
| **5. Ranges, hills, delta** | First commit: `a_canyon_is_pinned_at_1000_places`. Then the rock in the climb and the top of its stack, `pass`, `roughness`, `Delta`, `delta_at` | `map/steepness.rs`, `map/rock.rs`, `canyon/mod.rs` (the stack it asks for), `map/level.rs`, `map/edges.rs`, `map/region.rs`, `map/maps.rs` | 1 (a delta lies on the new coast) | a young range from its foot, before and after; a delta |
| **6. On in the game** | First commit: `Maps::new` on `DECIDED`, and the list of every test that goes red, before one is touched. Then the version, the pins and goldens of §7, the start of the world (it moves; `every_spawn_is_temperate_on_1000_seeds` again), the count of canyons and cones a cell (§5.5), `--bench worldgen` and `--bench gate` before and after, §12.22 "as built" | `worldgen/mod.rs`, the pins, the goldens, `BENCHMARKS.md`, the design document | 2, 3, 4, 5 | the world |

Steps 1 and 2 may be one pull request if step 1 stays small; the issue counts them as one.
Step 5 does not wait for step 4.

## 10. Choices filled in

Only what a player would notice. Every value is one constant.

| Question | What we build | Alternatives | Where it stands |
|---|---|---|---|
| How much sea? | 27.5%, the middle of his 25 to 30 | 25%: half the land over 45 km from a sea. 30%: wider open water, more islands | `provisional.rs`, `SEA_BIAS` |
| How does the sea wind in? | Broad arms with bends of 220 km, up to 100 km into the land, a strait here and a basin there, in two thirds of the world, with shores as gentle as any coast | Arms of 160 km: more and shorter. A rougher coast only (the issue's first idea): bays, no arms. Arms with steep shores: fjords | `provisional.rs`, `ARM_KM`, `ARM_DEPTH`, `ARM_WIDTH` |
| How fast is a boat, for "three minutes"? | 8 blocks a second: 1,440 blocks | Whatever boats get later; the islands' cell follows it | `provisional.rs`, `BOAT_BLOCKS` |
| When is land "in sight"? | When it stands 6 blocks high for every 1,000 away | By distance alone: twice the islands, also in front of mountains | `provisional.rs`, `SIGHT_SLOPE` |
| How many islands, how large? | One in about every 8 km of open sea, 400 to 1,400 blocks across, 40 to 150 high | Every 4 km and lower: never lost at sea. Every 16 km and larger (2 to 3 km): fewer, each a place to live | `provisional.rs`, `ISLAND_CELL`, `ISLAND_RADIUS`, `ISLAND_STEEP` |
| How small may an island of a group be? | 32 blocks across: what is smaller is a shoal two blocks under the water | 16: more rocks to land on. 64: every one a place to build | `land.rs`, `GROUP_WIDE` |
| How does the sea floor fall off an island's beach? | As on any other coast: a block down for every 14 out over the first 64 blocks, then steeper, on the sea's floor at 300 | A narrower shelf: deep water nearer the beach. A wider one: an island stands on a broad bank | `provisional.rs`, `SHELF_FALL`, `SHELF_WIDE`, `SHELF_END` |
| How much water in the wettest land? | About 2% open water: a lake of 3 to 7 km every 50 km, a small one every 6 km, ponds every kilometre; never over 30% in a square of 4 km | Half as many pans: 1%. Lakes twice as wide: 5%, and lakes of 14 km | `lakes.rs`, `LAKE_CHANCE`, `LAKE_MIN_CELLS` |
| What stands in a pan when the land is half dry? | A smaller lake in the middle of a flat bare pan; under a sixteenth of the pan, nothing | Full or dry and nothing between; a lake that keeps its shore and gets shallow | `level.rs`, `SMALL_LAKE_FLOOR` |
| A lake where a giant canyon is lifted, or where a volcano stands? | None: a flat dry pan, with the river running on through it. Canyons and volcanoes are the rare ones, so they win | The lake wins: with a pan every 6 km hardly a canyon or a volcano is left | `hydro/mod.rs`, `lake_ground` |
| What is a dry pan made of? | The land's own ground, flat. A pale crust comes with the grounds of the biomes | Salt as a block of its own | the biomes' surface rules |
| How far without water in a desert? | Nine places in ten within 10 km of a river, a lake or an oasis | 5 km: a desert you cross in a morning | the table of §5.4; `SPRING` in the biomes |
| How steep is a young range? | As now: slopes of 40 degrees, and with rock at most 2.5% walls. Every valley is a way up without taking a block away | Gentler (30 degrees): tops a tenth lower. Rock as the prototype had it: up to 4.7% walls | `steepness.rs`, `YOUNG`; `rock.rs`, the top of the stack the maps climb with |
| How often a pass? | A low crossing within 40 km along any young range | Every 20 km: ranges read as chains of mountains. None: a range is a wall 300 km long | `steepness.rs`, `PASS_SHARE` |
| How hilly is plain land? | At most a fifth of it flat (today two fifths) | As now. Hillier still: a tenth flat, and rivers in deeper valleys everywhere | `steepness.rs`, `roughness` |
| Where is a delta, and how large? | At the mouth of every river that drains 10,000 km² or more, 8 to 20 km across, flat within 8 blocks | Only the largest rivers (40,000 km²): one a continent. In wet land only: not the climb's to know | `provisional.rs`, `DELTA_CELLS`, `DELTA_RADIUS` |
| An island in a lake? | In one large lake in three | None; in every one | `lakes.rs`, `LAKE_ISLAND` |
| Islands: how do they lie? (as built) | In groups and chains near the land and in the arms, from rocks to islands of some km, with wide empty water between; far out a lone island of about a km every 16 km, now and then with one or two small ones beside it | One round island in every 8 km of sea (the design): an even grid of dots on the map | `land.rs` `group`, `lone`; `provisional.rs` `GROUP_KM`, `GROUP_LEVEL`, `ISLAND_*` |
| How near the land may an island stand? | Never within 2 km: clear water all round | By depth of the field (the design): an island at one river mouth in twelve | `provisional.rs`, `ISLAND_CLEAR` |
| How high is a lone island? | At least 0.29 of its half width: 110 to 150 blocks, a steep hill that shows from 20 km | Lower and gentler: land out of sight far out | `provisional.rs`, `ISLAND_STEEP`, `ISLAND_SHOWS` |
| How does an arm's shore look? | As ragged as an open coast, with a strip of low land of uneven width | The smooth curve of the arm's own noise (the design) | `land.rs`, `ARM_ROUGH`, `ARM_STRIP_KM` |
| How does an arm end? | It gives way over a short stretch, with a ragged head | At full depth to the last: a row of pools across the plain | `land.rs`, `ARM_TAIL` |
| What shape is an inland sea, and a plateau? | Stretched, turned, with a pulled edge; a plateau has low rises on its floor | Round (as built before) | `land.rs` `inland_sea`; `steepness.rs` `ring_distance` |

## 11. What was measured, and what was not

Probes: `probe/` (the real `LandField` with candidate terms on top, 8 seeds), `probe2/` (the
real maps: ways up, sight, lakes by humidity, relief) and `copy/` (a copy of `main` with the
arms and the constant patched in, for the cost of a region). All beside this file; the
repository was not touched. Their output is in `out/`.

| Measured [M] | Number |
|---|---|
| Sea share as built | 45.1% over 8 x 4,096 km; 48.7% in the test's 512 km squares |
| The constant for 27.5% | 0.217 without arms, 0.390 with |
| Spread between seeds at 2,048 km / 4,096 km | 25.4 to 30.2% / 26.4 to 28.5% |
| Coast, distance to sea, distance to land, for 14 variants of the field | §3.1 |
| Sea farther than 2 / 3.5 / 6 / 10 / 20 km from land, with arms | 91 / 85 / 73 / 58 / 31% |
| A sample of the field; the arm's six reads | 274 ns; 110 to 135 ns |
| A region of map level 0 to 3 as built, twice | 311 / 37 / 17 / 21 ms with water; 228 / 33 / 14 / 18 without |
| The map tests on the patched copy | 81 pass, 27 fail: 20 pins and bounds, 7 real (§3.5) |
| The same with the arms and the constant 0.39 (a patched copy) | 298 / 36 / 16 / 20 ms with water; 221 / 32 / 13 / 17 without |
| Inland seas with the arms and the constant 0.39, disc unchanged | 173, 193, 199 in 2,304 cells |
| Land in sight with the arms, at 4 / 6 / 10 in 1,000 | 72 to 91% / 50 to 88% / 34 to 74% |
| Inland seas as built | 62, 70, 57 in 2,304 cells |
| Land in sight today, at 4 / 6 / 10 in 1,000 | 49 to 61% / 42 to 51% / 33 to 39% |
| Lakes of map level 0 by humidity class, 3 seeds | 16, 21, 28 lakes on 1,959 to 2,275 land nodes; 1 dry each; no class stands out |
| Rise within 2 km, 60 regions of map level 2 a seed | median 26 to 28 blocks; 38 to 44% under 24; 17 to 21% over 120 |
| Ways up, 12 squares of 4 km | cost 0 in every one |
| Over 45 / 60 degrees, young range | 0.3 to 1.1% / 0.0% without rock; 7.7 to 18.5% / 2.7 to 4.7% with |

**Not measured**, and the step that does it: the share of water by humidity class, before and
after (0, 4); how far land shows at the lowest far quality (0); the passes of today's ranges
(0); the cause of the two-window failure, and the narrowest arm against the edge samples (1); islands and inland seas in the share (2);
the walls with the climb's top at 2.2, and a region's cost with the rock in the climb (5); the
roughness against the fifth (5); the delta (5); the canyons and the cones a cell under the new
sea and the new pans, and the lakes they leave dry (6);
`--bench worldgen` before and after (0, 6). Every number marked [E] is one of these.
