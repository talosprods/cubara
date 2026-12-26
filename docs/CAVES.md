# Caves from cracks

**Status: the design to build from.** The owner gave the direction on 22 December 2026 and asked that open gaps are filled logically, not asked
(`PHASE3_ARCHITECTURE.md` §12.22.7 and §12.22.9). So nothing here waits for an answer. A value he did not give is marked **PROVISIONAL**,
stands in one place in the code, and is in the table of §12. He sees the result, and his word replaces ours.

It replaced the caves of 3D noise (§9). It keeps decision 1 of #535, the roof, and adds the few
openings §12.22.9 allows. Decisions 2 to 5 of #535 were replaced by the giant canyons (§12.21) and stay replaced.

**Labels on numbers.** [M] measured for this design with a small stand-alone sum (not the engine). [R] from this repository, with the place.
[S] from a source, through the research report on the geology of caves. [C] calculated from the others. [E] estimated: nobody has measured it.

## 1. What the owner said

- 2026-11-09 (`ROADMAP.md`, the feature set of the world): caves may sit under water and open under water. So: most caves under a sea or
  a lake are dry, and some open in the bed and are full of water (§4.7, rule 4).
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

1. **Whole land.** No round pits. The ground is closed, but for the mouths in cliffs. Now and then (some two to a square kilometre of land) it has
   sunk: a gully with grass to walk in over, between walls of rock, and in the foot of the last wall a dark mouth as wide as the floor.
2. **Mouths in walls.** In a canyon wall and in a cliff: openings as high as the passage behind them. Where a great hall lies in a canyon's wall, the wall
   is open over its whole width: a floor under a roof of rock, with the canyon before it.
3. **Galleries he can walk.** Three to six blocks wide, three to five high, with a floor that is level from side to side and rises and falls
   along the way, a block at a time. They wind, fork and meet. Where three cracks meet there is a room. Now and then a great hall.
4. **Levels.** Four main levels near the height of the valley floor nearby, joined by sloping passages and by shafts. Under them the caves
   thin out, and some 340 blocks under the valley there are none. Deeper is solid rock for ever.
5. **Layers in the walls.** A gallery cuts through every rock layer it meets. It is wide in one rock and a narrow slot in the next, never
   closed. The bands of colour in the wall show which ore lies where (#570).
6. **Water.** Pools and lakes in rooms low down, and on one level under the valley floor a stream in the floor that runs from pool to pool.
   Here and there the bed of a sea or a lake has a round hole: who dives in finds the cave under it full of water, and behind one block
   of rock the rest of that cave is dry. No cave lets a sea, a lake or a river run empty.
7. **Dark** (`LIGHT.md`): daylight reaches 14 blocks in from a mouth.

Most caves take a few minutes to walk through. One in ten goes on for half an hour. Between two caves there is rock: he digs.

## 3. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| What is a crack? | An edge of a jittered grid of 96 blocks that stands at an angle to the map's axes, a pure function of the seed and the place. It is a line on the map and stands upright through every layer (§4.1) | His words; a chunk reads 9 to 16 nodes and nothing farther away. The angle: the pictures of set 1 |
| Where does a crack become a cave? | On storeys some 32 blocks apart. One draw per crack and storey: a gallery, a sloping passage, or nothing (§4.3, §4.4) | No water is simulated; every piece is a distance to a line, so every level of detail can ask it |
| Are floors flat? | From side to side. Where cracks meet the floor lies up to 3 blocks over or under its storey's height, and a gallery goes from the one to the other in steps of a block (§4.4) | The pictures of set 1: with every floor of a storey at one height the section was that of a building |
| Which storeys? | The valley's level nearby decides: full chance from 80 above it to 48 under it, thinning to nothing 336 under it (§4.3) | §12.22.9: the river nearby, if the cost allows. It costs one read of the maps per square of 512 blocks |
| How much? | A third of the cracks is a gallery on a main level: chance 0.33. Fewer, and most caves are a passage of a minute; more, and they grow together (§5) | Counted on the game's land |
| What does the rock do? | One number per kind of rock, 0 to 4: the share of a gallery's width and height it keeps. Never closed (§4.5) | His words: through every layer, and no rules per rock |
| Where does it open? | Where a passage comes out of a cliff or of a canyon's bare wall; in the wall of a sinkhole, where the land itself has sunk onto a cave; and under water at a drowned mouth (§4.6, §4.7) | #535 decision 1 and §12.22.9; his words of 2026-11-09. The wall: the pictures of set 3. The sinkhole: those of set 4 |
| Water? | Only what the cave rule places: lakes in bowls, a stream in a closed channel, and the water of a drowned cell. Elsewhere the sea's water stands above its bed and nowhere else (§4.7) | Water that is closed by its shape, or by its cell's own border, needs no look at its neighbours and no simulation |
| A volcano's pipe? | A piece of the same rule for a hollow, with no roof. The cracks stay out of its neck and out of the cone (§4.9) | One rule for what is hollow: the pit walk, the coarse levels and the light ask one thing |
| The coarse levels and the far land? | They draw a sinkhole as the land it is, and the open mouths of a bare wall as the pits they are. Nothing else of a cave (§8.6) | The roof: a closed cave is never seen from outside |
| The caves of the noise? | Left the game in step 5. They stay, frozen, as the caves of the picture tests' land (§9) | 70 places in the tests build that land and most of the 45 golden pictures are made on it [R]: they guard the drawing, and do not have to move |

## 4. The rules

Everything below is a pure function of the seed and the place, in integers: positions in sixteenths of a block, chances in 256ths, every
draw one hash of the maps' seed with a salt of its own from the generator's one list (`worldgen/salts.rs`). No noise, no float, no state between
calls. All numbers are chosen, not derived.

### 4.1 The cracks

- **Nodes.** The land is cut in square cells of 96 blocks (`CELL`), at an angle of 25 degrees to the axes of the map. Cell `(i, j)` has one
  node, at its middle moved by up to 24 blocks to either side along both axes of the grid.
- **The size** came out of the pictures too. With cells of 48 and 64 a storey was evenly filled with short passages. At 96 there are large
  caves that go on, with untouched rock between them.
- **The angle** came out of the pictures (§11, set 1). With the grid along the map's axes a storey looked like the plan of a town, and every
  gallery had a flat wall due north and one due south. At an angle the same draws look like the cracks they are: real rock breaks in two sets
  of joints that stand square to each other and ask nothing of the compass. It costs nothing.
- **Cracks.** Every node is joined to the nodes of the next cell along each of the two axes. So a crack is an edge of a jittered grid.
  Its line has four points: the two nodes and the points at one third and two thirds, each moved across by up to 12 blocks to either side.
  Three straight stretches of some 30 blocks, with bends of up to some 30 degrees. A crack is 100 blocks long on average [M].
- **Upright, through everything.** The line is the same at every height. The layers of #570 wind past it; the crack does not ask about them.
- **Nothing crosses.** A line stays within 36 blocks of the middle of its row of cells, so only two cracks of one node come near each
  other, and those part at the node: of 200,000 nodes drawn, none had two cracks that cross elsewhere [M]. Two cracks meet only at a node.

### 4.2 How a chunk finds them

Everything a crack carries lies inside the cells of its two nodes, and everything at a node (a room, a hall of up to 44 blocks)
inside the node's cell and the eight round it. That is a test, `no_piece_leaves_the_cells_round_its_nodes`.

So an area asks the nodes of the cells it touches and of the cells beside those: **9 nodes for a chunk in the middle of a cell, 16 at a corner**,
and for each the draws of the one or two storeys its heights touch, but only for the cracks and the nodes whose reach comes near it. That is
42 draws for a chunk of the main levels in the middle and 142 at most [M], and no valley farther than 288 blocks away is read (`READS`).
Where the chance is 0 for every storey a chunk's heights touch, it stops after one read of `V`.
(Land that sank reaches farther, 64 blocks from its node, and is asked by the columns, not by the blocks: §4.6.)
The result is a short list of pieces, each with its box, in a fixed order (cell, storey, kind): `Network::over(valley, min, max)`.

- A job (a chunk, a node of level 0 or 1 with the blocks round it) makes its list once and works out all its blocks from it, where it takes its
  tile (`WorldGen::over_caves`). What draws no block of level 0 (a coarse node, a far patch) asks
  only where a canyon's wall is bare (§4.6).
- A block asked alone (`is_solid`, a raycast) reads a memo of the last 16 lists, each for a box of 64 by 32 by 64 blocks (`CrackCaves::lone`).
  A speed, never a result (`PHASE3` §3): `a_block_is_cave_from_every_question` compares the two paths.

### 4.3 Storeys, and the valley's level

- **Storeys.** Storey `k` lies at `y = 8 + 32 k`, the same height the whole world over. A floor's row is the lowest row of air: a player
  stands with his feet in it, on the rock of row `y - 1`.
- **Floors.** At a node the floor of a storey lies up to 3 blocks over or under that height, by one draw for each node and storey (`SWAY`).
  Every piece that meets there stands on it: galleries, the ends of ramps, a room, a shaft's mouth and the foot of the shaft from above.
- **The valley's level** `V` of a place is one number per square of 512 blocks (`Maps::valley_level`): the lowest map node of the square
  (map level 3, whose pyramid of minima, kept already, holds every square of 16 nodes a side), put through the canyons'
  ground rule at the square's middle (`Maps::canyon_ground`), in blocks. A node at sea stands at the sea's level, so a coast's caves
  follow the water line and not the sea bed; the floor of a dry basin may lie 400 blocks under the sea, and its caves lie round that
  floor. Every node of the maps drains down a valley, so the lowest node is
  the floor of the lowest valley in the square: the river's level where there is a river. The canyon step lets lifted land carry its caves
  up with it, while the river's own square keeps the river's level.
- **The chance** of one draw, in 256ths, for a storey that lies `d = y - V` over the valley's level, read at the middle between the crack's two nodes:

| `d` | Chance | |
|---|---|---|
| over 80 | 0 | mountains above the valleys are solid rock |
| from -48 up to 80 | 84 (0.33) | **the four main levels** |
| -336 to -48 | `84 * (336 + d) / 288` | **the deep**: thinner with every storey, eight or nine of them |
| under -336 | 0 | no caves, to any depth |

`V` jumps at the edge of a square. That is harmless: it changes a chance, never a shape.

### 4.4 What grows on a crack

One draw `u` (0 to 255) for each crack and storey, with `c` the chance above:

| Draw | Piece | Shape |
|---|---|---|
| `u < c` | **Gallery** | Along the line, from the floor at its one node to the floor at the other: level for 4 blocks at both ends, and between them an even slope in steps of one block. So it climbs 0 to 6 blocks over its length. Width `w` 3 to 6 and height `h` 3 to 5, drawn once for the crack and storey; one in 16 is large, 7 to 9 wide and 6 to 8 high |
| `c <= u < c + c/6` | **Ramp** down to the far node | The same tube, 3 wide and 3 high, from this storey's floor at one node to the floor of the storey below at the other: one step in three blocks |
| `c + c/6 <= u < c + c/3` | **Ramp** down to the near node | The same, the other way |
| else | nothing | The crack stays shut here |

**A ramp that is drawn comes to nothing** where the storey below has no chance of its own, and where the same crack has a gallery or a ramp on the
storey below, which would take the ramp's floor away over its whole length. Four in ten go that way, so a sixth is drawn to keep a tenth. The
shortest crack there can be, half a cell, is long enough for the highest ramp: no step is more than a block (the compiler checks it).
**A passage keeps the rock under its sloping floor**, whatever else is hollow there: down to the floor at its lower end and at most six rows
of it, all along it but on the landing at its upper end. So it comes out of a great hall at its lower end on a bank of rock, and can be walked
from end to end. (The hall of another node never comes so far as a passage: not one in 400,000 drawn [M].)

At a node, per storey, with `a` the number of galleries and ramps that end there:

| At the node | Piece |
|---|---|
| `a >= 3` | **Room**: half an ellipsoid on the floor, 5 to 11 blocks in radius each way, 4 to 9 high |
| `a = 2` | one in four a small room, radius and height 4 to 6; else the galleries simply meet |
| `a = 1` | **A dead end**: one in two ends in a chamber, radius and height 3 to 5; in the others the last third of the gallery narrows to a slot |
| `a >= 2`, one draw in 48 | **Great hall** instead of the room: radius 20 to 44, 14 to 24 high. About one per 500 by 500 blocks where all four main levels are there [M] |
| `a >= 1` here and on the storey below, one draw in 4 | **Shaft**: a well of radius 2 or 3 from this floor down into the room or gallery below. Round its mouth lies a rim of floor 2 wide with 3 high of air over it: a well alone would cut every passage that meets there |

**The cross-section of a gallery.** Row `t` counts up from the floor row, 0 to `h - 1`. A block is in the gallery when its row is one of those and its
middle lies within `half(t)` of the line on the map: `w / 2` in the lower half of the rows, three quarters of that above, half of it in the top
row, and never under 12 sixteenths. So the floor is flat and the roof is an arch. Twelve sixteenths is what makes a line of blocks
that a player can walk along a slant, with no step through a corner.

### 4.5 The rock's number

Each kind of rock gets one field in its row of the rocks' table (`cubara_voxel::rock::ROCKS`, `ROCK_LAYERS.md` §4.1; in Rust and not in files, so that
`WORLDGEN_VERSION` notices a changed number): `cave: 0..=4`. It is the share, in quarters, that the rock
keeps of a piece's width and height. For a block in rock with number `n`:

