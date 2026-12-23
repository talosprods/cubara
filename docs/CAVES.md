# Caves from cracks

**Status: the design to build from.** The owner gave the direction on 22 December 2026 and asked that open gaps are filled logically, not asked
(`PHASE3_ARCHITECTURE.md` §12.22.7 and §12.22.9). So nothing here waits for an answer. A value he did not give is marked **PROVISIONAL**,
stands in one place in the code, and is in the table of §12. He sees the result, and his word replaces ours.

It replaces the caves of 3D noise (`crates/world/src/worldgen/caves.rs`). It keeps decision 1 of #535, the roof, and adds the few
openings §12.22.9 allows. Decisions 2 to 5 of #535 were replaced by the giant canyons (§12.21) and stay replaced.

**Labels on numbers.** [M] measured for this design with a small stand-alone sum (not the engine). [R] from this repository, with the place.
[S] from a source, through the research report on the geology of caves. [C] calculated from the others. [E] estimated: nobody has measured it.

## 1. What the owner said

- 2026-12-16, on the round pits of today's caves: those random holes do not need to be there (#535).
- 2026-12-22: *"ik denk dat het beste is om een soort scheuren in het landschap te genereren en de grotten enzo op basis daarvan te maken.
  [...] denk dat het laten afhangen van het gesteente wel gedoe wordt. Je wilt namelijk wel dat grotten ook door het gesteente heen gaan en
  juist door lagen gesteente heen werken"*. So: a network of cracks first, caves grown on it, and a cave runs on through every layer.
- 2026-12-22, after the research: *"voor grotten klinkt het alsof je dus eigenlijk soort watersimulatie moet gaan doen. opzich ben ik niet
  tegen ondergrondse rivieren"*. So: underground rivers are welcome, and no water is simulated to make a cave (§4.7).
- On mining (§12.22.5): *"het idee is dat de speler de grond in verdwijnt en daar de steenlagen kan volgen naar het specifieke erts"*, and
  *"je graaft gewoon en komt het tegen"*. A cave is a free cut through the layers. It is not the only way to ore, and nothing is guaranteed.
- On mountains (§12.22.3): a player finds or makes a way *"door af en toe wat blokken weg te halen"*. The same holds under the ground.
- On canyons (§12.21): an obstacle with few ways down. A cave mouth in a wall is something to see and to reach, not a stair.
- §12.22.9, filled in by us: one number per rock layer for how wide a crack becomes; a middle amount of caves; levels at the height of the
  river nearby if the cost allows; openings in walls and a few sinkholes; no special caves yet; a few hundred blocks deep.
- Where he said "as in the classic voxel game", that game's caves are the starting point: common, dark, and the natural way to the ores.

## 2. What the player gets

1. **Whole land.** No round pits. The ground is closed, but for a sloping hole now and then that he can walk into (about one a square kilometre
   of low land), and the mouths in cliffs.
2. **Mouths in walls.** In a canyon wall and in a cliff: dark openings in rows at the same height, 32 blocks above each other.
3. **Galleries he can walk.** Three to six blocks wide, three to five high, with a level floor. They wind, fork and meet. Where three
   cracks meet there is a room. Now and then a great hall.
4. **Levels.** Four main levels near the height of the valley floor nearby, joined by sloping passages and by shafts. Under them the caves
   thin out, and some 340 blocks under the valley there are none. Deeper is solid rock for ever.
