# Rock layers with an ore in each

**Status: the design to build from** ([#570](https://github.com/talosprods/cubara/issues/570), step 2). Nothing here waits for an answer.
What the owner left open is filled in, stands in one place in the code, and is in the table of §8. His word replaces ours.

**It builds on the canyons.** Their rock (`rock::bands`, `Stack::colour_at`, the blocks `rock_1` to `rock_8`, `PHASE3_ARCHITECTURE.md` §12.21.9)
lands first. Names of code below are as they stand on that branch.

**Labels on numbers.** [M] measured for this design with a stand-alone Rust program, one thread, on an i7-12650H laptop that was busy.
[M1] measured in step 1 with its Python prototype. [R] from this repository. [C] calculated from the others. [E] estimated: nobody measured it.
"World" is a seed; the seeds are 1000, 2000 and 3000. The program ran on flat land, not in the game.

## 0. What is settled, and what this adds

Settled by the owner: layers that wind every way, thin out and end; lenses about halfway between step 1's variants B2 and B3; closed rings rare;
one ore a rock; clusters small at the surface and larger the farther one follows a layer, *"niet al te snel"*; no bottom; coal is fuel;
nothing but cluster size changes with depth.

In short: **the canyons' stack is the world's stack**, and a canyon is a place where the winding is zero. **A band is a bed**, so a canyon's wall shows ore rock.
One exact integer rule for a cell of 8 blocks answers a chunk, a tile and a single block. **It costs less than what it replaces**: 43 to 57 µs a chunk [M] against 73 to 84 µs [M] for today's iron noise in a chunk of rock.

## 1. The function

```
bed_at(seed, x, y, z)  -> (boundary, s)     which bed holds the block, and its height in the stack
rock of a bed          -> ROCKS[k].block
ore_at(...)            -> ROCKS[k].ore, if a cluster of that same bed reaches the block
```

Units: heights in 1/256 block, `i64`, or `i32` inside a cell. `h(salt, a, b)` is `map::hashing::hash(seed + salt, a, b)`.
`h3(salt, x, y, z)` is the same mix with `y * 0xE703_7ED1_A0B4_28DB` turned left by 17 xored in; it is new and gets its own pinned values.
The salts are named constants in one file, `worldgen/salts.rs`, with the ranges the older streams hold; `no_two_salts_are_equal` keeps them apart. The prototype's 700, 720 and 721 became 680, 730 and 731: rivers bend by 700 to 727.

### 1.1 The beds: one list of boundaries

| Part | Rule |
|---|---|
| The table | `Stack::new` as it is: layers of 12 to 150 blocks, from about -5,000 to 9,000, cut into bands of 8 to 52 blocks by `rock::bands`. **The edges do not move by one bit.** In world 1000: 261 layers, 723 beds [M] |
| Beyond the table | Pages of 78 beds, up and down without end. 26 thicknesses, `8*256 + (THICKNESS[(2j+1)*64/52] - 3072)*36*256/35328`, each three times; order by `h(660, 78*page + q, 7)`. A page is 383,901 units = 1,499.6 blocks [C]. Pages are pure, so a page is made when first asked for and kept, the last 64 of them |
| Which rock | A deck of 26 cards (§4) shuffled per 26 beds by `h(662, 26*deck + q, 11)`. Then mended: a card equal to one of the two before it is swapped with the first card that leaves both places in order. First each deck alone, twice through; then again after the last two cards of the deck below, its own last two left alone, **for as long as a card finds a swap**. Bed 0 is the lowest of the table |
| Lenses | In a bed of thickness `t`: `q = min(3, (t + ((h(664, bed, 9) & 0xffff)*60*256 >> 16)) / (60*256))`. Lens `m`, with `v = h(665, 4*bed + m, 9)`: at `edge + t*(4m+1)/(4q) + (t*2/(4q)*(v & 0xffff) >> 16)`; opening `o = 6*256 + (THICKNESS[(v >> 16) & 63] - 3072)*26*256/35328`, 6 to 32 blocks; rock from the deck of salt 663 at `4*bed + m`, or `4*bed + 3` if that is the bed's own, or no lens. It is two boundaries: `-o/2` into the lens rock, `+o/2` back |
| Each boundary moves | Three weights `w`: 12 bits each of `h(661, n, 3)` minus 2048, times 1024, divided (rounding down) by the sum of their sizes. `n` is `8*bed` for its lower edge, `8*bed + 2m + 1` and `+ 2` for lens `m` |

**Why the second mending goes on.** Twice through left two alike among three in a row in 2,030 of 8 million decks, four times through in 15, ten times in none [M]. A deck that twice through put in order comes out the same.
It comes to an end by itself: every swap leaves fewer cards out of order.

**Why one lens per 60 blocks and not step 1's one per 24.** Step 1 drew whole layers of 12 to 150 blocks. Cut into bands there are already about three
times as many beds. The density was set by measuring straight down through 3 x 400 columns of 960 blocks [M]:

| | Rocks met per 100 blocks | Thickness p10 / median / p90 | Beds that are gone at a place |
|---|---|---|---|
| The settled look (layers whole, 1 per 24) | 5.0 to 5.7 | 3 / 10 to 11 / 34 to 40 | 33 to 35% |
| **Bands, 1 per 60 (this design)** | 5.0 to 5.4 | 3 / 11 / 36 to 39 | 32 to 37% |
| The same, beds from 2 blocks (§1.3) | 5.1 to 5.6 | 3 / 10 to 11 / 35 to 38 | 30 to 35% |
| Bands, 1 per 40 | 5.7 to 6.1 | 2 to 3 / 9 to 10 / 32 to 34 | 36 to 39% |
| Bands, no lenses | 4.4 to 4.6 | 4 / 13 to 14 / 41 to 43 | 14% |

The last two rows were measured with beds from 2 blocks too. Side by side in pictures the first and the third row look like the same rock. The thickest rock met was 505 blocks [M].

### 1.2 The winding: values at the corners of a lattice of 8

At a corner `(x, y, z)`, in `f64` with only `+ - * floor` (the same bits on every system, as the maps already rely on):

```
a, b, c = x, y, z
for (wave, move, salt) in [(800, 520, 670), (800, 520, 671), (300, 110, 672)]:
    n = noise3x3(salt, a/wave, b/wave, c/wave);  a += move*n[0];  b += move*n[1];  c += move*n[2]
fold = floor((y - b)*256 + 0.5)
roll = floor(4200 * noise3x3(690, a/12000, b/24000, c/12000)[0] * 256 + 0.5)
F[j] = clamp(floor(noise3x3(680, a/420, b/1680, c/420)[j] * 1.6 * 1024 + 0.5), -1024, 1024) * f >> 8
D    = (fold*f >> 8) + (roll*g >> 8) + (tilt*(256 - f) >> 8)
```

`f` and `g` are 256 in the open world and 0 at a canyon (§2). `tilt` is the canyon rock's own.

`noise3x3` is gradient noise that gives **three noises for one hash a corner**: bits 17-20, 26-29 and 35-38 of `h3` each pick
one of 16 directions, `(±1,1,0) (±1,-1,0) (±1,0,1) (±1,0,-1) (0,±1,1) (0,±1,-1)`, plus sign first, then `(1,1,0) (-1,1,0) (0,-1,1) (0,-1,-1)`. Unscaled, with the fifth-order fade. That takes a corner from 104 hashes to 40 [C] and is the largest saving here.

The directions stay step 1's: level 27 to 28%, slanting 45%, upright 27 to 28%, overturned 7% [M]. A cut of 1,000 x 600 blocks holds 1.1 to 1.3 middles of closed rings [M]: rare.
Over 500 blocks of height a rock has 0.64 to 1.62 times its mean share, down to -20,000 [M]: no rock has a height of its own.

### 1.3 The bed of a block, exactly

Boundary `k` lies at a corner at `edge = b + (o*f >> 8) + ((w · F >> 10) * 40*256 >> 10)`: at most 40 blocks from its place, a lens's opening `o` closing with `f`.
At a corner `e = s - edge`, with `s = rock_height(y) - D`. Inside the cell `e` is the trilinear mix of its eight corner values **as an integer times 512**. No rounding, so no order of work can change it.

> Go down from the highest boundary. The block belongs to the first boundary that lies at or below it, and that has at least 3 blocks of room up to the lowest of the boundaries above it.

A bed under 3 blocks is so left out whole, and layers that cross end cleanly.

**Why 3 and not 2.** The room is measured across the stack. Where the rock is steep and squeezed, a bed of 2 is thinner than a block of the world, and shows as loose blocks: blocks with none of their own rock at any of their six sides.
Counted in 1,200 cubes of 30 x 30 x 30, 400 in each world, and going down through the columns of §1.1 [M]:

| Least room | Cubes with a loose block | Loose blocks | The three worst cubes | Rocks met per 100 blocks |
|---|---|---|---|---|
| 2 blocks | 126 | 1,632 | 167, 134, 127 | 5.38 |
| **3 blocks** | 116 | 897 | 163, 65, 57 | 5.22 |
| 4 blocks | 107 | 896 | 101, 83, 69 | 5.05 |

So 3 takes away nearly half of them for 3% of the rocks met, and 4 takes away no more. The worst place hardly changes: one cube keeps 163.

**A chunk.** For each of its 8 cells: the candidates' eight corner values, highest first. If one boundary is under all eight corners, all others are above all eight, and the room is 3 blocks at every corner, the
whole cell is one bed: 28 to 32% of cells [M]. Otherwise 64 rows of 8 blocks, where every `e` changes by a constant step. A boundary more than 3 blocks above all eight corners neither holds a block nor takes room from one, so the rows skip it: they go by 2.5 boundaries instead of 7.3 [M]. **A single block** makes its 8 corners and takes the same sums for one place.
The two agreed on 491,520 blocks in 120 chunks [M]. **A calm cell** (all eight `f` and `g` zero) takes `tilt` of each column, not of the corners: the canyons' rule of today, to the bit.

### 1.4 The clusters

One candidate per cell of 16 x 16 x 16, from `h3(730, cell)`: kept by the share of §5, a place in the cell, a size factor of 0.75 to 1.25. It takes the bed at its place. If that rock has no ore, or the place is not under the ground, there is none.
A block is ore if it is **in the same bed** and

`(dx² + dy² + dz² + ds²) * (224 + h3(731, x, y, z) mod 64)/256 <= r²`

**The same bed** is one number of a bed (`n` of §1.1 divided by 8, rounding down) and one rock: `Bed::is_same_bed`. Not one boundary: where a lens is gone, the bed's upper part (`8*bed + 2`) lies straight on its lower part (`8*bed`), and a cluster compared by boundary would be cut off flat inside one rock.

`ds` is the difference in height in the stack. It makes a cluster flat along its bed, whichever way the bed runs, without asking for a direction. `r` is §5's.

**The distance to the open** is asked once a cluster, at its middle: the least distance to the ground straight up and at 72 places round it (circles of 32, 64, 112, 192, 320 and 512 blocks), read from ground heights on a lattice of 32 blocks.
Those heights are the ground **without the rivers' cut**: the maps' ground with the canyons, walls and floor, at the lattice's own places, kept per square of 256 x 256. They never come from whatever tile is at hand, so every question gets the same answer.
A canyon is open, so its walls show small clusters however far they lie under the land's top. A river's bed and banks are left out because of what they cost (§1.5). Beside a river the open is so taken to be farther than it is, by 14 blocks at most as found and 16 as the bound (§1.5), and clusters there are that much larger.
**A lake counts as its water's height.** The maps' ground runs with the water across a lake, within 1 block at 80% of the places and 15 at most in 1,052 lakes of three worlds [M]; its floor, up to 40.5 blocks under the water (`hydro::lake_ground`, `PHASE3_ARCHITECTURE.md` §12.18), is not in it. So rock under a lake's floor, and beside it, is taken to be farther from the open than the floor is, by up to the lake's depth.
The maps with layers have the game's lakes too (`Maps::with_layers`), so this shows as soon as the layers are on.
The 72 places are 8 directions on the circles of 32, 64 and 112 blocks and 16 on the wider ones, each taken at the nearest place of the lattice. A circle that lies wholly farther than what is found already is not asked.
"Straight up", the ground of the middle's own column, goes by the same height. It is worked out from the job's tile, which gives the maps' ground to the bit; a far quad's ground is another, so there the column is asked alone.
It is not read through the job's own patch of a canyon: that keeps the first ground each column is asked with, and would hand the uncut one to the terrain.

**What a job prepares.** Its places lie up to 543 blocks away, but a square of heights is made whole, so `Maps::prepare` and `ready` ask for all of the squares: 543 to 798 blocks more on a side. Asking for 560 would leave the rest to be made in the middle of a job.

**Nothing of it is paid before the layers are on.** `Maps::with_layers` (§6) is the switch. Only its maps hold the squares, and `prepare` and `ready` look at that one field first. The game's maps do not have it.
Then too only jobs that can show ore pay: a voxel node now prepares at the width of its own cells (1, 2, 4, 8, where it was always 8, which reads the same regions), and only width 1 asks for more. Coarse nodes and the far terrain never do.

### 1.5 The cost

| [M], per chunk of 16 x 16 x 16 wholly in rock | Winding | Calm (at a canyon) |
|---|---|---|
| The fastest of 7 rounds over 400 chunks, over five runs of the program | 43 to 57 µs | 16 to 22 µs |
| Median / p99 | 46 to 67 / 108 to 144 µs | 16 to 19 / 58 to 88 µs |
| Today's iron noise on the same 4,096 blocks | 73 to 84 µs | |

Parts [M]: a corner 0.37 to 0.45 µs, 37 corners a chunk (27 of its own); a single block with cold corners 3.3 to 4.4 µs; one distance to the open 0.32 to 0.53 µs.
Not in it: the ground heights of a square, 64 columns, once for its 256 columns of chunks (below).

**As built (PR 1, the beds without ore)**, by `layers_cost`, two runs in worlds 1000 and 2000 on the same laptop, machine shared [M]: a chunk of the layers 28 to 34 µs (median 27 to 33, p99 46 to 54, each chunk at its fastest of 7), its iron noise 73 to 93 µs, a lone block 2.7 to 3.4 µs, 27 corners a chunk.
In a busier hour, with everything about twice as slow, the layers took 62 to 68 µs against 169 to 184 for the noise: 0.30 to 0.43 of the noise in every run.

**As built (PR 2, with the ore)**, by the same program, two runs in both worlds, machine shared [M]:

| Per chunk of rock | Fastest round | Median | p99 |
|---|---|---|---|
| The beds alone, now that a row skips the boundaries out of its reach | 17 to 20 µs | 17 to 19 | 28 to 34 |
| With the ore, under level ground | 26 to 30 µs | 25 to 29 | 45 to 46 |
| With the ore, under the land, by a job that has its tile | 26 to 29 µs | 26 to 27 | 41 to 43 |
| Its iron noise in the same runs | 53 to 80 µs | | |

A lone block takes 2.4 to 2.8 µs, and 3.8 to 4.1 with its ore.

With the least room of 3 blocks (§1.3), run in turn with the code before it, in an hour when all was slower, machine shared [M]: a chunk with ore has a median of 39 to 42 µs (p99 61 to 64) against 39 to 42 (59 to 67) before, and its iron noise takes 119 to 134. So 3 blocks costs nothing that shows.

**The ground heights are taken without the rivers' cut**, because with it they cost far too much. Places 32 blocks apart share nothing, so each works a river's banks out for itself, and the first chunk of rock in a new land waits for up to 25 squares. By `what_the_ground_of_a_square_costs` in world 1000, land whose maps are made and whose heights nobody has read, machine shared [M]:

| | On plain land (679 squares) | By a river (345 squares) |
|---|---|---|
| A square with the rivers' cut: median / p99 | 0.58 / 10.6 ms | 7.0 / 24 ms |
| **A square as built** | **0.03 / 0.07 ms** | **0.03 / 0.08 ms** |
| What the first chunk waits with the rivers' cut: median / p99 | 40 / 197 ms | 103 / 297 ms |
| **What the first chunk waits as built** | **0.6 / 1.4 ms** | **0.6 / 1.5 ms** |

The 12 ms once calculated for plain land, 25 times the median square, was too low: the few dear squares count. The making of a canyon's walls is not in these numbers (§2).

**Rivers cut the ground at most 14 blocks under the height used, as found; the bound was 16, and is 40 since the mountains of #357: there a river cuts gorges of up to 33 through a hard layer. In the wall of one the clusters of ore are a size larger than so near the open.** The deepest cut was looked for among 68 million columns in five worlds and two canyons [M]; 0.06 to 0.2% of a world's columns are cut by 5 or more.
It is more than a river's bed: rivers also lower the sides of their valleys. The bound is measured, not derived, and holds for land without lakes: that is all the test looks at. `no_river_lies_far_under_the_height_the_ore_goes_by` holds it, in the deepest place found and in rivers over three worlds. The other way, banks are raised by up to 6 blocks.
The pinned ore of 100 chunks did not move by this: it lies under hills made for the test, which have no rivers.

- **Target: a chunk of rock costs no more than today**, at most 60 µs median on that laptop. Step 1 expected 45 to 95.
- **How it is measured**: `--bench worldgen` times surface chunks only [R]. It gets one more line, a chunk wholly in rock at y -64, *before* the first PR changes anything.
  An ignored release test `crates/world/tests/layers_cost.rs`, made like `canyon_cost.rs`, compares old and new in one run. A test in CI counts corners made per chunk, because clocks do not belong in CI: 27 for the beds, and with the ore 42.5 on average, as in the prototype. One chunk in 400 made 65, so the budget of 64 is not one for every chunk: the test asks for under 48 on average and 80 at most.
- **If it misses**: the order is the whole-cell test, then rows as vectors, then corners kept between neighbouring chunks. Not a coarser lattice: at 16 blocks 1.7 to 2.3% of blocks change bed [M1].

**Memory.** A chunk of rock now holds one kind and takes no heap. With layers 5 to 6% hold one kind, about 20% two, half three or four, 23% five to sixteen, none more [M]: 0.5 to 2 KB a chunk, about 1.1 KB on average [C].

## 2. The canyons

**One stack.** A canyon's walls climb the hard and soft layers of the table; those layers' edges are the edges of beds; the beds are what a player sees. With two stacks a cliff's edge would lie in the middle of a colour.
The maps climb with the same layers and the same edges, under a lower top for the hard class (`LAND.md` §6.2: 2.2 where the walls keep 2.8). That is one set of edges with two hardnesses, not two stacks: a mountain's ledge ends on a bed's edge too.

**Bands and rock types are the same thing.** The owner found one colour a layer too flat, and that also settles what a rock type is: one band. What changes is only *which* rock a band is.
Today that is the palette's fixed order. Now it is the deck, so black, yellow and white-blue beds appear on canyon walls too. A wall changes rock 4.3 to 4.8 times per 90 blocks [M]; the canyons' fixed order gave 4.65 and 5.06 [R].
Edges, hardness, cliffs and benches stay as they are.

**What happens at the edge.** Nothing at the box; the box is not used. Two distances are:

| | Zero | Whole | Distance to |
|---|---|---|---|
| `f`, the folds, lenses and moves | within 24 blocks | at 624 | the canyon's 64 x 64 cells that list a wall (`Walls`), sideways; its lowest floor, downward |
| `g`, the slow roll | the same | at 6,024 | the canyon's lifted rectangle (`lifted_area`), sideways; the sea's level, downward |

Both by the smooth step `t*t*(3 - 2t)`, rounded down to 1/65,536; with two canyons the smaller counts. Sideways and downward are one distance, `sqrt(s*s + d*d)`. The cells' distances are made once a canyon, with its walls, and read bilinearly (`canyon/calm.rs`).

- **Not to 1/256**, as this said first: the folds are up to 800 blocks high and the roll 4,200, so one step of 1/256 would move a bed by 3 and by 16 blocks from one corner of the lattice to the next [C].
- **The roll goes by the sea's level** and not by the canyon's floor, because the floor is known only with the walls, and those of a canyon 6 km away would have to be made for it.
The roll needs more room because it is up to 4,200 blocks high: over 600 blocks it would stand every layer on end.

- **A wall shows** straight beds following the canyon's own tilt, with ore in small clusters: 0.02 to 0.12% of its bare face [M1].
- **Behind the wall** the same beds bend away and start to fold. Under the floor too.
- **A step that is there today goes.** The canyon's tilt is zero outside its listed cells, so a tunnel there would show beds jump. `tilt` is now asked wherever `f < 256`, from the same fold and fault functions, and fades out with `256 - f`.
- **In a cell of 8 blocks where nothing winds** each column goes by its own tilt, not by the mix of the cell's corners: the wall was climbed column by column.
- **Waiting.** Chunks within 648 blocks of a canyon's walls wait for that canyon's walls: 72 to 100 ms, once a canyon [R]. `Maps::prepare` gets the wider border, and 6,040 blocks round for the plans that say where canyons are.

**The mountains.** Their cliffs do not come from this rock until the rock is in the maps' climb. Step 5 of `LAND.md` owns that switch (§6.2 there), and it goes on with that design's world version. Until then a mountain shows winding layers that do not follow its ledges.
When #569 comes, a range is treated as a canyon is: `f = 0` at its walls.

## 3. Coarse levels and the far terrain

| Where | What it shows | Why |
|---|---|---|
| Level 0 | The block, ore too | |
| Levels 1 to 3 | The rock of the real block whose face the cell stands for, at that block's own column, **never ore** | A speck of ore would become a cube of 2, 4 or 8 blocks. Ore is 0.02 to 0.12% of a bare face [M1] |
| A coarse cell inside the ground that no face can show | Plain `stone`, without asking | Only its sides cost anything. A face can show a cell beside a cave, one above ground beside it that the morph may lower, and one at the node's side as deep as a cave can open beyond it at its own level (24 blocks, `DISTANT_CAVE_DEPTH`). **What is left**: where a deeper cave of level 0 runs into the side of a coarse node, that side is plain stone |
| A far wall (`mesh_rock`) where the rock lies straight, at a canyon | The beds at the middle of its line, cut at their edges, as today | They are what a player knows a canyon by |
| A far wall in winding rock | Bands of 8 blocks of height, 16 at quads of 64 and 32 at quads of 128, each in **the mean colour of the beds that lie in it**, read every 8 blocks up at four places along the wall (two at quads of 16, one below that) | A far quad is wider than a bed is thick: one bed of the several behind it says little about the wall, and more bands would be faces nobody can tell apart |
| A far wall of a quad 256 blocks wide and more, in winding rock | The mean colour of all rock, without asking | It covers so many beds that little else is left of them |
| A far top of bare rock | The mean of the beds at four places of the quad, each as high as the slope is there, by the quads beside it | At one height the four would mostly be one bed |

Cost of the coarse levels: about 0.08, 0.24 and 0.8 ms a node at levels 1, 2 and 3 [E], beside 0.73 ms at level 2 and 3.1 to 3.9 ms at level 3 [R]. That is the largest cost of the whole design in share, and PR 4 measures it first.
The lever is to keep corners per node; they are asked along the surface only.
The second lever was needed at level 1: the rule was first "no cell deeper than 24 blocks", and that asked for 25 to 31% of a node's cells and made level 1 1.45 times as dear [M]. With the rule of the table it is 12% of them.
A top wears the rock of the top block of the column its colour already comes from, which may be a few blocks above or under the cell's own top. Where it lies farther off than the cell is wide, on a cliff, the top wears the rock at its own height: a cell half way down a canyon's wall wore the rock of the rim, and every band was full of specks. A row of a wall that no column shows a face in wears its own height's rock, as at a canyon today.

**What keeps the colour from popping.**

1. Levels 0 to 3 show the same rule at the same places. A swap makes bed edges coarser, never another rock.
2. Straight beds at a canyon are long and level. Far walls keep them at every distance, as they do now.
3. Winding beds are 11 blocks thick in the middle [M], thinner than a far quad (16 blocks and more). One bed a quad would be a lottery, 30 to 50 steps of 255 beside the wall's true colour [C], and each swap would draw again.
   So a far face shows a mean: one of the eleven rocks with so much of **the mean colour of all rock** in it, in sevenths of the way. What four finer walls show together is then what the wide one shows. With the distance every wall comes nearer to that one mean by itself, as it covers more beds.
   The mean of all rock, weighted by the cards in linear light, is (189, 148, 120) for the bright look [C]. The means are worked out in whole numbers, with each part of a colour squared for its light, so that every machine draws the same.

   *Tried first*: one bed a quad, and all winding rock fading to the mean of all by its distance to the camera, whole up to 1,024 blocks (where the voxels end) and gone at 2,048. Both levels of a swap fade alike that way, but up to 2,048 blocks the lottery shows, and beyond it nothing does.

**In the data.** `FarFace` carries the kind in 4 bits: 0 ground, 1 water, 2 to 12 the eleven rocks. Lava takes 13 (`LIGHT.md`), and a volcano's basalt and ash take 14 and 15 (`VOLCANOES.md`), which fills the four bits.
How much of the mean of all rock is in a face's colour goes in 5 bits of the `trees` byte of walls, which is always 0 there (the other 3 are a waterfall's), and for tops in 5 bits of `rise`, which only walls have. The one table of a far face's bits is `PHASE3_ARCHITECTURE.md` §12.27.2. `rock_color` grows from 8 to 11 entries. No face gets larger.

## 4. Blocks

### 4.1 Rocks and ores

| Rock | Bright | Calmer | Ore | Cards of 26 | Share of all rock [M] |
|---|---|---|---|---|---|
| `rock_1` sage | 153 158 133 | 163 153 127 | emerald | 1 | 4% |
| `rock_2` terracotta | 199 107 77 | 187 114 85 | iron | 4 | 16% |
| `rock_3` dark red | **158 58 50** (was 148 77 61) | 149 70 55 | power ore | 2 | 8% |
| `rock_4` orange | 224 145 92 | 211 146 102 | copper | 3 | 12% |
| `rock_5` brown | 140 92 77 | 141 97 77 | none | 2 | 8% |
| `rock_6` cream | 237 209 163 | 234 203 163 | none | 2 | 8% |
| `rock_7` tan | 194 153 110 | 191 151 113 | none | 2 | 7% |
| `rock_8` pale | 219 201 173 | 221 196 168 | none | 2 | 8% |
| `rock_9` black, new | 72 70 76 | 88 73 68 | coal | 4 | 15% |
| `rock_10` yellow, new | 226 178 62 | 213 168 83 | gold | 2 | 8% |
| `rock_11` white-blue, new | 206 222 230 | 219 216 211 | diamond | 2 | 8% |

`rock_3` gets redder. Beside `rock_5` it was 12 apart in Lab, and one holds the power ore while the other holds nothing. Now the nearest pairs are pale and cream (11, neither has ore) and copper's and iron's rock (17) [C].

**The two looks.** Calmer is bright with 35% of a warm grey of nearly its own lightness. Drawn on the same cuts and walls: calmer looks more like stone, and white-blue loses its blue, so diamond rock and pale rock come within 16 [C].
**We build bright**: the owner chose the bright palette for the canyons, and in this design a rock's colour is what tells a player where to dig. PR 6 shows both in the game. Going to calmer changes numbers in one table and runs the generator.

**One table in Rust**, `cubara_voxel::rock::ROCKS`: block, texture, colour, ore, `size` of its clusters (§5), cards. Not files in `assets/rocks/`, as the issue proposed: a changed number there would change every world without `WORLDGEN_VERSION` noticing.
The thicknesses of the bands become an array of their own, because they no longer belong to a colour.

### 4.2 Tools and drops

All rocks are `stone` in another colour, as `rock_1` to `rock_8` are: hardness 135, tier 1, they drop `cobble`. All ores have hardness 210, today's iron ore. A tool of too low a tier breaks the block and gets nothing [R].

| Ore | Tier | Its tool | Drops |
|---|---|---|---|
| `coal_ore` | 1 | wooden pick | 1 `coal`, `burn_ticks: 1600`: 8 smelts, twice an oak log |
| `copper_ore` | 2 | stone pick | 1 `raw_copper` |
| `iron_ore` | 2 | stone pick, as now | 1 `raw_iron`, as now |
| `gold_ore` | 3 | copper pick | 1 `raw_gold` |
| `power_ore` | 3 | the same | 4 `power_dust` |
| `diamond_ore` | 4 | steel pick | 1 `diamond` |
| `emerald_ore` | 4 | the same | 1 `emerald` |

The names `power_ore` and `power_dust` are **PROVISIONAL**: the owner has given it no name. Drops are a fixed count, because `ItemDrop` knows no other.

**There is no iron pick when these ores go on.** The owner wants no iron tools, and a copper pick must have work from the first day. So copper's tools, the blast furnace and steel are built before PR 7: steps 1, 2, 5 and 6 of [`ORES_AND_TOOLS.md`](ORES_AND_TOOLS.md) §13. Its step 2 takes
the iron pick's recipe away; a pick somebody has keeps digging until it is used up. PR 7 deletes the item, and by its new `WORLDGEN_VERSION` no world it can open holds one.

**A rare ore lies in smaller clusters.** `ROCKS` has a `size` beside `cards`, by which §5's radius is multiplied: 256 of 256 for coal, copper and iron, 192 for gold and the power ore, 128 for diamond and emerald (`ORES_AND_TOOLS.md` §5.4 has the reason). §5's numbers are for 256.

### 4.3 Textures

`crates/render/examples/texture_art.rs` draws them. The three new rocks are three more entries for `rock(colour)`: a calm bed and grain whose mean is the table's colour.
An ore is `rock(its colour)` with 4 lumps of 2 to 4 pixels, made as `raw_iron()` makes its lumps: a dark edge below right, a light one above left, 18 to 25% of the tile. Seeds `0xCB_0000 + rock`, so no existing texture moves.
Lump colours: emerald (16, 150, 72), iron (92, 36, 22), power (255, 24, 24), copper (176, 66, 8), coal (6, 6, 8), gold (255, 250, 190), diamond (24, 170, 214).
Each is 28 to 53 in Lab from its own rock [C]. Coal is the lowest and is the one to look at first.

## 5. Clusters along a layer

With `d` the distance to the open in blocks, at most 512:

`r = 330 + (1000 - 330) * d * (1024 - d) / 512²` in 1/256 block, times 0.75 to 1.25.

It grows fastest at the surface and slower with distance, and is level at 512 without a corner.

**Not every ore's clusters are that large.** `size` in the table of rocks (§4.1), in 1/256, multiplies the radius before the 0.75 to 1.25: `r = r * size >> 8`.

| Ore | `size` | Blocks a cluster, 500 in |
|---|---|---|
| Coal, copper, iron | 256 | 146 (iron [M]) |
| Gold, the power ore | 192 | 62 [C], gold 64 [M] |
| Diamond, emerald | 128 | 18 [C], diamond 18 [M] |

With one size for all, a cluster 300 blocks in would hold about 120 diamonds, and a player has a use for 31. `a_gem_lies_in_small_clusters` holds the three averages within 20%, over 2,000 clusters each.
The tables below are of the common ores, but for the last row, "any ore in all rock".

**How many are kept falls with the distance**: `KEEP(d) = 256 - 96 * min(d, 256) / 256` of 256 candidates. All of them at the surface, 5 of 8 from 256 blocks in. The start so has more clusters, still small, and the deep is
what it was at 5 of 8 everywhere. A candidate under 160 is always kept, so the others only add to those.

| Blocks in | 4 | 30 | 60 | 128 | 256 | 500 | 1,000 |
|---|---|---|---|---|---|---|---|
| Radius [C] | 1.3 | 1.6 | 1.9 | 2.4 | 3.3 | 3.9 | 3.9 |
| Cluster, mean blocks [M] | 6 | 10 | 16 | 34 | 82 | 146 | 146 |
| Cluster, median / p90 [M] | 5 / 13 | 9 / 19 | 15 / 28 | 29 / 64 | 68 / 154 | 127 / 270 | 126 / 269 |
| Kept of 256 [C] | 255 | 245 | 234 | 208 | 160 | 160 | 160 |
| Ore in its own rock [M] | 0.11% | 0.24% | 0.35% | 0.71% | 1.25% | 2.22% | 2.15% |
| Any ore in all rock [M], with the three sizes | 0.06% | 0.12% | 0.19% | 0.37% | 0.67% | 1.20% | 1.13% |

Today's iron is about 1% of all stone [R], at every height (below y 40 until 2026-12-27).

**What a player finds a minute**, with a stone pick (34 ticks a block): a tunnel of 1 x 2 goes 53 blocks a minute, a shaft of 1 x 1 goes 106 and shows about 5 blocks a block. Walking is not counted.
Following is measured: 418 beds with ore, walked from the surface, always down along the bed, counting only ore of that bed that is seen. The shaft's columns are the shares above, averaged over the stretch.

| Stretch, blocks deep | Follow one bed: its own ore [M] | Shaft: any ore [C] | Shaft: iron only [C] | Shaft: gold only [C] |
|---|---|---|---|---|
| 0 to 60 | 0.5 | 0.9 | 0.2 | 0.1 |
| 60 to 128 | 1.1 | 2.0 | 0.4 | 0.2 |
| 128 to 256 | 2.3 | 3.7 | 0.8 | 0.4 |
| 256 to 400 | 4.8 | 6 | 1.4 | 0.7 |
| 400 to 600 | 6.0 | 8 | 1.9 | 0.9 |

The table was made with one size for every ore. With the three of today gold is 0.42 of what stands in its column, and any ore in a shaft 0.72 to 0.76 [C]; iron stays.

- **Following a layer is the way to one ore**: about 3 times as much iron as a shaft, 4 to 7 times as much gold.
- **A shaft gives more ore of any kind.** It passes every rock and goes twice as fast. That is a fact of layers with an ore each, not of these numbers.
- **A shaft is luck for one ore.** Of 120 shafts of 702 blocks, 69 met iron, 69 coal, 43 gold, 36 diamond, 17 emerald [M]. 75 met any ore within 250 blocks [M].
- **A bed goes on long enough**: half of them were still there after 700 blocks of following, one in ten ended within 150 [M].
- **The start is modest.** The first minutes down a bed give an ore block about every two minutes, and a cluster is 5 to 15 blocks. A canyon's wall, a cave or a bare slope is the better start. With 5 of 8 kept at every depth it was
  every three minutes, which was judged too thin. `the_start_holds_more_clusters_than_the_deep` holds the share: of 20,000 candidates at 4, 128 and 256 or more blocks in, the kept are within 2% of 255, 208 and 160 in 256.

**As built (PR 2)**, at the same places and distances, with one size for every ore as in the prototype: 6.3, 10.1, 16.1, 34.9, 82.0, 146.5 and 145.9 blocks a cluster, and the shares of the table to its last digit [M]. The last row was then 0.08, 0.17, 0.25, 0.51, 0.90, 1.58 and 1.51%. The row "Kept" was 1 lower at the first three; the formula, rounding down, gives what stands there now.

## 6. Worlds that exist

- **`WORLDGEN_VERSION`** (`worldgen/mod.rs`) stands in a save's header. `load_world` (`crates/sim/src/save.rs`) refuses a save with another number. A region file has a version of its own (`REGION_FORMAT_VERSION`), about its bytes; it stays 1.
- **A save holds only chunks that somebody changed**, with their blocks by name. All other chunks are made again. A world of the old version, loaded with new rock, would be a patchwork; so it is refused.
- **What an old save shows**: nothing. The game moves the folder aside untouched and starts a fresh world, as it did at each version before. A build of the old version still opens it. We do not convert: the ground changes everywhere, and the owner has accepted this before.
- **The switch.** `Maps::with_layers(seed)`: the canyons, and a flag `layers`. `WorldGen::new` reads it, as it reads `with_canyons`. The game's constructor does not call it until the last PR, so nothing before that changes one block or needs a version.
- **At the switch** the version goes up by one, to the next free number on the day the pull request goes on (`PHASE3_ARCHITECTURE.md` §12.27.1: the canyons 7, the lakes 8, the land 9, the biomes 10). `assets/ores/iron.ron`, `OreSet` and `with_ores` are deleted in the same PR, because two rules for ore is one too many.

## 7. Build order

Every PR: the tests are seen red with the mistake named here, and the PR says so. "None" under goldens is a claim the PR must keep.
A test that holds a recorded value of the world has `every_system`, `pinned` or `bit_identical` in its name: of `cubara-world`, Windows and the Mac run only those.

**PR 1. The beds, as pure functions.** §1.1 to §1.3 with `f = g = 256` and `tilt = 0`. Nothing in the game calls it.

- *Files*: `crates/voxel/src/rock.rs` (`ROCKS`, next to `PALETTE`); new `crates/world/src/worldgen/layers/mod.rs` (`Layers::new(&Stack, seed)`, `bed_at`, `rock_at`), `beds.rs` (table, pages, deck, lenses), `winding.rs` (`noise3x3`, `Corner`), `cell.rs` (`fill`, the lone block);
  `map/hashing.rs` (`hash3`); `map/rock.rs` (gives its band edges and its table of thicknesses to the crate); `map/gradient.rs` (gives its fade); the pages are kept in the canyons' `Keep`; `crates/world/tests/layers_cost.rs`; an example `rock_cut.rs` that writes a cut as a picture, as `canyon_map.rs` does; the new line of `--bench worldgen`.
- *`f`, `g` and `tilt` are not in the code yet*: a corner holds `D` and `F` alone, and the edge of a boundary is `b + o` and its shift. PR 4 brings them in with the canyons, the only place they are not 256, 256 and 0.
- *`ROCKS` takes the first eight colours from `PALETTE`* until PR 3 turns that round, so `rock_3` is not redder before it. Its three new blocks and the ores are names only until then.
- *What `bed_at` gives*: a `Bed` (the boundary the block lies on, `n` of §1.1, which is not yet the bed: §1.4; and its rock) and the block's height in the stack. `fill` gives the same `Bed` for all blocks of a chunk.
- *Values to meet*: world 1000 has 723 beds in the table, world 2000 has 716; a page is 383,901 units; the table of §1.1. In world 1000 the corner (96, 64, -200) has `D` 17117 and `F` (-34, -551, 517); the block (100, 64, -200) is `rock_1`, (-4096, -500, 12345) `rock_4`, (77777, -3000, -1234) `rock_2`, (5, -20000, 5) `rock_6` [M]. If one differs, the rule was read differently.
  The code met the prototype's own values first (`F` (-476, 950, -577) and `rock_8`, `rock_3`, `rock_9`, `rock_8`). These were recorded after the salt of `F` went from 700 to 680 and the least room from 2 to 3 blocks.

| Test | The mistake it catches |
|---|---|
| `a_block_is_in_the_same_layer_from_every_question` | A chunk's rows round, or skip a boundary, that the single block does not |
| `the_beds_keep_the_canyons_band_edges_on_every_system` | The table is rebuilt instead of read |
| `three_beds_in_a_row_differ` (also across decks and pages) | A deck mended against itself only |
| `layers_run_every_way` (each third at least 20%, overturned 3 to 12%) | A step of the winding left out |
| `layers_thin_out_and_end` (25 to 42% gone, and the row of §1.1) | The rule of 3 blocks tested against the nearest instead of the lowest boundary above |
| `no_rock_prefers_a_height` (0.5 to 1.8 per 500 blocks) | No roll |
| `there_is_no_bottom` (y -20,000, and a page's edge) | The table's end bed used beyond it |
| `a_table_of_1000_places_is_pinned` | Another system, or a later change, moves one block |
| `a_chunk_goes_by_few_boundaries` (28 to 32% of the cells whole; 2.4 to 2.5 boundaries a row) | The whole-cell test gone, or a row that goes by every boundary that could be near |
| `a_chunk_makes_few_corners` (27 without ore) | The lattice asked per block, or per cell |
| `the_places_the_design_names_are_the_same_on_every_system` | One of the values above read differently |
| `a_bed_has_three_blocks_of_room_under_every_boundary_above_it` (the rule asked again at 60,000 corners of every boundary within 120 blocks) | The nearest boundary above instead of the lowest; a list of boundaries cut too short |
| `a_bed_is_one_bed_above_and_below_a_lens_that_ends` | Beds compared by boundary |
| `mending_goes_on_for_as_long_as_it_helps` (a deck that begins with iron and coal in turn, four times over) | A fixed number of rounds |
| `the_farthest_a_boundary_reaches_is_pinned` (14,356 of 14,367 units) | A list of near boundaries read less far than a boundary moves |
| `a_cell_of_one_bed_is_one_bed_at_every_corner` (cells made by hand: too rare in the world to meet) | A whole cell taken without asking for the 3 blocks |

- *Goldens*: none. *Measured*: `layers_cost`, against §1.5.

**PR 2. The clusters.** §1.4 and §5.

- *Files*: `layers/clusters.rs`, `layers/open.rs` (the kept squares of ground heights), `map/maps.rs` (the wider `prepare` and `ready`).

| Test | The mistake it catches |
|---|---|
| `an_ore_never_leaves_its_layer` | Compared by rock instead of by bed: two iron beds that touch through a gap share a cluster |
| `a_cluster_is_whole_from_every_chunk` | A neighbour cell not asked, or the size taken per part |
| `clusters_grow_with_the_distance_from_the_surface_and_level_off` (mean size within 20% of §5, no step between 4 and 700) | A corner at 512 |
| `a_gem_lies_in_small_clusters` | The size of an ore's clusters read twice, or not at all |
| `a_cliff_shows_only_small_clusters` | Distance measured straight up only (which is depth used for distance); a circle or a direction left out |
| `the_open_is_the_same_from_every_question` | Heights read from the tile at hand; the rivers' cut in them |
| `no_river_lies_far_under_the_height_the_ore_goes_by` (14 blocks at most, 16 as the bound; land without lakes) | Rivers that cut deeper than the ore's heights allow for |
| `the_rock_beside_a_canyons_wall_is_near_the_open` | The canyons left out with the rivers |
| `a_job_that_asked_for_its_ore_has_the_same_ground` | The uncut ground read through the job's patch of a canyon, which keeps it |
| `the_start_holds_more_clusters_than_the_deep` | Another share kept |
| `a_prepared_chunk_reads_its_ore_without_making_a_region` | `prepare` or `ready` not wider; or wider for the game of today, or for cells that show no ore |
| `a_chunk_with_ore_makes_few_corners` | Every corner in reach made, or the ground asked per block |
| `the_ore_of_100_chunks_is_pinned` | Another system, or a later change, moves one block of ore |

- *Goldens*: none. *Measured*: `layers_cost` with ore; the ground heights of a square, on plain land and by a river.

**PR 3. The blocks and items.** §4. In the registry, not in the world.

- *Files*: `assets/blocks/` (3 rocks, 6 ores), `assets/items/` (the ores' blocks, coal, raw metals, dust, gems), `texture_art.rs` and its pictures. `ROCKS` holds the colours that were `PALETTE`'s; the thicknesses of the canyons' bands are `BANDS`. The present iron ore texture waits for PR 7.
- *The three rocks have no item*, as `rock_1` to `rock_8` have none: they give cobble, and what the coloured rocks are as things to build with is one choice for all eleven (§8). The ores' blocks have one, as `iron_ore` has, so creative mode hands them out.
- *Filled in*: everything out of an ore lies 30 minutes on the floor, as raw iron does (`Uncommon`). Nothing smelts or uses the new items yet (§9).

| Test | The mistake it catches |
|---|---|
| `every_rock_texture_averages_to_its_colour_of_the_table`, with 11 | A forgotten texture, or the generator not run after a colour changed |
| `every_ores_texture_is_its_rock_with_lumps` | An ore drawn on another rock; lumps too few, or too like their rock |
| `every_colour_of_a_canyon_is_the_block_of_its_rock` | The canyons' colours read one rock on |
| `the_real_assets_define_every_rock` | A rock that is not stone in all but name and texture |
| `every_ore_drops_what_the_table_says_with_its_tool`, and nothing one tier lower | A tier off by one, another count or item |
| `coal_smelts_eight` | Another burning time |

- *Block ids move*, because they follow the sorted names: the pinned hash of the survival replay changes with them, its world does not. Saves keep blocks by name.
- *Every one of the nine blocks is for the pick* (`tool: Some(Pick)`, `ORES_AND_TOOLS.md` §4.2): without it no pick gets anything out of them.
- *Goldens*: `canyon_from_the_rim` is taken again, for the redder `rock_3`: 1.55% of its pixels change, by 19 of 255 at most, all in the dark red bands. The old picture would have passed: only 0.01% change by more than the tolerance of 12, so this golden does not guard a rock's colour. `every_rock_texture_averages_to_its_colour_of_the_table` does. No other golden is taken again. In `maps_horizon` one pixel of a far wall changes, by 6; the rest is as before. `item_icons` shows nine items by name, not every one.

**PR 4. In the world, behind the switch.** §2 and levels 0 to 3 of §3.

- *Files*: new `worldgen/rocks.rs` (what a job finds in the place of plain stone) and `canyon/calm.rs` (`f`, `g` and the tilt round a canyon); `worldgen/mod.rs` (`coarse_block`, `coarse_cell`, `TerrainBlocks.rock` of 11 and `.ore`), `map/maps.rs` (`with_layers`), `canyon/walls.rs`, `canyon/mod.rs`, `layers/cell.rs`.
- *Ore only where the ground is stone.* Rock is asked after the soil and the surface are laid, so a cluster never shows in them.
- *A lone block prepares nothing itself.* Its ore reads ground up to 800 blocks off, and the canyons round it. The worker that prepared the node it lies in has made all that; a level-0 node waits for it. A server without mesh workers makes the regions on its tick, as it does for the ground today.
- *Who only asks whether a block is solid* (a tree, the shading of a node's edge) does not work out which rock it is.

| Test | The mistake it catches |
|---|---|
| `without_the_switch_not_one_block_changes` | The switch leaks |
| `a_canyons_wall_changes_rock_at_the_edges_of_its_cliffs` | Two stacks, or corner values used in a calm cell |
| `no_bed_jumps_on_the_way_out_of_a_canyon` (tunnels of 1,000 blocks from the wall, and shafts from the floor: height in the stack changes at most 2 blocks a block more than the folds do there of themselves, away from faults) | `tilt` cut off at the listed cells; a fade by the box; a roll that fades as fast as the folds |
| `the_folds_are_as_whole_as_the_walls_are_far` | The distance measured to anything but the walls' cells |
| `a_coarse_cell_wears_the_rock_of_a_real_block` | Rock asked at the cell's middle; on a cliff, that of the rim |
| `no_unseen_cell_is_asked_for_its_rock` (an eighth of a node's cells, and none deep down) | The cost of level 1 |
| `no_face_of_a_coarse_node_is_plain_stone` | A cell taken for unseen that is seen |
| `no_ore_lies_in_the_soil` | Ore asked before the soil |
| `a_chunk_of_layers_is_its_blocks` | A chunk that goes by other canyons than its blocks |
| `a_lone_block_of_a_prepared_node_makes_no_region` | `prepare` or `ready` without the canyons round the rock |

The tunnel was to be 700 blocks and to change by 2 at most. The folds alone change by up to 4 blocks a block, far from every canyon [M], and from the middle of the wide test canyon's walls no tunnel of 700 blocks gets out of its reach [M]. So both numbers moved.

- *Goldens*: none; a new one, `rock_layers_canyon`, with the switch on. *Measured*: `--bench worldgen` with and without the switch, nodes at levels 1 to 3; at most 1.25 times without, as the canyons' budget is [R].

**PR 5. The far terrain.** The far part of §3.

- *Files*: `crates/world/src/far_rock.rs` (new: the beds that show in a patch), `layers/column.rs` (new: the beds of a wall in bands, one by one or as their mean), `crates/world/src/far.rs`, `crates/render/src/far.rs`, `aggregate.rs`, `far.wgsl`.
- *Tests*, each with the mistake it is there for:

| Test | Catches |
|---|---|
| `still_rock_keeps_its_beds` | A canyon's far wall read by rows of 8 |
| `a_band_is_the_mean_of_the_blocks_in_it` | A band that is the mean of other blocks than those it is drawn over |
| `the_nearest_colour_is_near` | A mean written as a rock and a share that stand for another colour |
| `a_far_patch_wears_a_canyons_beds`, `a_far_patch_wears_the_mean_of_winding_beds` (every face against the blocks behind it) | A canyon's wall that is not block for block that of its beds; a wall or top in winding rock that shows one bed, or a mean of other blocks than its own |
| `a_far_quad_climbs_as_its_gentler_side` | A slope read into a quad that lies level on the edge of a cliff |
| `a_patch_that_stands_in_shows_no_plain_stone` | Rock asked only for the heights the patch itself stands at, while its coarser stand-in stands higher |
| `a_far_patch_of_layers_is_prepared_whole` | A job that has to work out canyons by itself |
| `a_patch_of_layers_has_room_for_its_faces` | Beds that cut a patch into more faces than the renderer has room for |
| `every_kind_of_face_survives_the_packing` | A rock past the eighth clipped; the bits of the mean lost |
| `the_far_mean_is_the_mean_of_the_cards` | A mean of the colours that forgets how common each rock is |
| `a_slope_of_layers_has_one_colour_at_every_level` (a canyon's wall in voxels of 1 to 8 blocks and in far quads of 8 to 32) | A level that leans to some of the rocks: the slope changes colour as a player walks to it |
| `a_face_shows_its_share_of_the_mean`, `the_mean_in_a_rock_is_drawn_as_the_reference_says` | A shader that reads the share of the mean from other bits, or mixes otherwise than the reference |
| `a_swap_changes_winding_rock_little` (the colour of each square of a slope drawn at two levels, its ground laid bare) | One bed a quad instead of a mean; a mean that leans to some of the rocks |

- *Goldens*: `far_*` only if the shader's sums change for plain ground; they should not. New: `rock_layers_far`. *Measured*: `--bench 64`, faces per patch, and the frame.

**PR 6. Looking.** The game with the switch on, in a world of its own: a canyon, a bare mountain, a tunnel along a bed, a shaft. Bright beside calmer. What is wrong becomes a test first. Numbers of §8 may change here.

**PR 7. On.** Waits for steps 5 and 6 of `ORES_AND_TOOLS.md` (§4.2); 1 and 2 are in. On a mountain the layers show only where steep land is bare rock (`BIOMES.md` §7.2, rule 3), which is not built: until then they are seen in canyons, cave mouths and diggings. The game calls `with_layers`, which by then takes every switch the game's maps have (`the_layers_come_with_all_that_the_game_has`: a switch the game gets and the layers do not); `WORLDGEN_VERSION` + 1; `iron.ron`, `OreSet` and `with_ores` go; so do the iron pick's item and picture; `iron_ore.png` is drawn anew.

- *Tests*: `a_save_of_the_version_before_is_set_aside_untouched` (the number was not raised); the simulation's pinned hash moves, and the PR says why.
- *Goldens*: every picture with bare stone: `iron_ore`, `cave_mouth`, `terrain`, `materials`, the `mountain_*`, `maps_mountains`, `far_mountain_range`, `far_terrain_to_the_horizon`, `lod_boundary`, `morph_level_1`, `ring_edge_288m`. Each is looked at, and the PR explains what changed.
- *Measured*: `--bench 64` and `--bench worldgen`, before and after, a row each.

## 8. Choices filled in

| What he left open | What we build | The other choices | Where |
|---|---|---|---|
| Whether a canyon's colours are the rock types | Yes. A band is a bed of one rock, so walls show black, yellow and white-blue too | Only the eight colours on walls, ore rock elsewhere; one rock a layer, which he found too flat | `ROCKS`, `rock.rs` |
| The order of the rocks | Shuffled, any three in a row differ | The palette's fixed order: a wall that repeats every 160 blocks | `layers/beds.rs` |
| How many small lenses | One per 60 blocks of bed, 6 to 32 thick. The same look as he chose, now that bands add edges | One per 40: busier. None: calm, 14% of beds end instead of a third | `LENS_EVERY` |
| How common each ore's rock is | Of 26: iron 4, coal 4, copper 3, gold 2, power 2, diamond 2, emerald 1, no ore 8 | Diamond 1; no empty rock at all | `cards` in `ROCKS` |
| How fast clusters grow | From about 6 blocks at the surface to about 146, level at 512 | Level at 768: 12, 22 and 49 blocks at 60, 128 and 256 instead of 16, 34 and 82 | `layers/clusters.rs` |
| How many clusters | One per 16-block cell; all kept at the surface, falling in a straight line to 5 of 8 from 256 blocks in | 5 of 8 everywhere: an ore block every three minutes at the start; all everywhere: a deep 1.6 times as rich | `FEWEST`, `FEWEST_AT` |
| How large the clusters of a rare ore are | A quarter smaller across for gold and the power ore, half as large across for diamond and emerald | One size for all: 120 diamonds in one find | `size` in `ROCKS` |
| How thin a layer may get before it ends | 3 blocks | 2: nearly twice as many loose blocks in steep rock | `THIN` in `layers/cell.rs` |
| Bright or calmer | Bright | Calmer by 35%: more like stone, rocks harder to tell apart | `srgb` in `ROCKS` |
| The colour of the power ore's rock | Redder than the canyons have it now | As it is: too like the brown rock without ore | `srgb` of `rock_3` |
| How near a canyon the winding starts | 24 blocks behind the wall, whole at 624 | At once: beds break off at the wall. 1,200: straight rock for longer | `SHUT`, `FADE` |
| What each ore needs | Wood for coal, stone for copper and iron, copper for gold and the power ore, steel for diamond and emerald | Stone for gold too | `requires_tier` in `assets/blocks` |
| What the rocks give | Cobble, all of them | Cobble in the rock's colour: building in colour, and 11 more items | `drops` in `assets/blocks` |
| How long what comes out of an ore lies on the floor | 30 minutes, as raw iron | 5 minutes, as cobble | `rarity` in `assets/items` |
| Whether a player can hold the new rocks | No: they give cobble, as the eight of the canyons do. The six ore blocks can be had in creative | An item for all eleven | `assets/items` |
| How long coal burns | 8 smelts, as in the classic game | 4, one log's worth: hardly worth a detour | `burn_ticks` in `coal.ron` |
| What the power ore gives | 4 dust | 1; a random count, which the drops cannot do yet | `power_ore.ron` |
| What a far mountain looks like | Its bands grow fainter as quads grow: beside the voxels' about two thirds as strong from 1,024 blocks on, half from 2,300 on and one warm colour from 4,500 on [C]. Canyon walls keep theirs | Bands as strong as near by, to the horizon: they are drawn again at every swap of levels. One colour from 2,048 on, by a fade with the distance (tried) | `ALL_ROCK` in `far_rock.rs` |
| How fine a far wall shows its winding beds | A band every 8 blocks of height up to quads of 32, every quarter of the quad at 64 and 128, one for the whole wall from 256 on | Every bed at its own edges: up to twice the faces, for edges that run through a quad's width aslant anyway | `STEP`, `ALL_ROCK` in `far_rock.rs` |
| Which rock the top of a coarse cell wears | That of the top block of one of its columns, the one its grass or soil comes from; on a cliff that at the cell's own height | That at the cell's own height everywhere: a rock level 0 may not show there | `top_block` |
| What a coarse node's side shows deep in the ground | Plain stone, where a cave of level 0 runs into it | Its rock: up to 4,000 more cells to ask in every node under the ground | `coarse_cells` |
| Ore seen from afar | Not beyond the nearest level | On levels 1 to 3 too: cubes of ore of up to 8 blocks | `coarse_block` |

## 9. Left out, and where this design is weakest

**Left out**: recipes and smelting of the new metals, steel, caves, the nether-like dimension, rock in the mountains' climb (step 5 of `LAND.md`, §6.2 there: it owns the switch and the top of the hard layers the maps climb with), a grain of thin lines inside a bed (the textures' work), coloured cobble, conversion of old worlds.

**Weakest**, the worst first:

1. **Whether the start is fun.** An ore block about every two minutes down a bed near the surface, against 1% iron in all stone today. The numbers are measured; the play is not. `KEEP` and the radius at the surface are the two constants for it.
2. **A shaft beats a layer for "any ore".** The owner wants players to follow layers. The reward for that is choice, and coloured rock that shows the way. If play shows that everyone digs straight down, cluster size could count distance *along* the bed only. That is another rule, not another number.
3. **The join of the voxels and the far terrain.** At 1,024 blocks a wall goes from beds in their own colours to bands of their mean, about two thirds as strong [C]. The colour of the slope as a whole stays, its grain does not.
4. **The cost was measured outside the game**, on flat land, without the ground heights, caves or storage. The comparison with the iron noise is of the same kind on both sides, but the noise was copied by hand.
5. **Waiting for canyon walls 648 blocks away** makes more jobs wait than today, and reading land 560 blocks round needs more of the maps. The waiting was not counted; the heights of the land were (§1.5): 0.6 ms for the first chunk in a new land.
6. **Mountains.** Until step 5 of `LAND.md` their layers and their ledges have nothing to do with each other. On a bare mountain that will be seen.