```
rows  t < max(3, h * n / 4)
half  = max(12, half(t) * n / 4)        // sixteenths
```

Never under three rows: every passage has steps, and who jumps up one needs the third. A room's and a hall's radii shrink the same way, down to
the gallery that runs through them. A shaft and its rim are as wide in every rock: a well that is wide in one layer and a rim that is narrow in the
next leave no way round.

- At 4 the piece is whole. At 2 a gallery of 4 by 4 is 2 wide and 3 high. At 0 it is a slot one or two wide and three high: a player still walks through.
- The number is read **for the block itself**, by the layer it lies in. So where a boundary slants through a gallery the wall steps in or out, and the layers stand out as ledges.
- **It never closes a cave**, and it is all the cave knows of the rock. Until the layers are in the game it is 4 everywhere.

### 4.6 The roof, and where a cave opens

- **The roof** (#535 decision 1): a block is cave only at least `CAVE_ROOF` = 8 blocks under its own column's surface. Under a sea, a lake or
  a river the surface is the bed, so 8 blocks of rock lie between any water and any cave, but for a drowned mouth (§4.7, rule 4).
- **A mouth in a wall** needs no rule: where a gallery's column has its surface 8 or more above the gallery and the next column's ground is
  under it, the cave's side is open. That takes a step of 9 blocks or more between two columns: a cliff.
- **In a canyon's bare wall** (`Cover::Bare`, §12.21.2) a passage comes out as high as it is. Two blocks of rock lie over it at the least; where it
  would have fewer it has none, and that column is open to the sky from the passage's floor. Such a wall climbs 3 to 4 blocks a column where it is no
  cliff, so no roof of one height does: with 8 a gallery stops two blocks short of the air all along it. With 2, as this design first had it, it opens in
  slits, 120 of the 169 mouths of one canyon. With 1 those become holes, but where a passage runs just under the slope its roof is single blocks that hang in
  the air. (Set 3, from one spot.) An open column is a pit: its top is the passage's floor, for every level of detail (§8.6).
  In the land's own ground, a canyon's grown terraces among it, the roof is 8 as everywhere, and so it is where a wall runs on under water.
  Where the wall stands at the river of the canyon's own floor (§12.21.13) it holds that river back: its first four blocks are closed up to the river's
  level, and from there a block lower for each farther in. So a passage whose floor lies lower comes out over the water, and one walks down into it.
- **A sinkhole** is a place where the land has sunk onto a cave (`worldgen/sinkholes.rs`). No hole is cut in it. The ground itself lies lower there, with
  its grass on it, and in the bare rock of its wall the cave opens by the rule above. So whatever reads the ground of a column reads a sinkhole,
  at every level of detail, and nothing had to learn what one is.
  - Shape: a gully along the crack, two to three times as long as wide. At its head the land stands as a wall across it, 14 to 24 high, and in the foot of that wall
    the cave opens as wide as the floor, 7 to 9 blocks, and 6 to 8 high; from four blocks in the mouth narrows into the passage that leads on. Before it the floor lies level for six
    blocks, and climbs from there as grass to the land at its end, 20 to 40 blocks on and two and a half for each that it climbs. **On a hillside the low side runs out open**: the
    floor never climbs higher than the land there, so one walks in from the slope and there is no ring to climb over. The line bends by up to 7 blocks and the wall across stands
    slanted, as a crack does. The walls at the sides are sheer beside the mouth and lean back on the way up.
  - Rock: where it climbs more than 3 in 2 it is bare. It stands in blocks three columns wide and in ledges 3 to 5 high, all round at the same rows, as layers do. The floor
    before the mouth is the cave's own rock, up to a ragged edge in the grass.
  - Where: at a node with a floor 11 to 18 blocks under its ground, from which a passage leads on, with the land over all of it and over one more from its
    other end. No shaft and no great hall is there. The slope lies across from that passage, so that who comes down looks in, or it is turned from there by 30 degrees:
    whichever way the land lies best, the lower at its end the better. It lies well where the land at the end of the slope is at most 17 over the floor and no more than 8 under it, and
    the two sides of the mouth are as high as each other within 4 blocks. On a hillside that falls to one side the same shape is a scar.
  - None where the slope could not be walked, where water is near (64 blocks), in a canyon, on its floors no more than on its walls, where the floor would lie under the sea's level, or where the
    land would sink by more than `DISTANT_CAVE_DEPTH` (24), which is what the far land allows for. Of nodes beside each other that are all fit, the one with the lowest
    number has it. So no two meet.
  - That makes about two a square kilometre of land, as many round each of the four eyes of the gate [M]: 1.9 to 2.3, and 2.45 on the tests' land.
  - It is decided once for each node, from the maps alone, and kept. No draw stands before it: the land is choosy enough.
  - *Before this form* it was a bowl: every row of its slope a ring round one middle, a wall of columns each at its own height, and a room of the cave behind its foot. From the
    ground one saw a round pit with organ pipes, and not that a cave went on there.
  - *This design first had* a piece without a roof: a ramp 3 wide from the node up to the ground, which leaves a hole of 3 by 8 in the grass. From the ground that is a
    hole that somebody drilled, and every level of detail would have had to draw it as a pit. What was asked for is land that sank.
- **Two pieces have no roof**: a drowned mouth (§4.7) and a volcano's pipe (§4.9).

### 4.7 Water

**No water is simulated to make a cave, and none is needed to keep one dry.** Four rules:

1. **The seal stays** (#340 decision 5, #354): a cave cell with a neighbour column's sea, lake or river water beside it at its own height stays
   rock, and so does one within `RIVER_SEAL` under a river's bed or beside it. One block of rock, read from the four columns beside, as today.
2. **A column's own water stands above its bed and nowhere else.** Today every open cell of a wet column at or under its water is water, so a
   cave under the sea is flooded. With the roof that would fill closed caves 8 blocks under the sea bed with water nobody put there. A cave
   under the sea is air, like a mine under the sea, unless rule 4 drowns it.
3. **Cave water is placed by the cave rule, in pieces that are closed by their shape:**
   - **A lake** lies in the bowl of a room or hall: the part of an ellipsoid under the floor row, 2 to 4 deep. Water fills it up to the row
     under the floor row. Every side of that water is the bowl's rock. On storeys at least 8 under `V`: one room in three.
     Never at a node with a shaft or a ramp going down from it, or with a gallery that falls within the bowl's reach.
   - **A stream** runs on **the river storey**: the highest storey at least 8 under `V`. There every node with a piece and
     no way down has a room with a lake, a pool, whatever §4.4 drew, and every floor lies at the storey's own height: the draw of §4.3 is 0 for a node
     whose square has its river storey there. A gallery between two pools has a channel: the row under the floor row, within 12 sixteenths of the line,
     wherever the block above it is cave. One level of water from pool to pool. A channel down a gallery's steps would stand open at each of them.
   - **Which way it runs** is for the eye: towards the node whose square has the lower `V`; where they are equal, towards the node with the lower hash.

4. **Some caves open in the bed of a sea or a lake and are full of water.** One node in 20 is drawn for it. Such a
   node is **drowned** when its own column stands under still water (a sea or a lake: `water_top` set, `flow` 0), a floor `F` of its own
   lies 10 to 24 blocks under its bed, and it has a gallery or a ramp there. Not when it has a great hall on that storey (a hall reaches
   past its cell), and not when a sinkhole reaches into its cell (§4.6). With `L` the
   water's top in the node's column:
   - **The mouth**: a well of radius 2 or 3 at the node, from the bed down to the floor `F`. It has no roof (`open`), so the bed has a
     round hole, and the column's water stands on the cave's.
   - **The water**: in the node's own cell of 96 blocks, every cave block from row `F - 7` (the lowest a gallery falls inside the cell, and
     the bowls) up to row `L` is water.
     Above `L` a cave is air: a ramp that climbs out of the water under a shore comes up into a dry cave.
   - **The plug**: in the outermost ring of columns of that cell, and in row `F - 8` under the whole of it, a block that would be cave
     at those heights stays rock. One block, like the seal's. So a gallery that leaves the cell goes on dry behind a block of rock, and so
     does a shaft or a ramp that goes down.
   - **The seal works both ways**: a drowned block stays rock where a column beside it is open air at its height, or holds water that
     is not the node's own (another top, or a river's; `RIVER_SEAL` holds as in rule 1). Against the node's own sea or lake nothing is
     sealed: where a drowned gallery meets a cliff under water, it opens in it.

   **Why this is closed, with nothing followed.** A water block lies inside the ring and between rows `F - 7` and `L`. Under it is rock, the
   plug's row, or a cave block of the same cell and so water. Beside it is rock, the ring, a cave block of the same cell and so water, or a
   column's own water with the same top. Air is only above it. No cave of another cell is read, and nothing is filled step by step: what
   a block is follows from the node of its own cell, that node's column and eight hashes round it. So a chunk, a lone block, a coarse node
   and a far patch give one answer, from whichever side they come.

   About one and a half mouths a square kilometre of shallow sea or lake [C: 108 nodes a km², one in 20, 15 of 32 heights, 0.87 with a
   piece, two in three left by the eight nodes round]; fewer where the bed lies deep, since the storeys thin out under `V` (§4.3), and
   none under a river. A drowned cell holds some 1,500 to 4,500 blocks of water [E].