5. **Layers in the walls.** A gallery cuts through every rock layer it meets. It is wide in one rock and a narrow slot in the next, never
   closed. The bands of colour in the wall show which ore lies where (#570).
6. **Water.** Pools and lakes in rooms low down, and on one level under the valley floor a stream in the floor that runs from pool to pool.
   No cave lets a sea, a lake or a river run empty.
7. **Dark**, once the light engine's step 7 is in (`LIGHT.md`): daylight reaches 14 blocks in from a mouth.

Most caves take a few minutes to walk through. One in ten goes on for half an hour. Between two caves there is rock: he digs.

## 3. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| What is a crack? | An edge of a jittered grid of 64 blocks, a pure function of the seed and the place. It is a line on the map and stands upright through every layer (§4.1) | His words; a chunk reads 9 nodes and nothing farther away |
| Where does a crack become a cave? | On storeys 32 blocks apart, at fixed heights. One draw per crack and storey: a gallery, a sloping passage, or nothing (§4.3, §4.4) | No water is simulated; a level floor; every piece is a distance to a line, so every level of detail can ask it |
| Which storeys? | The valley's level nearby decides: full chance from 80 above it to 48 under it, thinning to nothing 336 under it (§4.3) | §12.22.9: the river nearby, if the cost allows. It costs one read of the maps per square of 512 blocks |
| How much? | Chance 0.30. Under that, systems stay apart; from about 0.37 they join into one (§5) | The sum [M] |
| What does the rock do? | One number per kind of rock, 0 to 4: the share of a gallery's width and height it keeps. Never closed (§4.5) | His words: through every layer, and no rules per rock |
| Where does it open? | Where a gallery meets a cliff; and at sinkholes, the one piece with no roof (§4.6) | #535 decision 1 and §12.22.9 |
| Water? | Only what the cave rule places: lakes in bowls, a stream in a closed channel. The sea's water stands above its bed and nowhere else (§4.7) | A piece that is closed by its shape needs no look at its neighbours and no simulation |
| The coarse levels and the far land? | They draw sinkholes, as the pits they are. Nothing else of a cave (§8.6) | The roof: a closed cave is never seen from outside |
| Today's caves? | Leave the game. They stay, frozen, as the caves of the picture tests' land (§9) | 70 places in the tests build that land and most of the 45 golden pictures are made on it [R]: they guard the drawing, and do not have to move |

## 4. The rules

Everything below is a pure function of the seed and the place, in integers: positions in sixteenths of a block, chances in 256ths, every
draw one `hash(seed ^ CRACK_MIX, ..)` with a salt of its own. No noise, no float, no state between calls. All numbers are chosen, not derived.

### 4.1 The cracks

- **Nodes.** The land is cut in cells of `CELL` = 64 blocks. Cell `(i, j)` has one node, at its middle moved by -16 to +16 blocks in `x` and in `z`.
- **Cracks.** Every node is joined to the node of the cell east of it and to the one south of it. So a crack is an edge of a jittered grid.
  Its line has four points: the two nodes and the points at one third and two thirds, each moved sideways by -8 to +8 blocks. Three straight
  stretches, with bends of up to some 30 degrees.
- **Upright, through everything.** The line is the same at every height. The layers of #570 wind past it; the crack does not ask about them.
- **Nothing crosses.** A node moves at most 16 blocks and a line at most 8 more, so two cracks meet only at a node.

### 4.2 How a chunk finds them

Everything a crack carries lies inside the cells of its two nodes, and everything at a node (a room, a hall of up to 44 blocks, a sinkhole of up
to 48) inside the node's cell and the eight round it. That is a test, `no_piece_leaves_the_cells_round_its_nodes`.

So an area asks the nodes of the cells it touches and of the cells beside those: **9 nodes for a chunk in the middle of a cell, 16 at a corner**,
and for each the draws of the one or two storeys its heights touch. That is some 30 to 60 hashes and no look further than 80 blocks [C].
The result is a short list of pieces, each with its box, in a fixed order (cell, storey, kind): `Cracks::over(min, max)`.

- A job (a chunk, a node, a far patch's tile) makes its list once, where it takes its tile today (`WorldGen::over_tile`).
- A block asked alone (`is_solid`, a raycast, the mesher's look across a border) reads a memo of the last 16 lists by cell and storey,
  beside `Scratch::squares`. A speed, never a result (`PHASE3` §3): `a_block_is_cave_from_every_question` compares the two paths.

### 4.3 Storeys, and the valley's level

- **Storeys.** A storey's floor is at `y = 8 + 32 k`, the same height the whole world over. The first open row is the floor row itself:
  a player stands with his feet at `y`.
- **The valley's level** `V` of a place is one number per square of 512 blocks: the lowest map node of the square
  (`Maps::node_range(min, max).0`, map level 3, which reads the square from a pyramid of minima that is kept already), put through the canyons'
  ground rule at the square's middle (`Maps::canyon_ground`), in blocks. Every node of the maps drains down a valley, so the lowest node is
  the floor of the lowest valley in the square: the river's level where there is a river. The canyon step lets lifted land carry its caves
  up with it, while the river's own square keeps the river's level.
- **The chance** of one draw, in 256ths, for a storey whose floor lies `d = y - V` over the valley's level, read at the middle between the crack's two nodes:

| `d` | Chance | |
|---|---|---|
| over 80 | 0 | mountains above the valleys are solid rock |
| -48 to 80 | 77 (0.30) | **the four main levels** |
| -336 to -48 | `77 * (336 + d) / 288` | **the deep**: thinner with every storey, nine of them |
| under -336 | 0 | no caves, to any depth |

`V` jumps at the edge of a square. That is harmless: it changes a chance, never a shape.

### 4.4 What grows on a crack

One draw `u` (0 to 255) for each crack and storey, with `c` the chance above:

| Draw | Piece | Shape |
|---|---|---|
| `u < c` | **Gallery** | Along the line, floor at the storey's height. Width `w` 3 to 6 and height `h` 3 to 5, drawn once for the crack and storey; one in 16 is large, 7 to 9 wide and 6 to 8 high |
| `c <= u < c + c/10` | **Ramp** down to the east or south | The same tube, its floor falling evenly from this storey at one node to the storey below at the other: 32 down over some 74 along, one step in two or three blocks. 3 wide, 3 high |
| `c + c/10 <= u < c + c/5` | **Ramp** down to the west or north | The same, the other way |
| else | nothing | The crack stays shut here |

A ramp is drawn only where the storey below has a chance of its own. At a node, per storey, with `a` the number of galleries and ramps that end there:

| At the node | Piece |
|---|---|
| `a >= 3` | **Room**: half an ellipsoid on the floor, 5 to 11 blocks in radius each way, 4 to 9 high |
| `a = 2` | one in four a small room, radius 4 to 6; else the galleries simply meet |
| `a = 1` | **A dead end**: one in two ends in a chamber of radius 3 to 5, the others taper out |
| `a >= 2`, one draw in 2,048 | **Great hall** instead of the room: radius 20 to 44, 14 to 24 high. About one per 2.5 km² of the main levels [C] |
| `a >= 1` here and on the storey below, one draw in 4 | **Shaft**: a well of radius 2 or 3 from this floor down into the room or gallery below |

**The cross-section of a gallery.** Row `t` counts up from the floor row, 0 to `h - 1`. A block is in the gallery when its row is one of those and its
middle lies within `half(t)` of the line on the map: `w / 2` in the lower half of the rows, three quarters of that above, half of it in the top
row, and never under 12 sixteenths. So the floor is flat and the roof is an arch. Twelve sixteenths is what makes a line of blocks
that a player can walk along a slant, with no step through a corner.

### 4.5 The rock's number

Each kind of rock gets one field in its file (`assets/rocks/*.ron`, #570 decision 5): `cave: 0..=4`. It is the share, in quarters, that the rock
keeps of a piece's width and height. For a block in rock with number `n`:

```
rows  t < max(2, h * n / 4)
half  = max(12, half(t) * n / 4)        // sixteenths
```

A room's and a hall's radii shrink the same way, down to the gallery that runs through them.

- At 4 the piece is whole. At 2 a gallery of 4 by 4 is 2 wide and 2 high. At 0 it is a slot one or two wide and two high: a player still walks through.
- The number is read **for the block itself**, by the layer it lies in. So where a boundary slants through a gallery the wall steps in or out, and the layers stand out as ledges.
- **It never closes a cave**, and it is all the cave knows of the rock. Until the layers are in the game it is 4 everywhere.

### 4.6 The roof, and where a cave opens

- **The roof** (#535 decision 1): a block is cave only at least `CAVE_ROOF` = 8 blocks under its own column's surface. Under a sea, a lake or
  a river the surface is the bed, so 8 blocks of rock lie between any water and any cave.
- **A mouth in a wall** needs no rule: where a gallery's column has its surface 8 or more above the gallery and the next column's ground is
  under it, the cave's side is open. That takes a step of 9 blocks or more between two columns: a cliff.
- **On a canyon's bare rock** (`Cover::Bare`, §12.21.2) the roof is 2. A canyon's wall climbs 3 to 4 blocks a column where it is no cliff; with a
  roof of 8 a gallery would stop two blocks short of the air all along it.
- **A sinkhole** is the one piece the roof does not hold: a ramp from a node up to the ground.
  - Where: at a node that has a gallery or ramp on a storey whose floor lies 10 to 24 blocks under the node's own ground, one draw in 96.
    About one per km² where the main levels reach the ground [C]; none in mountains above them.
  - Shape: 3 wide and 3 high, rising one block in two, towards the lowest of the ground at eight points 32 blocks round the node. At most 48
    blocks long. Where it meets the ground it leaves a hole some 3 wide and 6 to 8 long, with the passage sloping down from one end.
  - Dry: none where the node's ground is under 12 blocks over the sea, or one of the eight points holds water.
  - A column whose surface block it carves is a pit, as today: `Column::top` is the ramp's floor there. It is at most 24 deep, which is
    `DISTANT_CAVE_DEPTH`, so every level that draws pits draws all of it.

### 4.7 Water

**No water is simulated to make a cave, and none is needed to keep one dry.** Three rules:

1. **The seal stays** (#340 decision 5, #354): a cave cell with a neighbour column's sea, lake or river water beside it at its own height stays
   rock, and so does one within `RIVER_SEAL` under a river's bed or beside it. One block of rock, read from the four columns beside, as today.
2. **A column's own water stands above its bed and nowhere else.** Today every open cell of a wet column at or under its water is water, so a
   cave under the sea is flooded. With the roof that would fill closed caves 8 blocks under the sea bed with water nobody put there. A cave
   under the sea is air, like a mine under the sea.
3. **Cave water is placed by the cave rule, in pieces that are closed by their shape:**
   - **A lake** lies in the bowl of a room or hall: the part of an ellipsoid under the floor, 2 to 4 deep. Water fills it to one block under
     the floor row. Every side of that water is the bowl's rock. On storeys whose floor is at least 8 under `V`: one room in three.
     Never at a node with a shaft or a ramp going down from it.
   - **A stream** runs on **the river storey**: the highest storey whose floor is at least 8 under `V`. There every node with a piece is a pool
     (a lake as above), and a gallery between two pools has a channel: the row under the floor, within 12 sixteenths of the line, wherever
     the block above it is cave. One level of water from pool to pool, since a storey is one height.
   - **Which way it runs** is for the eye: towards the node whose square has the lower `V`; where they are equal, towards the node with the lower hash.

So the river storey lies at least 8 blocks under every valley floor near it and never meets the river above. A stream neither starts nor ends in the open.

### 4.8 Depth

The deepest storey with a chance has its floor less than 336 blocks under the valley's level. Under it the cracks are shut. The rule holds
at 20,000 blocks down as at 400: a chunk there finds a chance of 0 from one read of `V` and makes no list.
What changes with depth besides is #570's: the size of the clusters.