So the river storey lies at least 8 blocks under every valley floor near it and never meets the river above. A stream neither starts nor ends in the open.

### 4.8 Depth

The deepest storey with a chance lies less than 336 blocks under the valley's level. Under it the cracks are shut. The rule holds
at 20,000 blocks down as at 400: a chunk there finds a chance of 0 from one read of `V` and makes no list.
What changes with depth besides is #570's: the size of the clusters.

### 4.9 A volcano's pipe

A volcano has a hollow of its own (`VOLCANOES.md` §5.2): a winding pipe from the crater down without end, chambers beside it, and side
tubes. It is no crack, and it is no second rule either. **It is a piece of the one rule for a hollow** (§6), asked in the same place by the same readers.

- **Its shape** is the volcano's (`volcano/pipe.rs`): air in the pipe, the chambers and the tubes. `shape` answers it before the cracks are asked.
- **It has no roof**: `open` is true in the pipe. So a crater is open to the sky. `pit_floor_over` walks down it, and `Column::top` is the
  first floor under the crater, a ledge or a bend, within the 256 blocks that design proves and `PIT_FLOOR_SEARCH` walks. `row_is_cave`
  shows it at the coarse levels as the pit it is, and the light's tops follow from the same answer.
- **The cracks refuse the neck, and all rock above the old land.** Within 10 blocks of the pipe and 6 of a chamber or a tube, and in every
  block a cone has laid on the land (`y` above the land as it is without the cone), the cracks' shape is rock. No gallery, room, ramp or
  shaft enters either: no cave leads into the pipe and none lies in the cone. A gallery that runs up to the neck ends against basalt, and
  a side tube ends blind in it.
- **No sinkhole and no drowned mouth** at a node where a cone raises the node's column or a column of the sinkhole's.
- **Its lava** is not this rule's. The generator says air, and what holds lava is asked of the tick (that design's §6).

A job asks the volcano only where its box comes within 500 blocks of a pipe's axis or lies under a cone; elsewhere it is one compare.

Tests, in whichever of the two designs lands second: `a_crater_is_open_to_the_sky` (`Column::top` of every column of a pipe's mouth is
the floor the sky sees, from a column, from `row_is_cave` and in a far quad; catches a pit walk that asks the cracks alone) and
`no_gallery_enters_the_neck` (no cave block of the cracks within 10 blocks of a pipe, 6 of a chamber or a tube, or above the old land
under a cone, over 100 pipes; catches a crack that is asked before the volcano).

## 5. How it is to be in one

The lengths and shares below were counted by `examples/cave_plan`, from the real rule on the game's own land: 64 km² round the
four eyes of the gate, in step 1 and again in step 5, on the land of world version 9 (these numbers). The design began with a sum on an endless lattice with no land over it. Real caves came out shorter, since the ground
cuts the two highest storeys off in every valley, so the chance went up from 0.30 to 0.33.

| | |
|---|---|
| **Headroom** | A gallery is 3 to 5 high and 3 to 6 wide in rock of number 4. Never under 2 high and 1 wide: the player is 1.8 by 0.6 [R: `physics.rs`]. Nobody crawls |
| **The floor** | Level along a whole storey. A ramp takes one step in two blocks; a jump clears 1.27 [C from `JUMP_SPEED` and gravity] |
| **A shaft** | A drop of some 25 blocks into the level below. A way down for who builds or brings water; a way up for who stacks blocks |
| **How much cave** | 9.0 and 8.6 km of passage per km² on the two lower main levels, 6.6 and 3.7 on the two over them, which come out of the ground in places. 41 km in the deep, all its storeys together. Open space is some 0.7% of the rock of the main levels [C], against 5.4% of all rock today [M] |
| **Meeting a cave by digging** | A level tunnel at a main level's height meets a gallery every 240 blocks on average [C]. One shaft in five or six dug straight down through all four main levels falls into a cave [C] |
| **How long a cave is**, walking every passage once at 5 blocks a second | On the main levels a quarter of all passage lies in caves under 370 blocks (a minute), half under 1,160 (4 minutes), a quarter over 4,200 (14 minutes), a tenth over 10,300 (34 minutes). The longest in 64 km²: 29 km. (In step 1, on the land of before: 360, 1,030, 3,200, 7,700 and 26 km) |
| **For who climbs down shafts** | Nearly all of it is one cave. One place in four that can have a shaft has one (`SHAFTS`), and that joins every storey to the next. Fewer of them keep the caves apart for him too: at one in 16 half of the passage lies in caves under 2.3 km and a tenth over 25 [M, no land over it]. Stepping off the edge kills him: a fall of 32 blocks |
| **In the deep** | Half of the passage lies in pieces under 420 blocks, a tenth in caves over 3,900. Short lone passages, found by digging |
| **Dead ends, rooms, loops** | Of the nodes on the main levels that have a passage 44% are dead ends, 38% lead on, and at 18% three or four ways meet in a room. 34% of all passage lies in a cave with a loop (counted before the mountains of #357: their valleys lie deeper and cut more caves in two, 26% on five lands against 29% on the same five without them) |
| **Seeing ahead** | A crack bends every 33 blocks. At half of the places in a gallery one sees no farther on than 27 blocks, at one in ten over 52, and nowhere more than 127 |
| **Ways in** | The mouths of a canyon's wall (15 a kilometre of wall, §10 step 2) and two sinkholes a square kilometre of land (1.9 to 2.3 round the four eyes of the gate, 2.45 on the tests' land). Each leads on under the ground for a hundred blocks and more |
| **Where he must dig** | Inside a system: only where the roof cuts a gallery short under rising ground. Between systems: always. From a dead end, 100 blocks on along the same line stands the next node, and three times in four it has a cave [C] |
| **Why 0.33** | At 0.25, 0.30, 0.33 and 0.35 half of the passage lies in caves under 470, 750, 1,160 and 1,920 blocks, and a tenth in caves over 1,800, 4,200, 10,300 and 24,900. 0.33 gives the minutes §2 promises; at 0.35 one in ten goes on for over an hour |

**What the walls show.** A cave adds nothing to the rock's rules; it cuts the rock open.
- The bands of colour of the layers it runs through (#570 decision 6). A gallery of 100 blocks under folded land crosses several.
- The layer's ore where a cluster is cut. #570 measures a cluster's size by the distance to the open land, and a cave's wall is not land.
  So a mouth shows the small clusters of the surface, and a gallery 200 blocks in shows what 200 blocks of digging would have shown.
- Wide and narrow: he reads the rock's number from the cave's shape before he knows the rock.

## 6. The data, and the one rule

```rust
// crates/world/src/worldgen/cracks.rs
pub const CELL: [i64; 2] = [87 * 16, 41 * 16];   // from a cell to the next along the grid's first axis, in sixteenths: 96 blocks at 25 degrees
pub const STOREY: i32 = 32;          // blocks between storeys
pub const STOREY_BASE: i32 = 8;      // storey k lies at STOREY_BASE + STOREY * k
pub const SWAY: i32 = 3;             // a node's floor lies up to so many blocks over or under that
pub const GALLERY_CHANCE: i32 = 84;  // of 256, on a main level
const MAIN_ABOVE: i32 = 80;          // the main levels: storeys from MAIN_BELOW under V up to MAIN_ABOVE over it
const MAIN_BELOW: i32 = 48;
const DEEP_END: i32 = 336;           // no chance from here under V
const RAMP_SHARE: i32 = 6;           // a ramp each way is drawn at the gallery's chance / RAMP_SHARE; six in ten of them are built
const SHAFTS: i32 = 4;               // one in so many; HALLS 48. Step 6: LAKES 3, DROWNED 20
// Step 6
const DROWNED_DEPTH: [i32; 2] = [10, 24];    // a floor under its node's bed, for a drowned mouth
const DROWN_UNDER: i32 = 7;          // a drowned cell's water starts this far under its node's floor row: the lowest floor in the cell, and a bowl
const RIVER_STOREY_UNDER: i32 = 8;   // the river storey lies at least this far under V

// map/maps.rs
pub const VALLEY_SQUARE: i32 = 512;  // one valley's level per square
// caves.rs, step 2
pub const CAVE_ROOF: i32 = 8;        // #535 decision 1. The only one that is not PROVISIONAL
pub const BARE_ROOF: i32 = 2;        // over a passage in a canyon's bare wall: so much, or none

/// One thing that cracks have become. Places in sixteenths of a block.
pub enum Piece {
    /// A gallery or a ramp, from the floor at its one end to that at the other. `shut`: the ends that narrow.
    Passage { line: Line, floors: [i32; 2], wide: i32, high: i32, shut: [bool; 2] },  // step 6: a channel and its flow
    Room    { at: Place, floor: i32, radii: [i32; 2], high: i32 },                    // step 6: how deep its lake is
    Shaft   { at: Place, floors: [i32; 2], radius: i32 },                             // step 6: open, a drowned mouth, no roof over it
}

/// The cracks of a world: a function of the maps' seed and the place.
pub struct Network { /* the seed, and for the pictures another cell, chance or sway */ }

/// What an area reads of them: the pieces whose boxes meet it, ordered by cell, storey and kind.
pub struct Cracks { /* Vec<(Reach, Piece)> */ }

impl Network {
    /// `valley`: V of a square. Step 6 adds `ground`: a column's surface and its water, asked only for a node drawn for a drowned mouth.
    pub fn over(&self, valley: &dyn Fn([i32; 2]) -> i32, min: [i32; 3], max: [i32; 3]) -> Cracks;
    /// Step 6. The drowned mouths alone, for a job that makes no level-0 blocks (a coarse node, a far patch): one hash a node.
    pub fn open_over(&self, valley: .., ground: .., min: [i32; 2], max: [i32; 2]) -> Cracks;
    /// For a sinkhole: a node's floor in some rows, and the passages that lead from it. And those that lead on from the end of one.
    fn ways_in(&self, valley: .., node: [i32; 2], rows: Range<i32>) -> Option<(i32, Vec<WayOn>)>;
    fn ways_on(&self, valley: .., way: &WayOn) -> Vec<WayOn>;
}

impl Cracks {
    pub fn is_empty(&self) -> bool;
    /// The shape alone: no roof, no seal. `number` is asked only for a block inside a piece. Step 6: rock, air or water (`Hollow`).
    pub fn shape(&self, x: i32, y: i32, z: i32, number: &dyn Fn() -> u8) -> bool;
    /// The same for a whole box of up to 64 rows, a column at a time: a chunk's 4,096 blocks for the price of some hundred alone.
    pub fn carve(&self, area: Reach, number: &dyn Fn([i32; 3]) -> u8) -> Carved;
    /// Step 6. Whether the block lies in a piece without a roof.
    pub fn open(&self, x: i32, y: i32, z: i32) -> bool;
    /// Step 6. The rows of water of the block's own cell, `[F - 7, L]`, where that cell's node is drowned (§4.7, 4).
    pub fn drowned(&self, x: i32, z: i32) -> Option<[i32; 2]>;
}
```

**The one rule for a block**, in `caves.rs`, in place of `cave_at`:

```
shape(x, y, z) =
    Air                  in a volcano's pipe, chamber or tube (§4.9)
    Rock                 in a volcano's neck, and above the old land under a cone: no crack is asked there
    the cracks' shape    otherwise
open(x, y, z)  =  in a volcano's pipe, or in a piece of the cracks without a roof

hollow(x, y, z, own, beside) =
    Rock                 if y > own.surface                          // not ground at all: `level0` has answered already
    Rock                 if shape(x, y, z) is Rock
    Rock                 if y > own.surface - roof(own) and not open(x, y, z)             // the roof. In a canyon's bare wall: 0 where fewer
                                                                                            // than BARE_ROOF blocks lie over a passage, else none is asked
    in a drowned cell, for F - 8 <= y <= L (§4.7, 4):
        Rock             if y = F - 8 or the column is in the cell's outermost ring       // the plug
        Rock             if a column beside is open air at y, or holds water that is not the node's own
        Water            otherwise
    Rock                 if the seal says so (§4.7, 1)
    shape(x, y, z)       otherwise: Air or Water
```

After step 2 that is `WorldGen::is_cave`: the cracks' shape under the roof, or in a bare wall. What is drowned or a volcano's comes in with the step that makes it.
**A sinkhole is not in it at all**: `own.surface` is the sunk ground, its wall is bare rock (`Cover::Bare`), and the room under that is one more piece of the list.

What reads it:

| Reader | With the noise's caves | With these |
|---|---|---|
| `WorldGen::level0` (the cell rule, #340 decision 4) | `cave_at`, then flood or seal | `hollow`. `Water` only from the cave; a wet column's own water only above its surface (§4.7, 2). The seal's test of a wet neighbour loses its `cave_at` half |
| `WorldGen::generate`, `block_at`, `is_solid`, `solid_on` | through `level0` | unchanged |
| `pit_floor_over`, so `column().top` | a walk down while `cave_at` | the same walk, started only where the surface block is hollow: an open wall, a drowned mouth, a crater |
| `row_is_cave` (the coarse levels, §9.4) | `cave_at` for every block of the row | `open` for every block of the row: drowned mouths and craters only (§8.6) |
| `WorldGen::generated_water` (§8.2) | none: a reader takes the column record | below a column's bed, the cave's water: a bowl's, a stream's with its direction, a drowned cell's |
| `cave_opens_only_where_level_0_does` (§9.12) | | unchanged |
| `WorldGen::ground_at`: a column's surface, water and cover | the land | the land, and where it sank the lower ground (step 4). The quads wider than 16 blocks read it as it was |
| `WorldGen::over_caves` (new) | | the blocks of a job worked out in one go, a bit each: a chunk's 4,096, or a node's of level 0 or 1 and the row of blocks round it |
| A block asked alone | the noise | the pieces round it, kept for the last 16 boxes of 64 by 32 by 64 blocks. All generators of one world share them |

`valley_level(square)` is a function of `Maps` (`map/maps.rs`), cheap enough to be worked out anew each time it is asked. A job makes ready what
it reads before it starts: the levels of the squares that come within `READS` blocks of it, or of the box round a block it asks alone
(`Maps::prepare_valleys`, from `WorldGen::prepare`), and nothing more of the land there. So nothing is made in the middle of one. That is a job of level 0 or 1.
A coarser one reads caves only in a bare wall. What a canyon's is made from has the valleys round it, and what decides a sinkhole reads them. So a job up to
quads of 16 blocks makes ready the sinkholes near it, with the land that they and their neighbours look at (`WorldGen::prepare_sinkholes`).

**Every generator over a world's maps has the caves** (`WorldGen::with_maps`): the server, the client, the far land and each worker make theirs over
the same maps, so all of these have the same caves. (In steps 2 to 4 a switch stood in the maps.)

## 7. Cost

**What the noise costs today.** Nobody has timed it alone. A level-0 chunk that holds the surface takes 0.05 ms at the median on the M3
[R: `BENCHMARKS.md`, `--bench worldgen`, quiet runs of 2026-12-16]. If its 256 columns cost what a column of the old land costs (0.09 µs),
27 µs are left for some 2,048 blocks of ground: at most 13 ns each, for one cave sample and, low down, one ore sample [C]. A chunk of solid
rock asks twice as many. So: **at most 27 µs a surface chunk and some 50 µs a chunk of rock [C]**, eight hashed corners for every block of ground.

**What the cracks cost.**

| Work | Budget | How estimated |
|---|---|---|
| A chunk with no piece in reach (seven in ten on the main levels, every one elsewhere) | **1 µs** | 42 draws in the middle [M] and a few box tests. Where the chance is 0, one read of `V` |
| A chunk with a gallery | **15 µs** | 256 columns against three stretches of line, then some 800 blocks: a compare each and the rock's number [E] |
| The mean chunk of the main levels | **4 µs** | 28% have the box of a piece in reach [M] |
| A column | less than before | no cave sample; the pit walk only in an open wall. A test of the distance to a sinkhole, in the jobs that one reaches. (Asked alone at a place where nothing has been asked before it decides the sinkholes near it first: 2.5 µs a column over the first hundred, against 0.9 [M, GitHub's Linux]) |
| A coarse node | less than today | `open` is a box test; today one noise sample a cell |
| A block asked alone | **30 ns** with the memo warm | one probe and a box test [E]; today one noise sample, some 10 ns [C] |
| A node, for its sinkhole | **0.05 ms**, once [M, GitHub's Linux] | one read of the ground; for one in seven some twenty more [E], and for the few that are left one look over 128 by 128 blocks, whichever way the slope lies. The last 4,096 are kept |
| A drowned node | **36 µs**, once | one node in 20: one read of its column, and eight hashes more for a node that passes. A block in its cell: three compares, and the four columns beside, which the seal reads already [E] |
| A volcano's pipe | one compare a job outside its reach | within 500 blocks of an axis the price is `VOLCANOES.md`'s (its PR 3 measures a chunk with a pipe) |
| `valley_level` | **1 µs** a square, once | a few reads of the minima kept per region [R: `Maps::node_range_in`]. It may make a level-3 region the tile needs anyway |
| Memory | a few hundred bytes a job; 16 lists in the scratch | |

**The budget in one line:** generation of a level-0 chunk gets no slower at the median or at p99 of `--bench worldgen`, and the cave's share of it stays under 4 µs.
**Step 1 measured it first**, on 1,000 chunks of the main levels round the four gate eyes (`examples/cave_plan`). GitHub's Linux, a shared and slower
machine, gave in two runs 0.9 and 1.3 µs for a chunk with nothing in reach; 5.2 and 8.2 µs for one with pieces, its 4,096 blocks included; 2.1 and
3.2 µs for the mean chunk; 0.8 and 1.0 µs for the pieces of a block asked alone; 0.1 µs for a valley's level. **Step 2 measured where every column asks the most**,
the nodes that a canyon's wall runs through, there too (`examples/cave_mouths`): 0.39, 1.8, 3.2 and 8.0 ms at the levels 0 to 3, against 0.46, 1.9, 3.4 and 9.3 with
today's caves. A laptop's numbers are pending, and they are the ones that count. Step 5 adds the `--bench worldgen` and gate rows.
**Step 5 measured what a player waits for**: a new world through the game's own loop, five starts on `main` and five with the caves by turns, in one release run
there (one mesh worker). Its first land is there after 3.93 s against 3.83, as the first job decides the sinkholes near it, and all within 8 chunks after 25.8 s against 26.5.

**Triangles.** Cave walls were 23.3% of the quads of a scene in September [R: `BENCHMARKS.md` ⁴⁷]. With an eighth of the open space, and none
above the main levels, they should be a few percent [E]. Step 5 counts with `examples/geometry_census`, no GPU needed.
**The peak**, the eye that misses the gate today [R: ¹³⁵], gets nothing added: its rock lies above the main levels.

## 8. How it meets the other designs

### 8.1 Light (`LIGHT.md`, branch `design/light`)

- **Neither waits for the other.** LIGHT's step 7 makes caves dark whatever shape they have; this design reads no light.
- `land_top` reads `Column::top` (LIGHT §5.1). That is the surface everywhere but in an open wall, where it is the passage's floor: the pit it names already.
- **Sky light enters a cave at a mouth and nowhere else**: in a cliff, in a canyon's bare wall or in a sinkhole's. A closed cave is sky 0 throughout: one value, so its faces merge.
  LIGHT counted 130 of 308 chunks that need a flood in hills with caves [M, LIGHT §5.3]. With a roof over every cave that share should
  fall [E]. Step 5 here counts it on the game's land and hands it to LIGHT's step 7, whose own first commit wants a cave country to count on.
- **Coarse light** (LIGHT §5.4) is weakest in a bent cave mouth at a coarse level. The coarse levels draw nothing of what lies behind one.
- Cave water is dark and changes no light (LIGHT §9.2, §9.3). No cave piece emits light: there is no lava in a cave.
- This design leans on `CAVE_FLOOR` (LIGHT §6.3) staying where the rock can just be told, until the torch exists: the colours of the layers in a wall are how he reads a cave (§5).

### 8.2 Flowing water (`WATER_FLOW.md`, not in main; #345 to #347)

What the caves need from it:

1. **Generated cave water is the sea's block, and pinned like all generated water** (`WATER_FLOW.md` D4): it stays as generated, and
   only feeds what a player opens beside it. Nothing is simulated at generation or at load.
2. **Nothing assumes one body of water in a column, or that water sees the sky.** A lake lies under dry ground, and may lie under a river.
   The column record's `water_top`, `fill16` and `flow` stay the surface water's. **One function says what generated water stands in a
   cell**: `WorldGen::generated_water(x, y, z)` (`WATER_FLOW.md` §7.1). Above the column's bed it answers from the column record, below
   it from the cave. Both designs call it by that name, and no reader takes the column record for a cell under a bed.
3. **Water in a bowl stays in the bowl.** Under #345's rules it does: a source stays, and flow needs an open neighbour. Lakes and channels
   have none (`cave_water_is_held`). If the water design makes water that can run out, it says what feeds a lake, and the caves mark their pools as springs.
4. **A direction for a generated water cell that is not its column's** is in that same answer: under a bed `generated_water` gives a
   stream its own `flow`, the eight directions of #347 decision 2, and a pool or a drowned cave 0. How full a stream's top block stands
   (`fill16`) is in the same answer, and step 6 sets it with the stream's look. The mesher reads it for a top face of
   generated water under the ground, the flow rule for the cell's class. Without it a stream looks still. It is still right.
5. **What happens when a player digs through the seal's one block** is the flow rules' own, within their budget. The caves ask nothing more.

Not asked: waterfalls under the ground, water that rises to a level, a current that pushes.

### 8.3 Rock layers and ores (#570)

- One more field in a rock's file: `cave`, 0 to 4. PROVISIONAL: a third of the kinds 4, a third 2, a third 0 [S: the report's start value].
  Which kind gets which is chosen with pictures in step 7.
- The caves ask a block's layer only inside a piece's box, through one function, `rock_number(x, y, z)`. Until #570's layers exist it returns 4.
- A cave is no surface to a cluster (#570 decision 8 reads the columns' ground). Where the land sank that ground is the
  sunk one, so the rock of a sinkhole's wall shows what any cliff does. In an open wall it is the `surface`, not the `top`: a passage 3 wide must not shrink the clusters round it.
- Steps 1 to 6 do not wait for #570. Step 7 comes after #570's step 2, and goes on in the game with #570's own step 4.

### 8.4 Canyons (§12.21)

- A storey is one height, so the mouths in a wall lie in rows. Few passages reach a wall, so what he sees is a mouth here and there (set 3).
  A passage comes out of bare rock as high as it is (§4.6).
- `V` goes through the canyons' ground rule: lifted land has its main levels under its own ground, and the squares on the river keep the
  river's level, whatever floor the canyon has (§12.21.13). A wall 390 high shows the plateau's levels high up and the river's low down, with the thin deep of the plateau between.
- **A canyon stays an obstacle.** A mouth is a hole in a wall: he climbs or builds to it, or walks in from the terrace beside it. No piece is made to join rim and floor. A chain of
  ramps and shafts down ten storeys of the deep is possible and rare [E]; `the_ways_up_a_canyon_through_its_caves` walks
  the test canyons block by block, into every mouth and out of every other (step 5). Along 68 km of the narrow one's wall and 54 km
  of the wide one's there is no way up, with the caves or without.

### 8.5 The sea, rivers and lakes

- 8 blocks of rock under every bed (the roof), and one block of rock beside any water at its height (the seal). Both exist; `RIVER_SEAL` stays.
  The one way through a bed is a drowned mouth (§4.7, rule 4), and its water is the cave's own behind a plug: nothing of the sea or the lake is taken.
- Lakes above the sea (#354's second part) need nothing new: they come in through the same `Ground::water` the seal reads.
- A coast's cliff has mouths above the water line. Under it they stay shut behind the seal's block, but in a drowned cell, where a gallery
  that meets a cliff under water opens in it.

### 8.6 The coarse levels and the far land

- **A sinkhole is ground**, so everything that draws ground right draws it, up to quads of 16 blocks. A wider quad has the land as it was: it is wider than
  the floor of one, and is drawn from so far away that one is a few pixels.
- **An open mouth in a bare wall is a pit**, from the floor of its passage up: `Column::top`, `cell_top`, the nesting rule, the morph, the far tops. A coarse cell over it stands lower by the share of its columns that
  are open, so a hall that lies open in a wall is a notch from as far as the wall is drawn. Its overhang, and the passage behind it, are level 0's.
  Quads wider than 16 blocks draw the wall whole: their ground is not the blocks'.
- **A drowned mouth is a pit under water.** A coarse level and the far land draw the bed lower there and nothing more: a pit's cell at or
  under its column's water is water at every level (`a_drowned_mouth_is_water_at_every_level`, step 6). **A crater** is a pit too (§4.9).
- **Nothing else of a cave is drawn beyond level 0.** A closed cave cannot be seen from outside. Today a coarse node asks the noise for every
  cell within 24 blocks of its ground and draws faces nobody sees.
- **The gap:** what lies under a roof, a gallery's mouth in a sheer wall or the dark behind an open one, shows from level 0's distance, some 100 to 130
  blocks, and not from across a wide canyon. Step 8.

### 8.7 Trees and the start

No tree stands where the land sank (`tree_may_grow`): not in the way of who walks down, nor before the cave. The start looks for gentle land and keeps away
from pits (`pit_near`, as today), and a sinkhole is neither.

### 8.8 Volcanoes (`VOLCANOES.md`)

§4.9: the pipe is a piece of `hollow` with no roof, and the cracks stay out of the neck and out of the cone. Whichever design lands first
asks the pipe where the other will: before `hollow` exists, in front of `cave_at` in `level0`; after it, in `shape`.

## 9. The caves that were there before

**What went from the game in step 5:** the noise rule (`cave_at`, `CAVE_FREQ`, `CAVE_THRESHOLD`, `CAVE_SEED_MIX`, `density_at` with its cave term), the
round pits it opened in the ground (#535's complaint), and the flooding of every cave under a wet column.

**What stays, unchanged:** the cell rule and the seal (`level0`), `pit_floor` and `Column::top`, the coarse rule and its two guards
(`row_is_cave`, `cave_opens_only_where_level_0_does`), `DISTANT_CAVE_DEPTH`, the visibility search. That is the machinery that draws a hole
in the ground right at every distance, and an open wall, a drowned mouth and a crater need all of it.

**Frozen for the tests:** the noise rule stands, to the bit, in `worldgen/test_caves.rs` behind the `test-land` feature, beside
`test_land.rs`, and is what `WorldGen::over_test_land` answers with. `scripts/check-architecture.sh` has the same rule for it as for the
old land, with a fixture under `scripts/selftest/`. Why: that land exists so that the pictures guard the drawing and not the land (its own
header says so). 70 places in the tests build it [R]. Its noise opens a pit in about one column in twenty [C from the 5.4%] to test the
pit machinery on, where the game has an open wall here and there. The game is never built with it, so the game has one cave rule (`ARCHITECTURE.md` rule 5).
For new pictures the test land can also be made with the cracks (`over_test_land(..).with_cracks()`, behind the same feature: all that is left of the
switch of steps 2 to 4); its `V` is then that land's base height, 24.

**Worlds that exist.** `WORLDGEN_VERSION` is 16 since step 5 and goes up again in step 6 (the lead gives the numbers; a step that lands
beside another change of the land shares its number). A save of an older version is set aside untouched and a new world starts, as at
every change of the land (`set_aside_as`; `a_save_of_worldgen_version_4_is_set_aside_untouched`). There is no migration: an old world's
edits were made round caves that are gone.

**Tests, in three groups.** The first commit of step 5 flips the switch and lists every test that goes red, by group, before any is touched.

| Group | Which | What happens |
|---|---|---|
| A. The machinery, on the game's land | Those that build `WorldGen::new` and need many pits or coarse caves: `a_coarse_cell_is_cave_only_where_all_its_ground_is`, `a_cell_over_a_pit_sinks_by_its_share_of_the_depth`, `a_coarse_top_shows_pit_floors_in_the_share_level_0_does`, `a_pits_floor_is_the_first_ground_under_the_carved_surface`, `a_far_top_shows_pit_floors_in_the_share_level_0_does`, `tests/coarse_cave_openings.rs`, the pit tests of `morph.rs`, the cave eyes of `visibility.rs` | Move to `over_test_land`. Their assertions do not change. Each also runs once on a land with sinkholes, found by rule (`places::sinkhole`) |
| B. The game's caves | `no_cave_opens_into_a_river_or_beside_it`, `a_cave_cell_by_a_river_is_sealed_to_the_depth_and_no_further`, `trees_do_not_grow_on_stone_or_in_caves`, `spawn_is_on_the_surface_not_in_a_cave` (its seed was picked for a noise cave), the flooded caves in `world.rs`'s fixtures | Rewritten for the cracks, at places found by rule (`places::gallery`, `places::mouth`) |
| C. Pins | The world hashes of `sim/tests/determinism.rs` and `server/tests/survival_replay.rs`; triangle counts in `world.rs` | New values, each with the old one and the reason in the PR |

**Golden pictures.** On the test land none moves: `the_test_land_keeps_its_caves_bit_identical` holds a hash of 200 of its chunks to the value from
before. The four made on the game's own land (`maps_coast`, `maps_horizon`, `maps_mountains`, `morph_level_1`) may change where a round
pit shows today; the PR lists each with both pictures and says why the new one is right. New: `cave_gallery`, `cave_mouth_in_a_wall`,
`sinkhole_from_the_ground`, `sinkhole_from_the_air`, `cave_lake`.

## 10. Building it

```
1 cracks as data --> 2 galleries and rooms --> 3 ramps, shafts, halls --> 4 sinkholes, every level --> 5 on in the game --> 6 water
                                                                                                          '--> 7 the rock's number (after #570's step 2)
                                                                                                          '--> 8 mouths from afar (to be designed)
```

Each step is one PR, but for steps 3 to 5, which are one together. Until step 5 they stood behind a switch, off in the game, with a flag
`--caves cracks`. Every new test is seen red once, with a table "injected, caught by" in the PR.

**Step 1. The cracks as data, with pictures and counts.** *Nothing in the game changes.* **Built.**
- Sees: the plan of a main level and a section through a hill, as pictures (§11, set 1).
- Files: `worldgen/cracks.rs` (new: §4.1 to §4.5 and §4.8), `worldgen/salts.rs`, `map/maps.rs` (`valley_level`),
  `crates/world/examples/cave_plan.rs` (new: writes the pictures; prints §5's table from the real rule on the land round the four gate eyes;
  times `over`, `shape` and `carve` for 1,000 chunks, §7). Ramps, shafts and halls are in the data already: a plan without them shows no caves
  that hang together, and the walks past a shaft and down a ramp found three faults in the rules that no picture shows.
- Tests: `cracks_are_the_same_from_any_area` (a chunk, a node, one block: the same pieces) catches a draw that depends on the job.
  `no_piece_leaves_the_cells_round_its_nodes` catches a chunk that misses a piece. `a_piece_keeps_to_its_box_and_shrinks_with_the_number`.
  `a_box_is_what_its_blocks_are`. `two_cracks_meet_only_at_a_node`.
  `the_draws_keep_their_shares` (galleries, ramps, rooms over 100,000 cracks) catches a wrong chance or a salt used twice.
  `nothing_under_the_deep_and_nothing_over_the_main_levels`, also 20,000 blocks down. `a_passage_can_be_walked_from_end_to_end` (a box of 0.6 by
  1.8 from node to node, at the numbers 0, 2 and 4, for 200 galleries and 200 ramps: alone, with everything round them in place, and out of the largest
  great hall at their lower end) catches a step through a corner, a step of two, a roof under 3 and a floor that a hall takes away. `a_passage_narrows_only_to_a_dead_end`. `a_shaft_ends_in_open_cave` and
  `every_way_out_of_a_node_can_be_reached_on_foot`, with everything round them in place and in rock whose number changes every few blocks.
  `a_chunk_asks_some_dozens_of_draws`. `the_network_is_the_same_on_every_system`. In `maps_tests.rs`: `a_valleys_level_is_the_lowest_node_of_its_square`
  and `a_canyon_lifts_the_valleys_level_with_its_land`.

**Step 2. Galleries and rooms in the blocks.** **Built**, with the ramps, shafts and halls of step 3: they are pieces of the same list.
- Sees: a gallery from inside, a room, a mouth in a cliff.
- Files: `worldgen/caves.rs` (`is_cave`: the roof and the pieces), `worldgen/mod.rs` (`level0`, the seal's test, `prepare`), `map/maps.rs` (`prepare_valleys`,
  and the switch, which stands in the maps, so whatever makes a generator of a world has its caves), `world.rs`, `sim` and `server` (a loaded world keeps them),
  `app` (the flag). With the switch on, no coarse level draws a cave, and every column's top is its surface but in a canyon's bare wall.
- Tests: `a_block_is_cave_from_every_question` (a chunk, a lone block, `is_solid`, a cold and a warm memo; and nothing is hollow but along a crack).
  `the_roof_holds` (8; in a bare wall 2 or none). `no_cave_under_a_bed`, `no_water_stands_beside_a_cave` and `the_seal_holds_water_from_a_cave`, on the game's
  land and the rock world. `a_cave_under_the_sea_is_air`. `the_ground_is_whole` (no column's top is under its surface but in a bare wall, and there it is a
  passage's floor). `every_level_stands_in_an_open_wall`. `no_coarse_node_draws_a_cave`.
  `every_valley_a_job_reads_is_made_ready`, `a_prepared_job_finds_its_valleys_made` and `a_canyons_wall_brings_the_valleys_round_it`.
  (Two more held the switch, and went with it in step 5.) Goldens `cave_gallery`, on the test land, and
  `cave_mouth_in_a_wall`, in a canyon: the test land has no wall steep enough.
- Counts, by `examples/cave_mouths`: 22 mouths a kilometre of canyon wall, 99 of them in 4 km² of one canyon. 93 are two blocks high or more, and
  66 of those can be walked into from the ground beside. Two of the 66 lead on foot to a great hall, the nearer one after 223 blocks. (With
  a roof there of 2: 169, 49 and 22. Of 1: 103, 82 and 55. Of 8: 40 and 38.) None in a square kilometre round each of the four gate eyes, where no
  canyon is. On the land of world version 9 the canyon nearest the origin is another: 15 a kilometre, 143 in 4 km², 129 of them two high or more and 103 on foot.
  Five of those lead on foot to a great hall, one of them after 7 blocks. Fewer than one per 2 km of wall would have asked for the open wall under any column that stands 6 or more above its
  lowest neighbour.

**Step 3. Ramps, shafts and great halls.** **Built.**
- Sees: a way down on foot, a shaft into a room, a hall.
- They are in the data since step 1, with their walks, and in the blocks since step 2: one list of pieces, one rule for a block. What was left is
  `systems_are_as_long_as_the_sum_says`, the pieces joined into systems over 17 km² round the origin. A quarter of the passage lies in caves under
  314 blocks there, half under 945, a quarter over 2,160 and a tenth over 3,893, and the shares of §5 hold within 4 in 100. The bounds are those lengths, a sixth more or less.
  (Before world version 9: 306, 887, 1,981 and 5,120. A dozen caves at the most decide the last.)

**Step 4. Sinkholes, and every level of detail.** **Built.**
- Sees: a sinkhole from the ground and from the air, near and far (§11, set 4).
- Files: `worldgen/sinkholes.rs` (new: where the land sinks, and how far), `cracks.rs` (`ways_in`, `ways_on`: where a node's passages lead), `caves.rs` (the room under
  the wall is one more piece), `mod.rs` (`ground_at`; a job's sinkholes; `prepare`), `trees.rs`, `places.rs` (`sinkhole`), `crates/world/examples/sinkholes.rs`
  (new: counts them, times them and says where to stand to see one).
- No level of detail had to learn anything: the coarse nodes, the far patches, the morph, the light and a step on foot read the ground.
- Tests: `sinkholes_are_few` (1.5 to 2.5 a km² of land, and no two meet). `a_sinkhole_keeps_to_its_reach`. `the_ground_is_whole_but_for_sinkholes`.
  `a_sinkhole_lies_well_on_the_land` (grass down the whole slope, rock over the cave, both sides as high). `a_sinkhole_is_dry`.
  `a_sinkholes_walls_are_rock_in_ledges_and_cells`. `a_node_asks_for_the_land_round_it_once` (however many ways its slope could lie).
  `a_sinkholes_cave_has_a_mouth_to_walk_into`. `who_comes_down_a_sinkhole_looks_into_its_cave` (from half way down the slope, eight blocks behind the foot of the wall and more).
  `a_sinkhole_can_be_walked_in_and_out` (all of 17 km²: down the slope and 100 blocks on under the ground, by steps of one).
  `every_level_stands_in_a_sinkhole`. `no_tree_stands_in_a_sinkhole`. `a_prepared_job_finds_its_sinkholes_decided`.
  `the_sinkholes_are_the_same_on_every_system`. The caves' own tests look into some too, and under the beds of lakes. Goldens `sinkhole_from_the_ground` and
  `sinkhole_from_the_air`, on the test land.

**Step 5. On in the game.** *The land is whole and the caves are there.* **Built**, `WORLDGEN_VERSION` 16.
- `WorldGen::with_maps` gives every world its cracks. The switch and the flag are gone. The noise's caves stand in `worldgen/test_caves.rs`, frozen, for the picture tests' land,
  and `scripts/check-architecture.sh` keeps them out of the game, with a fixture that proves it.
- **The pits are gone.** Counted over the same 100 places of a square kilometre of flat low land, before and after: 99 of them had a round pit, and 0; 2.23% of all columns stood 6 or
  more under their surface, and none. What is left are the sinkholes, 159 in those places, each made with a slope to walk down (`a_sinkhole_can_be_walked_in_and_out` walks all 41 on the test land).
- A test that needs many pits, or caves in a coarse cell, stands on the picture tests' land (§9's group A). A test that needs one place where the sky sees a floor under a
  column's surface asks `places::pits`, which gives a sinkhole's open wall in the game.
- Tests: `the_test_land_keeps_its_caves_bit_identical` (the value from before they were frozen). For four faults of step 4 that nothing had caught:
  `land_that_lies_ill_is_refused_whatever_lies_under_it`, `the_valleys_of_a_jobs_sinkholes_are_made_ready`, `no_floor_lies_under_the_sea`,
  `a_job_finds_its_sinkholes_decided_after_others` (this one was in the code: a job took a node for decided that was only looked at for another).
  `a_node_only_looked_at_is_decided_by_the_next_job` asks the same of every pair of nodes beside each other.
- Triangles of the voxel nodes (`geometry_census`, radius 12) at the chunk columns (-737, -416), (-1000, -164), (-996, -168) and (224, -160), before and after: 1.57, 1.41, 1.35 and
  1.44 million, and 0.50, 0.52, 0.53 and 0.55 million. Under the ground 74 to 77% of them before, 28 to 35% after.
- Chunks with both a cave's face and the open air's, of those with a face (for LIGHT's step 7), before and after: valley 12.9% and 2.2%, pass 12.0% and 1.9%, peak 12.2% and 1.5%,
  start 11.7% and 1.1%, low land 11.5% and 0.4%, canyon 10.6% and 0.6%.

**Step 6. Lakes, streams and drowned caves.** A new `WORLDGEN_VERSION`.
- Sees: a lake in a room, a stream along a gallery from pool to pool, a hole in a lake's bed with a cave full of water under it.
- Files: `cracks.rs` (bowls, channels, the drowned mouth and `drowned`, `Hollow::Water`), `caves.rs` (the drowned rows in `hollow`),
  `mod.rs` (`generated_water`: the cave's half. The column's half is `WATER_FLOW.md`'s; whichever lands first makes the function),
  `places.rs` (`drowned_mouth`). The stream's look waits for #347; the water does not.
- Tests: `cave_water_is_held` (under every cave water block and on its four sides: rock or water) catches a bowl that leaks into a shaft.
  `a_stream_is_one_level_from_pool_to_pool` (so every floor of a river storey is). `no_lake_over_a_way_down`. `the_river_storey_lies_under_every_bed_near_it`.
  `drowned_water_is_held` (every water block of 200 drowned cells, under a sea, a lake on a hill and a lake beside a river: under it and
  on its four sides rock or water of the same top, air only above) catches a ring with a gap, a ramp that leaves through the floor, and a
  gallery that opens in a hillside under a high lake. `a_drowned_cell_is_the_same_from_every_question` (its own chunks, the chunks across
  each border, a lone block, a coarse node) catches a rule that reads the cave beside it. `a_drowned_mouth_opens_in_the_bed` (water from
  the bed down to the floor, and `Column::top` is the lowest water block under the mouth: the floor, a bowl's bottom, or the plug's row in a shaft) and `a_drowned_mouth_is_water_at_every_level`. `most_caves_under_water_are_dry`
  (drowned cells among the cells under still water, between bounds set from the count) catches a draw that drowns them all.
  Step 2's `no_cave_under_a_bed`, `no_water_stands_beside_a_cave` and `a_cave_under_the_sea_is_air` learn the drowned cells, and nothing else.
  After #345: `a_fluid_step_leaves_cave_water_alone`. Goldens `cave_lake` and `drowned_mouth`.

**Step 7. The rock's number.** After #570's step 2; on in the game with #570's step 4.
- Sees: one gallery, wide in one rock and a slot in the next, the layers as ledges (§11, set 5).
- Files: `voxel/src/rock.rs` (`cave` in `ROCKS`), `cracks.rs` (`rock_number` in `shape`).
- Tests: `a_gallery_goes_through_every_layer` (on foot, through real layers). `a_cave_is_as_wide_as_its_rock_lets_it`.
  `the_number_is_the_blocks_own` (a chunk and a lone block agree where a boundary cuts a gallery).

**Step 8. Mouths from afar.** Not designed here. `row_is_cave`'s depth limit is measured from a cell's highest column, so a mouth low in
a wall is rock at every coarse level. Showing it needs a limit that still nests (§9.4), and that is a design of its own.

**Where one can stop:** after 1 the owner has seen the network. After 5 the game has its caves. 6 and 7 each add one thing.

## 11. Pictures before building

Made by the step named, shown to the owner before the next step starts. No text in a picture. Every set from the ground and from the
air, but for set 1, which is made outside the game.

| Set | Step | What is compared | Views |
|---|---|---|---|
| 1. The network | 1 | The chance: 0.25, 0.30, 0.33 (chosen), 0.35. The cell: 48, 64, 96 (chosen), 128. The grid along the map's axes, and at 25 degrees to them (chosen). Floors all at one height, and up to 3 higher or lower (chosen) | A plan of one main level over 2 km. A section through a hill and its valley, all storeys. From inside a gallery and a hall |
| 2. A gallery | 2 | Width and height: 2 to 4, 3 to 6 (chosen), 4 to 8 | From inside at eye height, lit as today. A cliff with mouths, from its foot and from the air |
| 3. A canyon wall | 2 | In bare rock: a roof of 8, 2 or 1; the passage only where its whole height lies in the rock; open to the sky (chosen). Storeys 24, 32 (chosen), 40 apart | From the canyon's floor, from a terrace and from the air (maps with canyons) |
| 4. A sinkhole | 4 | A bowl with its wall smooth, with ribs, and with ribs of one block; a gully along the crack with ledges (chosen). On any land, and only where the land lies well (chosen) | From the top of the slope, half way down it, from the rim, out of the cave and from the air |
| 5. Rock | 7 | Numbers 4, 2, 0 in thirds (chosen), all 4, and 4, 3, 2 | One gallery through three layers from inside; the same in section |
| 6. Water | 6 | A lake in one room in three (chosen), in every low room, in none | A room with a lake from its door. A stream along a gallery |

**What the first four showed.** Set 1 settled the angle of the grid, the cell of 96, the chance and the moving floors (§4.1, §4.3, §4.4).
Set 2: at 2 to 4 wide a gallery is a corridor for one, and at 4 to 8 it no longer differs from a room, so the rooms stop being places.
Set 3: the storeys do not show as rows, whatever stands between them, because few passages reach a wall. What a wall shows is decided by
the rule at its surface (§4.6), and the best sight of all is a great hall that lies open in it.
Set 4: on a hillside that falls to one side it is a scar, so the land must lie well (§4.6). With ribs of one block the wall is a row of pillars, and without
any it is a bowl. What makes a hollow of it is the wall behind the cave being the highest.

## 12. Choices filled in

All PROVISIONAL. Each is one value in one place, changed without touching the rest.

| # | What we chose, as the player meets it | The alternative | Where it lives |
|---|---|---|---|
| 1 | Caves are passages you walk through, along cracks. Not bubbles | Keep the noise caves under a roof (the prototype on `feat/cracks`): closed bubbles nobody finds | `cracks.rs` |
| 2 | Cracks lie some 96 blocks apart, in two directions that stand at 25 degrees to the map's axes, the whole world over | 48 or 64: more and shorter passages, evenly spread. Along the axes: a town's street plan on a map, flat walls inside | `CELL` |
| 3 | About a third of the cracks is open on a level. Most caves end after a few minutes, one in ten takes half an hour | 0.25: caves of a minute. 0.40: one cave without end under the whole land | `GALLERY_CHANCE` |
| 4 | Levels lie some 32 blocks above each other. Each place where passages meet lies up to 3 blocks higher or lower than its level | 24 or 40; heights that differ by region (then a gallery ends at the region's edge) | `STOREY`, `STOREY_BASE`, `SWAY` |
| 5 | Most caves lie round the height of the valley floor nearby: four levels, from 48 under it to 80 above it | The fallback of §12.22.9: fixed heights above the sea | `MAIN_BELOW`, `MAIN_ABOVE`, `VALLEY_SQUARE` |
| 6 | High mountains are solid. Their caves are in their feet | Levels that follow the ground up: caves in every peak, and more to draw where the gate is tightest | the same window |
| 7 | Under the main levels the caves thin out and stop some 340 blocks under the valley | Stop at 200. Or never stop: a thin deep without end | `DEEP_END` |
| 8 | You walk upright everywhere: at least 3 high and 1 wide, mostly 3 to 5 high and 3 to 6 wide | The real sizes (most passages under 2.4 m [S]) with places to crawl. The game has no crawling | the sizes in `cracks.rs` |
| 9 | A gallery climbs or falls by up to 6 blocks along its way, in steps of one. Sloping passages join the levels on foot; shafts are drops, which join nearly all caves into one for who climbs down | Every floor flat, like a building's. One shaft in 16 places, or none: the caves stay apart for him too (§5) | `SWAY`, `RAMP_SHARE`, `SHAFTS` |
| 10 | Where three or more passages meet there is a room, and now and then a great hall, one per 500 by 500 blocks | No halls. Or halls as a place of their own, with their own rules | `ROOM`, `HALL`, `HALLS` |
| 11 | The rock decides how wide a cave is, and never closes it. A third of the rocks leaves it whole, a third halves it, a third leaves a slot | A rock that closes caves: he said a cave goes through every layer. Or no effect at all | `cave` in `rock::ROCKS` |
| 12 | The ground has no holes. Here and there it has sunk onto a cave: a gully 30 to 50 blocks long with grass to walk in over, walls of rock and the cave in the foot of the last one, about two a square kilometre of land | A hole of 3 by 8 with a ramp in it, as this design first had. None: the only ways in are cliffs and digging. Or open shafts you can fall into | the sizes at the top of `sinkholes.rs` |
| 13 | A passage or a hall comes out of a canyon's rock wall as high as it is, and where he can stand before it he walks in | A roof there: of 8, then mouths only in sheer cliffs; of 2, then three in four are slits he has to dig open | `BARE_ROOF` |
| 14 | Most caves under a sea or a lake are dry, behind 8 blocks of rock. Here and there the bed has a round hole, and the cave under it is full of water for the 96 blocks of its own cell, with the dry cave going on behind one block of rock. About one or two such holes a square kilometre of shallow water | All dry: no cave opens under water. All flooded, as today. Or more of them, or a drowned cave two cells wide | `DROWNED`, `DROWN_UNDER`, the drowned rows in `hollow` |
| 15 | Low rooms hold lakes, one in three. One level under the valley floor has streams in its galleries. Deeper it is dry | A water table: everything under the river's level under water. Or no water | `LAKES`, `RIVER_STOREY_UNDER` |
| 16 | A stream is level water that looks as if it runs. It pushes nothing and falls nowhere | Streams that run downhill with falls, when the flow rules can carry that | a stream's `flow` in `generated_water` |
| 17 | A cave shows the ore of its layers as richly as it lies far from the land's surface | Cave walls count as surface: only small clusters near a cave | #570's distance rule |
| 18 | From far away a canyon's wall shows the notches where it is open. The dark behind them, and a mouth in a sheer cliff, appear at some 100 to 130 blocks | Step 8 | `row_is_cave` |
| 19 | No lava, no special caves, nothing lives there yet | §12.22.9: not yet | |
| 20 | A world made before this starts anew; the old one is set aside untouched | None: the land under its buildings changes | `WORLDGEN_VERSION` |

## 13. Left out on purpose

- **Water simulated to make caves.** A real cave is the path water took. Here the valley's level stands in for it: one number a square.
- **More about the rock than one number.** No layer a cave follows, no rock a cave avoids. His words.
- **Cracks that show at the surface** as small canyons. #535's decisions 2 to 5 became the giant canyons.
- **Places to crawl, galleries that follow a layer's dip.**
- **Open shafts in the ground.** A hole to fall into, and a free way down a canyon's rim.
- **Waterfalls, water that rises, a current.** The flow rules' own (§8.2).
- **A water table, or a drowned cave longer than its cell.** Both need the water followed from cave to cave. A drowned cell is closed by its own border instead (§4.7, rule 4).
- **Special caves, dripstone, lava, anything that lives there, sound, fog.** §12.22.9: not yet.
- **Ore placed because there is a cave.** The layers decide the ore (#570). A cave only cuts them open.
- **Mouths at the coarse levels** (step 8), and a great hall seen whole from one end: the view under the ground is level 0's reach.
- **Moving old worlds over.**
- **Other zones deeper down, or a bottom.** §12.22.9: none.

## 14. Where this design is weakest

1. **Ways in may be too few.** A canyon has plenty. Outside one the ways in are natural cliffs, which are so rare that step 2 found no mouth in
   4 km² round the gate eyes, and two sinkholes a square kilometre of land: from a random place the nearest is some 350 to 500 blocks off. He sees one from its own side
   of the hill only. The levers: `DEPTH` and `TILT`, which let more places sink, and the open wall's rule under any steep column. How many are enough is the owner's to see.
2. **The grid may still show.** At 25 degrees it no longer looks like streets (§11, set 1), but every crack runs roughly one of two ways, and nodes
   lie some 96 apart. The levers that are left cost little: more jitter, a diagonal in one cell in four.
3. **Mouths in rows some 32 blocks apart** may still look made in a wall 390 high. A height that differs by square would end galleries at the
   square's edge; a larger `SWAY` makes galleries steeper.
4. **The cost is measured on GitHub's machine only** (§7). The block asked alone gets slower (30 ns against some 10)
   if the memo misses often; the mesher's looks across a chunk's border are the case to measure.
5. **How much cave is a balance on an edge.** From 0.30 to 0.35 one cave in ten grows from a quarter of an hour to an hour, and every rule that joins or parts
   two passages moves it too. §5 is counted anew with each of them.
6. **An underground river that is level water** may not be what he pictured. It is what the flow rules of #345 can hold today.
7. **Ore in cave walls** (choice 17): a cave 200 blocks into a hill is 200 blocks of digging for free. Whether that takes too much from
   *"prima als dat een half uur graven duurt"* shows only when both are in the game. The other choice is one line in #570's rule.
8. **Two cave rules in the code**, one of them only in the tests. The pit machinery is tested mostly on caves the game no longer has;
   that is why every machinery test also runs once on a land with open walls (§9, group A).
9. **Step 8 is not designed.** Until it is, a canyon seen from its other rim shows no caves but the notches of its open walls.
10. **A drowned cave ends at a flat wall.** One block of rock on the border of a cell of 96 blocks holds its water, across whatever
    gallery is there. A diver finds every way shut after 25 to 75 blocks; from the dry side it is a dead end that floods the cave when
    he digs through it. Where a neighbour's great hall reaches into the cell, that wall stands across the hall. Nothing of it has been
    drawn or dived.
