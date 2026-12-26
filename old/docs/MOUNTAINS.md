# The mountains

**Status: the design to build from**, for block 3.5 of the roadmap (#357, #358, #359), and for where a river falls anywhere in the
world. It builds on `LAND.md`, which comes first. The gaps are filled logically and not asked (`PHASE3_ARCHITECTURE.md` §12.22.9): a
value the owner did not give is **PROVISIONAL**, stands in one place in the code, and is in the table of §15. He sees the result, and
his word replaces ours.

**Labels on numbers.** [M] measured for this design on the real ground of a young range (the prototype's height files of seed 1000:
squares of 4 and 19 km, with and without rock). [C] calculated: the rule of §5 run over that same ground, or a sum over the maps' own
noise. [R] from this repository, with the place. [E] estimated: nobody has measured it. Heights and distances are in blocks. "§12."
with a number behind the dot is a section of `PHASE3_ARCHITECTURE.md`; any other § without a file's name is in this document.

## 1. What the owner said

- The look: *"het moet er vooral echt adembenemend uitzien. denk aan zwitserland enzo"* (`PROPOSAL_CLIMATE.md` §0).
- How much: *"denk het merendeel best flinke bergen of heuvels"*, now and then a delta *"dat vlak is als nederland"* (§12.22.3).
- Young and old: *"de nieuwe mogen lekker stijl zijn en de oude veel gematigder. lekekr afwisseling."*
- The way up: *"dat je wel [...] een route omhoog kan vinden/maken door af en toe wat blokken weg te halen"*. And of a summit:
  *"een top is in het echt ook niet makkelijk bereikbaar"*, *"de klim zelf [is] ook wel een uitdaging"*.
- Water: *"denk vooral ook aan watervallen"* (§12.22.1); decided there: where a river falls over a cliff or a hard layer of rock.
  *"een bergmeer is ook leuk"*.
- Snow: with height as cold, *"dan heb je ook een wisselende ijshoogte denk ik"* (§12.22.2).
- Walls: *"een berg mag prima in stijlheid wisselen. het moet er vooral realistisch uitzien met die richels enzo."*
- From far: *"het landschap moet qua vorm hetzelfde blijven als je dichterbij loopt"* (#385).
- A goal, and change on the way (2026-12-24, after flying over the land for the first time): *"je bent uren bezig en je ziet geen
  duidelijke piek. wellicht dat een duidelijke piek in de verte wel helpt ook. nu golft het alleen maar"*, and *"wellicht toch ook meer
  hoogte variatie soms, waar sommige heuvels veel steiler zijn opeens"*. What there is stays: *"de basis is goed"*.
- Above all: *"ik heb liever dat het consistent goed is, dan dat je vage fouten hebt en te erg probeert"*.

## 2. What the player sees

0. **There is a mountain to walk to**: one summit that stands alone, some 800 blocks over the land round it. You see one from five
   places in ten, and else from a hill further on: a new one every 3 to 8 km. Between it and you the hills are gentle for a while and
   then, for a kilometre or two, suddenly steep (§8.1).
1. **From the plain**: a young range on the horizon, grey cliffs and green ledges under the snow. An old range beside it is round
   and green to the top.
2. **You walk in along a river.** The valley opens. The floor is flat, a meadow 200 to 400 wide, with a slow river in it. On both
   sides stands a wall of rock, 100 to 200 high at its best, and over its edge you see the mountain go on.
3. **Brooks come over the edge.** Side valleys end high in the wall, and their brooks drop from there to the floor. You pass one
   about every 300 blocks.
4. **After 400 to 1,500 blocks the valley ends in a wall**, bent like a horseshoe, and the river itself comes over it: a fall of 80 to
   140. Above it lies the next floor. A main valley is a stair of two to eight such floors, up to a bowl under the ridge.
5. **Some floors are lakes** between the walls, with a strip of land to walk round and the fall at the far end dropping into the water.
6. **There is always a way.** Where a floor ends, just above a fall, the walls run out and the old slope comes down to the river. There
   you walk up without digging, or with a few blocks taken away. Straight up beside the fall you have to dig.
7. **In the hills and the old ranges** there are no such walls. There a river comes down in small falls of 6 to 24, where it steps
   off a hard layer of rock.
8. **At a canyon** the small rivers fall too: the brooks of the plateau from its rim, and those from outside out of a hole in its wall.

## 3. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| Where do valley floors and walls come from? | **One rule on the finished land**: old height in, new height out, by the height and the distance of the main river beside it (§5) | The maps, the climb and the rivers do not change, so nothing already proved about them has to be proved again. The canyons work the same way (§12.21) |
| Which rivers get such a valley? | Every river of map level 1 in a young range: such valleys lie some 1.6 km apart | Its line is there already and is handed down to the finer levels |
| How high are the walls? | Up to 220: 80 of old valley side, and up to 144 for how deep the river has been laid | The voxels reach 1,024 up (#385). The 500 to 1,500 of #358 does not fit in that |
| What makes the big falls? | The river's drop is gathered into steps of at most 144, one every 1.2 km [C] | A river in a young range falls 60 to 120 a km [M]: far too much for a flat floor, just right for a step every kilometre |
| What makes the falls beside them? | Nothing extra. The brook keeps its height up to the wall, and the wall is there | 3 falls a km of valley come out by themselves [C] |
| And in hills and old ranges? | A river falls 6 to 24 where it passes from a harder layer of rock onto a softer one (§6.2) | The layers are in the maps already (`map/rock.rs`) |
| Who says where a fall is? | One record, `Fall`, made in one place, handed out by the query everybody already asks for rivers (§6) | Near blocks, far terrain and water must show the same fall |
| Is there a way up? | Yes, at the lower end of every floor, by how the rule is made: there it changes nothing (§7) | 41 floors tried: from 31 of them you walk to the top without digging, from the worst after 6 blocks [C] |
| The rock in the climb: on or off? | **On, as the first step** (§8). `LAND.md` and `ROCK_LAYERS.md` each left the switch to the other | Without it a young range is one slope: nine tenths of it lies between 27 and 45 degrees, and nothing is steeper [M] |
| Lakes? | One floor in four is a lake; the bowl at the top of a valley one in two (§5.4) | A lake is the floor dug out under the level of its own lip. No new kind of lake |

## 4. What the world does today

A place is as high as the cheapest climb to it from the sea, and a step costs its length times the steepness there
(`crates/world/src/worldgen/map/`). The rivers are the ways those climbs share. Four map levels do this, each finer one starting from
the rivers of the one above. `map/steepness.rs` says where a range lies (its weight, 0 to 1) and how young it is (its age, 0 old to
1 young), with one row of steepness for old ranges and one for young.

| Today | |
|---|---|
| Highest summits, three seeds | 2,299, 3,270 and 2,075 [R §12.7] |
| Share of the land: young range, old range | 9 to 10%, 7 to 10% (weight times age over a half; a square of 2,048 km, three seeds) [C] |
| From the middle of the map, where a world starts, to young mountains | 18 km in the middle case of 24 seeds, within 26 km in 16 of them [C] |
| Slope of a young range, share over 27 / 45 / 60 degrees | 88 to 90% / 0.1 to 0.5% / 0 [M] |
| The same with the rock in the climb (built, off in the game) | 37 to 53% / 16 to 20% / 5.6 to 6.7% [M] |
| How a big river (4 km² or more) falls in a young range | 60 to 120 blocks a km [M] |
| How high the land stands over that river, 100, 350, 750 and 1,500 blocks from it | 43, 137, 220 and 390 in the middle case [M] |
| How high the skyline stands, seen from that river | 25 degrees, all bearings averaged [M] |
| Places where water drops two blocks or more | none in 31,799 pairs of river columns [R `WATER_FLOW.md` §7.6] |

So the mountains are high enough, and they are one long even slope. There is no flat ground beside the river, no wall, no fall, and
nothing that tells one valley from the next. That is what this design adds. It adds no height.

### 4.1 The older plan, brought to this land

| Form | In #358 and #359 | Now |
|---|---|---|
| The basis: `P`, `B = P - D - Δ`, `S_MAX`, the mask `G` | formulas on a river network | **Dropped.** None of them exist since §12.1. The idea stays: big rivers are laid deeper than small ones |
| Valleys with a flat floor and steep walls | floors 200 to 600 wide, walls 500 to 1,500 | **Kept.** Floors 200 to 400; walls up to 220, because the voxels reach no further (§5.5) |
| Side valleys that end high, with a waterfall | at 70% of the joins, 60 or higher | **Kept**, at nearly every brook that reaches a wall (§6) |
| Long lakes | one valley in seven, several km long, 80 deep | **Changed**: one floor in four, 400 to 1,500 long, 30 deep (§5.4). Lakes of several km are `LAND.md`'s |
| Bowls with a small lake at the head of a valley | an extra bowl of 400 to 700 radius, back wall 300, 4 in 10 with a lake | **Kept without an extra feature**: the rule of §5 goes round the end of the line. Radius 300 to 400, back wall up to 220, a lake in one of two |
| Horns and sharp ridges | not a feature, what remains between bowls | **Kept as that.** A ridge is where two climbs meet, so it is a crease already. The test that a crest is under 60 wide 50 under its top is dropped: it asks for walls on both sides, and he wants a way up |
| Bare rock where it is steep, meadow where it is gentle, a tree line | rules of its own | **Dropped here**: `BIOMES.md` has all three (rock where the ground steps 3 or more, the tree line by warmth, the alpine meadow) |

## 5. The valleys: one rule

The maps do not change. The land is made as it is today, the old rivers in it, and then the rule lays the main rivers deeper and
presses the land beside them flat. Everything follows from one function of three numbers.

### 5.1 The stair of a main river

**A main river** is a line of map level 1 where the land is young. Young is a number, `youth`: the larger of range weight times age
and the weight of a plateau's ring, whose slopes are a young range's. From 0.3 a river is a main river. That is 13 to 15% of the land
[C], with 0.6 to 0.7 km of main river on every square kilometre: valleys some 1.6 km apart.

Such a line runs through a node of its map from the middle of one edge to the middle of the next: 2 to 3 km, with a drop of 50 to
400. **The heights at these two ends never change**, so one piece needs to know nothing of the next. Between the ends the drop is
gathered into steps:

```rust
/// How a river's drop is gathered. A pure value of its map-level-1 node (of map level 2 for a small ledge, §6.2).
pub struct Stairs {
    base: i32, // the old height at which the line leaves the node, 1/256 block
    step: u8,  // the height of one step, whole blocks
    n: u8,     // how many steps
    rim: u8,   // how high over the old river the floor reaches, blocks: 80 * youth. 0: a ledge, no valley
    kind: u8,  // Step or Ledge
}
```

`n` is the drop divided by 144, rounded up; `step` is the drop divided by `n`, in whole blocks. Under 24 there is no stair. `level(was)` gives, for a
point of the line whose old height was `was`, the level of the floor it now runs on: `base + step * floor((was - base) / step)`; above
and below the stair it is `was` itself.

Where two main rivers meet in a node, the node has one stair, from the arm with the most water, so both arms stand on one floor where
they meet. A line of map level 2 or 3 that follows a main river has its heights already (they are handed down with it), so it finds
its floor from its own old height. The eight bytes go down with the line, as the area and the water do today.

### 5.2 The cut

For a column within 512 of a main river. `h` is its height on the old land, `was` the old height of the river at its nearest point,
`e` the distance to it. Integers, in 1/256 block.

```rust
fn cut(h, was, e, s: &Stairs) -> Cut {
    let over = max(h - was, 0) + max(e - FLOOR_RUN, 0) / 2; // how high over the river it counts
    let t = s.level(was - max(s.rim - over, 0) / NOTCH);    // the level of the floor here
    let deep = was - t;                                     // how much lower the river now runs
    let open = min(deep / OPEN, 1);                         // 0 at the lower end of a floor, 1 from 40 deep
    let r = s.rim * open;                                   // up to here it is floor
    let foot = t + (was + r - t) / KEEP;                    // where the wall starts
    if over <= r { Floor(min(h, t + (h - t) / KEEP)) }
    else         { Wall(min(h, foot + (over - r) * (1 + (WALL - 1) * open)), foot) }
}
```

With `FLOOR_RUN` 220, `NOTCH` 10, `OPEN` 40, `KEEP` 32, `WALL` 6. With more than one main river near, the lowest answer counts. Tried on
600,000 cases [C]: it never raises land, land that was higher stays higher, a river's level never rises on its way down, and 512 blocks
from the river it changes nothing.

- **The floor.** Land that stood less than `rim` over the river is pressed flat. A thirty-second of its height is kept, so a meadow
  rises 2 or 3 blocks from the river to the wall, and the river falls 3 or 4 along the whole floor, a block at a time.
- **The wall.** Beyond the rim the land climbs six times as steep as it did, until it meets the old land: some 3 up for 1 along. The
  climb goes through the rock (`Stack::up_cliff`, §8): hard layers stand upright, soft ones are ledges. That is the wall he approved
  for the canyons (§12.21.2).
- **The lower end of a floor.** The old river comes down to the level, `deep` goes to 0, and the rim and the wall go with it. There
  the land is what it was, and there is the way up.
- **The upper end.** A block further up the river the level is a whole step higher: the head wall. `NOTCH` lets the lower floor reach
  some 70 further along the river than at the sides, so the wall bends round the fall like a horseshoe.
- **The head of the valley.** Where the line starts, `e` is the distance to a point, so floor and wall go round it: a bowl.
- **Side valleys** need nothing. Their land is lower than the land beside it, so the wall bends into them, and their brook arrives
  at its edge at the old height.

A main river's own level is the floor's at `over = 0`. A brook takes the same function at its own points, with `foot` in place of the
wall: it does not run down a wall, it falls (§6). Then one pass down the tree, highest node first, holds every line at or under the
level above it, so that water never climbs. That pass exists (`map/water.rs` does one). It has work at the lower end of a floor only,
and never over a longer stretch than 241 blocks [C]; a region of map level 3 has 896 around it, so two regions agree.

### 5.3 What comes out

The rule run over the real ground of a young range, with as many main rivers as map level 1 has [C]; the rim at 80:

| | Before | After |
|---|---|---|
| Flat valley floor, share of the range | 0 | 13 to 21% |
| Wall, share of the range | 0 | 4 to 5% |
| Width of a floor in its upper half: the narrowest tenth, the middle, the widest tenth | - | 190 to 230, 270 to 360, 330 to 470 |
| Length of a floor, the same three | - | 260 to 450, 410 to 670, 1,300 to 1,500 |
| How deep the land is cut on floor and wall: middle, most | - | 100, 200 |
| Slopes over 45 / 60 degrees, with the rock in | 16 to 20% / 5 to 6% | 18 to 22% / 9% |
| The skyline from a floor: the quarter of the bearings where it is highest | 31 to 35 degrees | 36 to 41 degrees |
| The highest land within 1,152 blocks, over the place itself: most in a square of 19 km | 687 to 765 | 787 to 866 |

### 5.4 Lakes on the floors

A floor of a step of 64 or more is a lake if the hash of its node and step says so, one in four; the topmost floor, the bowl where a
main valley starts, one in two. Only where `LAND.md`'s rule lets a pan hold water (`Lake::wet`, from the climate).

In such a floor the ground under `0.75 * r` is dug below the level `t`, `(0.75 * r - over) / 2` deep: 30 in the middle of a full floor.
The water stands at `t`. The outer quarter stays dry: a strip of some 20 to 50 between water and wall to walk on. The floor
narrows to nothing at its lower end, so the lake ends in a point at the lip, where the river leaves it and falls. The river comes in
over the head wall. 400 to 1,500 long, 150 to 300 wide.

**It is not a `Lake` record.** It is ground lower than the water of its floor, so who asks for the ground gets the water with it
(`Raised::water`), as at a river; the river's line inside it draws no channel.

### 5.5 How high it may be

The voxels hold 1,024 blocks over the player and 1,152 round him; beyond that the far terrain takes over (#385). Of land that stands
higher over a place than 1,024 within that distance the far terrain draws what lies over the box, coarser and with nothing missing
(`a_top_over_the_box_is_drawn_by_the_far_terrain`). In the ranges the most is 888 with the rock in [R #385]. The rule adds at most 117
to the highest of a square [C]: some 1,005. So 144 for a step and 80 for the rim are what fits. A summit of §8.1 can fall further, one
in a hundred does.
Walls of 500, as #358 had them, wait for a box that follows the land (the footprint design in #385).

### 5.6 Where the rule does nothing

- **Old ranges, hills and plains**: `youth` under 0.3. Their valleys stay the open V they are.
- **At a lake of the maps.** A node with a lake of its own map level or a coarser one in it gets no stair, nor a ledge (§6.2), and map
  level 2 chooses no lake within 512 of a stair's line. A lake keeps its one level.
- **On land a canyon lifts.** Where the stair is read, a node inside a canyon's rectangle has none. It cannot be decided where the
  stair is made: the canyons are found from the lines of map level 1 themselves.
- **For a dry river** the rule holds in full, but nothing falls. A dry step is a cliff with a dry bed over it.

### 5.7 Tried and rejected

- **Walls in the climb** (a height added to an edge of the map, or a band of steep land beside a river). The climb looks for the
  cheapest way and goes round a wall: the wall moves the rivers that made it.
- **One table of floor levels for a whole range** instead of a stair per piece. A big river that leaves the range between two levels has
  to climb back to its own.
- **A depth that fades out with the range.** The same: where the depth shrinks faster than the river falls, water climbs.
- **A record per valley, as a canyon has.** A canyon's record searches the lift of every line round it. There are some
  hundred times as many valleys as canyons.
- **A rim of 96** (floors a fifth wider): the worst way up grows from 6 blocks to 17 [C].

## 6. Where a river falls

This holds for the whole world, not for mountains alone. `WATER_FLOW.md` §10.2 calls it step G0 and leaves the answer to the land; its
step L6, the field `fall_top` and the `fall` bits of a far face (`PHASE3_ARCHITECTURE.md` §12.27.2) read what is made here.

### 6.1 The record

```rust
/// A drop of a river's water at one point of its line, of 2 rows or more.
pub struct Fall {
    pub x: f64,            // the lip: a point of the line
    pub z: f64,
    pub dx: f32,           // the way the water runs there, a unit vector
    pub dz: f32,
    pub top: i32,          // the row of the water's surface above the lip, whole blocks
    pub foot: i32,         // the row of the water's surface below it
    pub half_width: f32,   // of the wet channel at the lip, blocks
    pub kind: FallKind,    // Step, Wall, Ledge, Rim, Spring
}
```

`Hydro::near_area` makes it together with the line it lies on, and `Near::falls()` hands it out beside `Near::lakes()`. **The line
itself carries the drop**: at the lip it has two points on the same place, one at `top`, the next at `foot`. A dry river has no falls.
Nothing of it is saved or sent; it is worked out from the seed and the place, like the river.

### 6.2 The five kinds

| Kind | Where | Height | Decided on |
|---|---|---|---|
| **Step** | A main valley's river, where its old height comes down to the next floor of the stair (§5.1) | 24 to 144 | Map level 1, in the node's `Stairs` |
| **Wall** | A side valley's brook, at the first point of its line where the cut answers `Wall`. `top` is the brook's own level there, `foot` the cut's | up to 220, 110 to 140 in the middle | Nowhere: found on the line of the map level that is asked, since the wall is a function |
| **Ledge** | Any other river, where it passes from a harder layer of rock onto a softer one | 6 to 24 | Map level 1 for its own lines, map level 2 for the lines that start there; in the node's `Stairs`, `n` 1, `rim` 0 |
| **Rim** | A brook that rises on land a canyon has lifted, at the rim | 200 to 450 | The canyon's record |
| **Spring** | A small river from outside such land, out of the canyon's wall | 20 to 150 [E] | The canyon's record |

**The ledge.** For a piece of a wet line without a stair of §5: walk down its points and read the layer the river lies in
(`Stack::inverse_hardness` at its height less the rock's tilt, the tilt linear between the two nodes). At the first point where the
layer is softer than at the point before, the river falls. `E` is its height there and `h_out` its height where the piece ends:
`step = min(24, E - h_out)` whole blocks, and under 6 nothing is made. The stair is `base = E - step`, `n = 1`. Below the fall the
river runs level until its old line comes down to it, and the land beside it follows as it follows every river
(`river_ground.rs` never leaves ground near a line higher than so much over it). On that
stretch the sides climb at least 1 in 4, so the land is whole again within 90 blocks; at a hill's own slope it would take 330, and the
river is only looked for within 256. At most one a piece: a piece is 300 blocks on map
level 2, 2 to 3 km on map level 1.

**The slot.** At a wall and at a rim the water must hang free. The line goes on at `foot` from the lip, and its segments from the lip
to the foot of the wall take a side slope of 6 (`Seg::g`) in place of the river's own. So the wall has a cleft there, about a sixth
as wide on each side as the fall is high, with the fall at its back.

**On land a canyon lifted** (step 3b of §12.21.11, which this replaces):

- **A brook that rises on the lifted land** is lifted with it, in full, up to the rim, and falls to the canyon's floor in one drop.
  §12.21.2 had it come down in a chute as steep as the wall. One fall needs no search for its lift and is as little a way down.
- **A small river from outside** (under `A_SIDE`) is not lifted at all. It runs up to the foot of the front and ends there in a pool,
  where the land over its line first stands 2 blocks higher than it did. It goes on under the ground, unseen; no cave is made for it.
  It comes out of the canyon's wall at the height where it sank, less one block for every 64 of the way, where the wall along its line
  has that height, and falls to the floor. *"opzich ben ik niet tegen ondergrondse rivieren"*.
- **Its old bed on the plateau**, the dry bed of today, carries only what the plateau itself gives it: the water of the line less what
  sank. Where that is under `QEND` there is no bed at all, and the land lies whole.
- The canyon's own river changes nothing: all this water is in its sum already. Both kinds are found when the canyon's record is made;
  6 to 52 lines enter one [R §12.21.2].

### 6.3 Who reads it

| Reader | What it does with the record |
|---|---|
| **The near blocks**, `river_ground.rs` | No segment is made between the two points of the lip. So every column belongs to the river above it or below it, and ground and water drop between two neighbouring columns |
| **The water's cells** (`WATER_FLOW.md` D8, L6) | `fall_top` and `fall_lip` where two neighbouring river columns stand 2 rows or more apart, within `half_width + 2` of a lip |
| **The running surface** (R4) | `rapid` 3 on the columns along the lip, foam 1 there and 3 at the foot. Classes 1 and 2 stay the line's slope |
| **Coarse cells**, 160 to 1,024 blocks away | The same query at their own width. The riser between the two cells the lip lies between gets `push` and foam 2 |
| **Far quads** of 32 to 2,047 | The same query: map level 3 answers up to 511, map level 2 from 512. A river at least half the quad wide: foam 2. A narrower one: the wall's three `fall` bits, from the share of the quad's width |
| **Far quads** from 2,048 | Nothing. They stand some 90 km away |
| **Tests and pictures** | `places::nearest_fall(gen, kind, least_height, least_width)`, with an entry for a river 1, 2, 3 and 5 wide |

Nobody works out a fall for himself. A drop without a record is drawn as a cliff.

**It does not jump when you come closer.** A step and a ledge are one value of a coarse node, handed down, so every map level has the same
ones at the same heights; the lip lies where that level's own line passes the height. Lines of map levels 2 and 3 lie 3 blocks apart
in the middle case and 34 at most [R §12.17]. A wall fall is found on each level's own line, with the same difference. Brooks that
exist on map level 3 alone (under 0.13 km², a block wide) appear where that level starts, some 33 km away.

### 6.4 How often

| Land | Falls | On a day's walk of 11 km, in daylight |
|---|---|---|
| Young range, along a main valley | a step every 1.2 km and 3 side falls a km [C] | some 45 |
| Young range, anywhere | 2.5 a km² from steps and walls [C], and ledges in the brooks above | 15 to 20, 250 blocks to each side [E] |
| Old range | a ledge every 1.5 to 3 km of river [E] | 5 to 9 |
| Hills | a ledge every 10 to 15 km of river [E] | one |
| Plains and deltas | none: a river there falls 1 to 8 a km [M] | none |

A river meets a softer layer about once in every 110 blocks it comes down: a layer is 55 thick on average and the next one down is the
softer in half of the cases [C, `map/rock.rs`]. In a range the layers lean, and it meets one sooner.

Steps and walls in a young range, falls for every km of river, by the width of the river and the height [C]. 67 km², 147 km of river:

| Height | 1.2 to 1.3 wide | 1.3 to 1.7 | 1.7 to 2.3 | 2.3 to 5 |
|---|---|---|---|---|
| 6 to 24 | 0.03 | 0.04 | 0 | 0 |
| 24 to 64 | 0.15 | 0.26 | 0 | 0 |
| 64 to 128 | 0.35 | 0.49 | 0.63 | 0.14 |
| 128 to 192 | 0.51 | 0.48 | 0.44 | 0.14 |
| over 192 | 0.06 | 0.07 | 0 | 0 |

So nine falls in ten are 1 to 2 wide: a white thread on a high wall. The wide ones are the steps of the bigger rivers.

**The count `WATER_FLOW.md` asks for before it builds.** `falls_census`, an ignored test in `hydro/tests.rs` that prints; its table goes
in the pull request of step 2 below, and again in those of steps 3 and 4. Three seeds; in each a square of 8 km of plain, hills, old
range and young range, found by rule. For each: km of wet river by width; falls a km by height, width and kind (the classes above);
the share of river columns with `rapid` 0, 1, 2 and 3. Beside it a test that does run, `falls_come_as_often_as_designed`: a plain has
none, hills at least one in 25 km of river, an old range one in 5, a young range one in 2, and none anywhere is higher than its kind
allows. If hills have fewer, the lever is `LEDGE_LEAST` (6, down to 4), never a die.

## 7. The way up

**What a player can climb** is what `LAND.md` §6.1 says: a step to one of the four neighbours is free up to one block, and a higher one
costs the blocks he takes away, `rise - 1`. The old slopes are walked. A valley wall is not: 3 up for 1 along costs two blocks for
every block of the way, some 80 for a wall of 120. He can dig that stair if he wants to; he never has to.

**Why there is always a way.** Every floor has a lower end, because every step ends where the old river comes down to its level. The
cut lowers no column by more than `deep * (1 + rim / OPEN)`: at most three times what the river itself is lowered there. At the lower end
that is nothing. So there the old slope, which the climb never makes steeper than a block a block but for one place in 200 [M], comes
down to the water on both sides. You leave the floor there, walk along the top of the wall, and stand above the fall on the next
floor, or go on to the ridge. With the rock on there are cliffs in that slope, with gaps between them; the table says what they cost.

**Checked on the real range** [C], four squares of 4 km, every floor in them, the least number of blocks to take away from the floor to
the highest land of its square (the top 0.5%):

| | Floors | Free | The others |
|---|---|---|---|
| Without rock | 20 | 14 | 1.0 to 2.3 blocks |
| With rock | 21 | 17 | 0.8 to 6.1 blocks |

From one floor to the next is never more than that. The upper blocks round a summit may cost more, and nothing is done about it: *"een
top is in het echt ook niet makkelijk bereikbaar"*.

**How a test holds it for every range**, in two halves:

1. **For every range there can be**: `a_floor_opens_at_its_lower_end`, on the function alone. Over every `was` within a stair, every `h`
   and every distance (in steps of a block), with every rim and step the types allow: `h - cut(h) <= 3 * deep + 1`. No world is made.
   With it, what is left to go wrong is the old land.
2. **For the ranges there are**: `every_floor_has_a_way_out`. The nodes with a stair within 250 km of the middle of the map, three
   seeds, in the order of a hash; round each a square of 4 km; `check::way_up` (from `LAND.md` step 0) from its floor to the next one and to
   the highest land: at most 16 blocks. CI runs 12 squares; an ignored test runs 300, once, in the pull request of step 3.

## 8. The rock goes on, and first

`LAND.md` (#569) leaves it to #570 to switch on the rock layers in the climb, and `ROCK_LAYERS.md` (#570) leaves it to #569. **It is the
mountains' step 1.** It is built and proved (`Maps::with_rock`, §12.15) and off in the game.

- **What it changes.** The heights stay. A young range goes from one even slope to cliffs with ledges between them and gentler land
  behind. Plain land hardly changes: 0.04% of it is over 45 degrees [M]. An old range gets low steps [E].
- **How much wall.** `LAND.md` step 5 takes the hardest layers down to 2.2. A young range is held to 14% over 45 degrees and 3% over 60,
  over thirty ranges (`a_range_has_few_walls`; they have 13.2% and 2.2% [M]). The limits were 12% and 2.5% over six: a guess of ours from
  before the owner asked for young ranges that are properly steep and for hills that suddenly are (§8.1). What must hold is that one can
  always get up, and that has its own test: 600 blocks of height with no step over a block in nine of ten ranges, and at most 16 blocks to
  take away in any (`a_range_has_a_way_up`; none in all 23 of the thirty that have ground so much lower within 1,600 blocks [M]). It holds
  for the land before §5. The valleys' own walls, 4 to 5% of a young range, are meant and are
  counted apart (`a_range_has_the_floors_and_walls_it_should`).
- **The same layers everywhere.** The cliffs of the climb, the walls of §5, the canyons and the ledges of §6 read one `Stack` and one
  tilt. So a ledge a river falls over runs on into the cliff beside it.
- **A fault does not show in the land over it.** It throws the rock by 50 to 300 blocks, and a column's ground is fitted in the layers of
  the rock: it sees the land round it in the rock as it lies on its own side (`rock::Side`, `PHASE3_ARCHITECTURE.md` §12.15). Before
  that a trench up to 60 blocks deep ran along a fault through level land, and a canyon's river hung over it.
- **Which rock shows** is `ROCK_LAYERS.md`'s. Its layers wind; within 24 blocks of a valley's wall they lie calm, as at a canyon's
  (its §3 foresees it), so that a ledge is the top of a layer.

### 8.1 Summits that stand alone, and hills that are suddenly steep

The land changed over tens of kilometres and nowhere faster, so a walk of hours crossed one kind of ground. Counted before anything was
built (`examples/landmarks.rs`; a summit *stands clear* when the skyline falls 2 degrees or more on both sides of it, 2 km off or more):
**one of 439 places** in three worlds saw one, and on 15 walks of 40 km there was none [M].

**A summit** (`map/summits.rs`) is a form of its own, an exact function of the place: `high * up`, in blocks, 0 at its edge.

- **Every map level from 1 on carries the land by it** (`Steepness::lift`). The climb goes up the form on top of what the land costs, and
  never down it for free; a river's line, the middle of an edge and the plane that is fitted through the nodes go along the form, not
  straight. So all levels have the same form, near and far, and its top is a point. Its height differs, for each level still climbs to
  its foot in its own way: at a top map level 1 lies 41 blocks over level 2 and level 2 67 over level 3 in the middle, 412 and 243 at
  most. Drawn it hardly shows: from quads of 512 to quads of 256 a top moves by 2 blocks in the middle and 83 at most [M]. (First a
  summit was a place with a steeper climb only. Each level then added up its own steepness toward the middle, they did not agree there,
  and the river line of the middle node cut the top off: a wide hill with a flat top.)
- **A river's banks go along it too** (`river_ground.rs`). A line's height is first carried to the place that asks by all the form rises
  from the one to the other, and the bank climbs from there. Over the last 64 of the 256 blocks a line reaches it lets go, a block for
  a block: the maps' climb pays every ridge on the way, and a bank knows its two ends alone. The steepness is mixed between the middles
  of the squares of 32, so those do not show. (First the banks climbed at the land's steepness alone. The flank lay up to 235 blocks too
  low along every river, and where the reach ended it stood back up as a wall of up to 200.)
- **Hollow flanks**: gentle at the foot, 30 to 45 degrees in the upper third. The foot lies 2.8 to 3.2 heights out, further where the
  voxels ask it.
- **Ridges and hollows**: two to five ridges reach further out than the land between them. The climb is steeper on a ridge, so the
  streams run in the hollows. A slow noise bends it all, and is 0 at the top.
- **Five kinds**, each another outline: a horn, two heads, a steep front with a long back, a broad great one, a small sharp one. No two
  beside each other are alike, and each has its own height, turn and hand.
- **No trunk river cuts one**: the lines of map level 0 are bent round its foot. What ran past the middle is drawn out along half the
  foot, kilometres of it between two points of the line, so such a line has as many points as it takes to skip no cell of map level 1.
  (With its 49 the course had a hole, in 26 of 48 regions of map level 1: the river ended before it, and the land above had no way down.) No
  lake and no closed basin lies on a flank.
- **Where**: one in a cell of 24 km, where there is room: land all round, no plateau, off the ranges **or on the crest of one**, where it
  stands a third higher than on plain land. The four cells round the middle of the map place theirs near it, some 6 to 13 km off: a goal
  for the first day.
- **You can walk up**: a walker digs nothing over the upper three fifths of ten of them, by the maps and by the blocks [M].
- **The voxels reach nearly all of them** (#385). Of 1,918 summits in 24 worlds 7 fall 1,024 blocks or more within 1,152, 1,079 at most.
  A canyon beside one lifts it by 300 to 430 blocks and its foot by less: of the 190 that have one 13 pass 1,024, by the blocks 1,154 at
  most [M]. From the foot of those the far terrain draws the top (§5.5, `few_summits_fall_further_than_the_voxels_reach`).

**Steep hills** lie where a noise of 6 km is high: map levels 2 and 3 climb at 0.25 and 0.8 there. That is 23 degrees on average,
beside 8 on the land round them, on some 20% of the land [M]. There are none inside a range: it has walls of its own.

Counted now: 40, 55, 55 and 54% of the places on the land of four worlds see one, 2 to 40 km off, and on a walk of 40 km a new one comes
in sight every 3.5 to 7.5 km (the middle of six walks, per world) [M]. Of 20 worlds, 15 have a summit standing clear within 1,300 blocks of
where they start [M].

### 8.2 What the caves and the canyons make of it

- **Caves open high in a mountain where the land has sunk onto them**, and hardly anywhere else: a passage keeps eight blocks of rock over
  it, so it comes out of a flank only at a step higher than that. The lone peak of the default world has such a place 1,450 up. Round the
  highest summits of eight worlds 19 of 2,644 squares of 96 have a mouth in a sinkhole, and one has a mouth in the flank itself [M]. What is
  left over a mouth holds on to the rest (`nothing_hangs_in_the_air_on_a_steep_flank`).
- **The land sinks onto fewer of them.** A sinkhole's slope climbs 26 to 46 blocks, and on a hillside the land's own climb comes on top.
  Where the two together would be bare rock it goes another way, or there is none: 9 in 17 km² round that peak, 27 and 33 on
  gentler land [M].
- **Fewer caves go round.** Deeper valleys cut more of them in two: of all passage on five worlds' land 26% lies in a cave with a loop,
  29% on the same land without the mountains [M].
- **A canyon keeps its walls and its floor.** Its wall is told from the wall's own line, not from how steep the land is, for a steep hill is
  as steep as a wall. Where a canyon has a floor of its own that goes first. A ledge under 8 blocks wide is bare rock. All 82 canyons of four
  worlds hold on this land [M]: no water hangs, and every ford can be waded.
- **A canyon runs past a summit, never through it**: it lies along a trunk river, and that one's line goes round the foot (§8.1).

## 9. The data, and who makes it

| What | Where it lives | Who makes it | Size |
|---|---|---|---|
| `Stairs` | on the river nodes of map level 1, and of 2 and 3 where they follow a coarser line | the region of map level 1 (valleys and ledges), that of map level 2 (ledges of its own lines) | 8 bytes a node |
| A brook's new level: `low_in`, `low_out` at the ends of its line, `at`, where along it it falls over a wall | on the other river nodes of map levels 2 and 3 | their region, after the water, in one pass from the highest node down | the same 8 bytes, and 1 |
| `Fall` | in `Near`, for one question | `Hydro::near_area` | not kept |
| The falls of a canyon | in its record | `canyon/lift.rs` | 40 bytes each, some 50 at most |

A river node goes from 80 to 96 bytes. The old height of a main line is kept: the cut needs it.

Files. New: `map/stairs.rs` (`Stairs`, how it is made, `level`) and `worldgen/valley.rs` (`cut` and its constants), both pure functions that
know no map. Changed: `map/region.rs` and `map/rivers.rs` (fill the fields), `hydro/mod.rs` (`Fall`, the two points at a lip, the old
height and the stair on `PiecePoint`), `river_ground.rs` (the order below), `map/maps.rs` (the bounds), `canyon/lift.rs`, `places.rs`.

**The order in which a column's ground is made** (`WorldGen::ground_at` stays the one place):

1. the maps' ground with the rivers at their old heights: today's code, not touched;
2. the cut, for every main river within 512;
3. the rivers at their new heights: channel, banks, slot. Today's code again, only for lines whose height changed;
4. the canyons, as now.

Integers in 1/256 block, `sqrt` for a distance as `river_ground.rs` has it, ordered iteration, nothing remembered that decides
anything. Everything follows from the seed and the place.

## 10. Seen from far

- **Every quad under 2,048 has the valleys**: map levels 3 and 2 answer with the cut, at the corner's own point, with the same function
  as a block. Map levels 1 and 0 answer without it, and a quad of 2,048 starts some 90 km away.
- **Why there it may be left out.** On average the cut lowers a young range by 17 to 22 blocks [C]. At that switch two levels may differ
  by 128 in nine cells of ten (§12.7). At 512 they may differ by 32, and one quad in ten is lowered by 64 or more [C]. So map level 2
  must have it.
- **No ridge moves.** Above a wall the land is, to the bit, what it was. What stands against the sky from afar is not touched by the
  valleys at any distance; step 1 changes it once, for all distances together.
- **The bounds.** `surface_bound` puts its low side 224 deeper where a stair lies within 512 (80 of rim, 144 of step). Without that a
  valley's floor is culled as if it were under the ground.

## 11. Cost

| What | Budget | How estimated | Measured first in |
|---|---|---|---|
| The rock: a column of a tile | 14.6 to 29 ns | measured [R §12.15] | step 1, `--bench worldgen` |
| The rock: a region of map levels 2 and 3 | from 6 to between 8 and 10 ms | 40 to 75% more in the prototype [R §12.21.8] | step 1 |
| The rock: a chunk column; a node of level 1; of level 2 | 1.3 times one without the rock; -; 1.35 | measured at the same 160 places of two seeds beside `main`, the maps' regions made: 1.19, 1.12 and 1.25 times (1.66, 1.39 and 2.71 ms, GitHub's machine), and a node of level 2 made for the first time 1.33 (3.33 ms) [M]. It was 4 times, until the search for the river line that pulls a point lowest had bounds that hold in the rock and on a mountain and the rock's tilt was worked out once an area | step 1 |
| The cut: a column within 512 of a main river | 25 ns; 16 over a young range, 0 elsewhere | a canyon's wall, which looks up the same things, adds under 29 [R]; two columns in three of a young range lie that near | step 3 |
| So a tile of 32 x 32 in a young range | 46 µs, with rock and valleys | 1,024 x 45 ns | step 3 |
| A region of map level 1 / 2 / 3 | + 0.1 / 0.4 / 0.3 ms on 14.5 / 5.8 / 6.0 | one stair a node; two table lookups a point; one distance a brook node [E] | steps 2 and 3 |
| Memory of a view | + 3 MB on 90 | 16 bytes a river node, some 200,000 nodes [E] | step 3 |
| Triangles at the valley eye | within 10% of today | floors are flat and merge, walls do not [E] | step 3, `--bench gate` |

If the column goes over its budget: the nearest main river is found once for a square of 8 x 8, as the canyons' winners are, and only
squares near a wall ask for each column.

## 12. How it meets the other designs

| Design | What passes between them |
|---|---|
| `LAND.md` | Comes first. Its ranges, passes, hills and deltas stay as they are. Its search `check::way_up` is our test. One line on its side: map level 2 chooses no lake within 512 of a stair (§5.6) |
| `WATER_FLOW.md` | §6 is its step G0. Its L6 can start after our step 2, and steps and side falls come to it later through the same record |
| `BIOMES.md` | Nothing changes. Walls are bare by its own rule (rock where the ground steps 3 or more), floors are wood, meadow or snow by their warmth. The snow line is its own, so it differs from place to place: where it is 14.5 °C at sea level, summits are white all summer from 2,030 inland and from 1,150 at the coast. It reads the ground after the cut |
| `SEASONS.md` | Its *"white ledges on dark rock"* gets its ledges. Falls do not freeze; a lake on a floor does, like any lake |
| `ROCK_LAYERS.md` | §8. The switch of the rock in the climb is ours; which rock shows is its |
| `CAVES.md` | Its storeys hang on the valley's level `V`: that is the lowered level. Mouths come where the ground steps 9 or more, so caves open in the walls |
| `VOLCANOES.md` | One more place it refuses: where a stair lies under the cone, or the cone would dam a floor |
| The canyons, §12.21 | A canyon's land has no stairs (§5.6). §6.2 replaces its step 3b |
| #385 | §5.5. Its open test becomes a gate of step 4 |
| `LIGHT.md` | Nothing. When mountains throw shadows, the walls make the evening come early on a floor |
| Villages and buildings, to be designed | A floor is the flat ground of the mountains. `Near` says where one lies and how wide it is |

## 13. The steps

One pull request each. All after `LAND.md` is on in the game. Each of 1, 2, 4, 5 and 6 changes the land, so each takes the next world
version when it goes on (§12.27.1); two that are ready together share one. Every picture comes from `--screenshot`, before the numbers
are fixed, without text in it, at the same places for every variant. **The places**: seed 1000's best young range, and the nearest
main valley, old range and hilly river to where the world starts, found by rule (`places.rs`).

**Step 1. The rock goes on** (§8). `worldgen/mod.rs`, `map/maps.rs`; every pin of the land, and the goldens with a mountain in them, each
named with what changed and why; `BENCHMARKS.md`. *He sees* cliffs and ledges where there were even slopes.
*Pictures*, three variants: the hardest layers to 2.2 (`LAND.md`'s), to 1.8 (fewer walls), to 2.8 (as the prototype had it). From the
foot of the young range, from half way up, from 3,000 in the air, and one of the old range.

**Step 2. Rivers fall over ledges, and the record** (§6.1 to §6.3, the kind `Ledge`). `map/stairs.rs`, the regions of map levels 1 and 2,
`hydro/mod.rs`, `river_ground.rs`, `places.rs`, the count of §6.4. *He sees* the first waterfalls, in hills, old ranges and
mountain brooks: a wall of water until `WATER_FLOW.md` L6 makes them run. **From here that design can go on.**
*Pictures*, three variants: 6 to 24 high (this design), 4 to 12 and twice as many, 12 to 40 and half as many. A brook 2 wide in the
hills and a river of 3 to 5 in an old range, from 30 and from 200 blocks.

**Step 3. The valleys, behind a switch** (`Maps::with_valleys`; §5 without lakes, kinds `Step` and `Wall`). `valley.rs`, the stairs of the
main rivers, the brooks' levels, `river_ground.rs`' new order, the walls through `up_cliff`, the slot. Map level 3 only, so everything
within 33 km. *He sees*, in the pictures: a valley from its floor, with the fall at its end.
*Pictures*, four variants, the ones that matter most: **A** many low steps, narrow (`STEP_MOST` 96, `RIM` 48: floors 140 wide, walls to
140); **B** this design (144 and 80: 280 wide, walls to 220); **C** high and wide (200 and 100: 340 wide, walls to 300; only with #385's
footprint design); **D** as B, with walls of one slope and no ledges. From the floor looking up the valley, from the floor at a side
fall, from the top of the wall, from the air over three floors.

**Step 4. The valleys on, near and far** (§10). Map level 2, `surface_bound`, the voxels' box, the switch gone, `--bench worldgen`, `gate`
and `flight` before and after. *He sees* them in his world.
*Pictures*: one line of sight towards the range at 40, 32, 20, 8, 3 and 1 km, to judge that nothing jumps.

**Step 5. Lakes on the floors** (§5.4). `valley.rs`, `map/stairs.rs`. *He sees* a lake between walls with a fall running into it, and a small
one in a bowl under the ridge.
*Pictures*, three variants: one floor in four with a dry strip (this design); one in two; one in eight, but from wall to wall.

**Step 6. The falls of a canyon** (§6.2, kinds `Rim` and `Spring`). `canyon/lift.rs`, `hydro/mod.rs`, and §12.21.2 and §12.21.11 rewritten to
match. After the canyons are on. *He sees* brooks drop from a canyon's rim and springs come out of its wall; no dry beds that stop.
*Pictures*, three variants: one drop from the rim (this design); three leaps, one off each cliff; the chute of §12.21.2.

Steps 5 and 6 are independent of each other. Step 6 needs step 2 but not step 3; the slot of §6.2 comes with whichever is first.

## 14. The tests

Every one is seen red once before its pull request, with the table "injected, caught by" in it (`scripts/check-tests-can-fail.sh`).

| Step | Test | Turns red when |
|---|---|---|
| 1 | `a_range_has_few_walls`, `a_range_has_a_way_up` (`LAND.md`), on the game's own maps | the rock goes out of the climb; the hard layers get their top back; a wall closes a valley |
| 1 | `a_summit_stands_high_over_the_land_round_it`, `a_summit_has_a_way_up`, `a_summit_has_no_seam_where_a_cell_ends`, `a_summit_is_a_peak`, `summits_side_by_side_are_never_alike`, `a_summit_has_room_and_is_never_far`, `steep_hills_add_steepness_and_a_flank_is_the_summits_own`, `hills_are_steep_in_patches`, `a_basin_does_not_start_on_a_summit` | §8.1 goes out, gets too steep to walk or for the voxels, shows its cells, stands at full height on a beach, or gets a lake without a way out on top |
| 1 | `a_flank_by_a_river_is_the_mountains` (its checks: the end of a river's reach, walls and stairs, the search) and `a_river_leaves_a_summit_its_top`, by the blocks | a river's banks do not go along the form: a wall stands where its reach ends, a column stands alone, tops go missing, and `a_summit_has_a_way_up` finds 244 blocks to dig; the squares of 32 show; the search for the lowest line looks at every line |
| 1 | `few_summits_fall_further_than_the_voxels_reach`, and the renderer's `a_top_over_the_box_is_drawn_by_the_far_terrain` | summits get too high or too steep for the voxels; what stands over their box is drawn by nobody |
| 1 | `a_summits_foot_is_not_cut_off`, `no_summit_stands_on_a_plateau`, `a_cell_with_room_has_its_summit` | a bend reaches further than the form is asked for; a plateau is not looked at; only one place is tried in a cell |
| 1 | `a_place_across_a_fault_lies_in_the_rock_of_the_looker`, `the_land_keeps_its_height_across_a_fault` | the land across a fault is taken in the rock of its own side, and a trench runs along the fault |
| 1 | `nothing_hangs_in_the_air_on_a_steep_flank` | the roof over a cave gets so thin that the rock between two steps of a flank holds on to nothing |
| 1 | `the_same_nodes_from_two_windows_with_summits` | map level 3 is not steep enough beside map level 2, and two regions do not meet at their border |
| 1 | `every_node_is_lower_than_the_one_above_it_with_summits` | a trunk river's line that goes round a summit skips a cell, and the land above it drains nowhere |
| 2 | `a_piece_of_river_keeps_its_ends`: at both ends of every stair the level is the old height | the drop is gathered from the wrong end, or rounding eats a block |
| 2 | `a_ledge_lies_where_the_rock_gets_softer` | the tilt is read at the wrong place |
| 2 | `a_ledge_leaves_no_edge_in_the_land`: 100 to 256 blocks beside a lowered river the land is the old land | the sides below a fall are too gentle, and a low cliff runs along the river 256 blocks off |
| 2 | `a_fall_is_between_two_columns`: at every lip water and ground stand at `top` on one side and at `foot` on the other | a segment is drawn between the two points of a lip, and the fall is a slope again |
| 2 | `every_reader_finds_the_same_falls`: tile, coarse cell of 16, far quads of 64 and 512; same kinds and heights, places within 34 | a reader works one out for himself |
| 2 | `water_never_climbs`: along every wet line of 12 regions of map levels 1 to 3, and across their borders | the pass down the tree is left out, or two regions disagree |
| 2 | `falls_come_as_often_as_designed`, and `falls_census`, which prints | §6.4 |
| 3 | `the_cut_never_raises_land`, `higher_land_stays_higher`, `the_cut_ends_at_512`, `a_floor_opens_at_its_lower_end`: the function alone, over every step and rim | a constant is changed without looking at the other end |
| 3 | `every_floor_has_a_way_out` (§7) | the walls close a floor, or the old land under them got too steep |
| 3 | `a_range_has_the_floors_and_walls_it_should`: floors 10 to 25% of a young range, walls 3 to 7%, the middle floor 200 to 400 wide | the height is taken from the wrong river |
| 3 | `side_valleys_hang_with_a_waterfall`: of the brooks that drain 0.25 km² and reach a wall of 40 or more, nine in ten have a `Fall` of the wall's height | a brook runs down the wall instead |
| 3 | `a_valley_is_the_same_from_two_windows`: columns through two regions, two tiles and alone | a margin is too small, or something remembered decides |
| 3 | goldens `a_valley_from_its_floor`, `a_valley_from_its_wall`, `a_river_falls_into_its_valley` | the picture itself |
| 4 | `a_far_valley_is_the_near_valley`: map levels 2 and 3 at the same points, within a 16th of the quad in nine cells of ten and an 8th in 99 of 100 | map level 2 answers without the cut |
| 4 | `no_ridge_moves`: land above every wall equals the old land to the bit | the cut reaches too far |
| 4 | `surface_bound_holds` with valleys | a floor is culled |
| 5 | `a_lake_on_a_floor_is_level_and_held`: one height, and no lower dry column beside it but at the lip | the lake runs out at its side |
| 6 | `a_brook_of_the_plateau_falls_from_the_rim`, `no_river_climbs_a_front`, and `a_canyon_is_an_obstacle` still green | a brook stops at the rim; an outside river is lifted; a fall became a way down |

## 15. Choices filled in

What a player would notice. All PROVISIONAL.

| What he notices | The other way | Where the value lives |
|---|---|---|
| In young mountains the valleys have a flat floor, 200 to 400 blocks wide, between rock walls of up to 220 | Narrower and lower: 140 wide, walls to 140. Or wider with walls to 300, once the voxels reach further | `valley.rs`: `RIM`; `stairs.rs`: `STEP_MOST` |
| Such a valley climbs like a stair, and at every step the river falls 80 to 140 blocks, about once a kilometre | An even climb without big falls, and only brooks falling in from the sides | `stairs.rs`: `STEP_MOST` |
| Every brook that reaches a valley's wall falls over it: one about every 300 blocks | The small ones run down a gully, and only one in three falls | `valley.rs` |
| You can always walk out of a valley where its floor ends, at most a few blocks to dig. Straight up a wall costs some 80 blocks | Walls closed all round: a valley you dig or climb out of | `valley.rs`: `OPEN` |
| The big valleys are in young ranges alone. Old ranges stay round and open | Low walls in old ranges too: more alike | `stairs.rs`: `YOUTH_LEAST` |
| In hills and old ranges a river falls 6 to 24 blocks here and there: about one in a day's walk in the hills, six in an old range | Lower and more often | `stairs.rs`: `LEDGE_LEAST`, `LEDGE_MOST` |
| One valley floor in four is a lake, with a strip of land to walk round it; the bowl at the top of a valley one in two | More, or fewer that fill the floor from wall to wall | `stairs.rs`: `LAKE_FLOOR`, `LAKE_BOWL` |
| All mountains show cliffs and ledges, as many as `LAND.md` allows | Even slopes, as today | `rock.rs`: the hard class |
| The ranges' summits stay as high as they are, up to 3,270 | Higher: that needs voxels that reach further up first | `steepness.rs`: `YOUNG` |
| Now and then one mountain stands alone, mostly 500 to 1,050 blocks over its land; you see one from about five places in ten, and every 3 to 8 km of walking a new one comes in sight | Fewer, so that one is an event; or higher, once the voxels reach further | `summits.rs`: `CELL`, `KINDS` |
| Near where a world starts one stands 6 to 13 km off, in sight from 15 of 20 starts | Always further off: a goal you find | `summits.rs`: `BY_THE_START`, `OFF_THE_START` |
| About a fifth of the land has suddenly steep hills, in patches of one to three km | Fewer and rougher, or everywhere a little | `summits.rs`: `HILLS`, `HILLS_FROM` |
| A waterfall is as wide as its river, so most are 1 to 2 blocks: white threads on a high wall | Drawn twice as wide as the brook above it | `hydro/mod.rs`: `Fall::half_width` |
| At a canyon a brook drops from the rim to the floor in one fall | In leaps, from ledge to ledge | `canyon/lift.rs` |
| A small river that meets the raised land of a canyon sinks into the ground and comes out of the canyon's wall | It ends in a pond at the foot, for good | `canyon/lift.rs`: `SINK_RUN` |

## 16. Left out on purpose

- **Glaciers** as ice that lies in a valley. The high floors are white by their cold (`SEASONS.md`).
- **Knife-sharp ridges** made by a rule of their own. A ridge stays what the climb and the rock give. (Horns stood here too. The owner
  missed a summit to walk to on 2026-12-24, so §8.1 has them, through the climb and not as a form laid over it.)
- **Walls over 220**, and higher summits: they wait for a box of voxels that follows the land.
- **Overhangs, arches, needles, a cave behind a waterfall, heaps of stones under a wall, a pool worn out by a fall.** Each is a look of
  its own, and can be laid over this land later.
- **Paths, stairs, ropes, bridges.** Climbing aids come later, as he said.
- **Sound and mist**: `WATER_FLOW.md`.
- **An ice fall in winter**: falls do not freeze.

## 17. What is least sure

1. **How it looks.** Nobody has seen it. The sums say how wide, high and often, not whether it takes a breath away. So step 3 makes its
   four variants before a number is fixed, and the pictures decide.
2. **The wall hides the mountain.** From a floor beside a wall you see the wall. The summits stand at the end of the valley and across
   it. If that reads as a gorge and not as mountains, `RIM` goes down first.
3. **The head wall is one straight cliff across the valley**, bent back 70 blocks at the river. It may look cut with a knife. The levers
   are `NOTCH` and the ledges of the rock.
4. **One range of one seed.** All [C] numbers of §5 to §7 come from two squares of it. The tests of step 3 ask 300 floors in three worlds.
5. **Hills and old ranges.** How often a river falls there is worked out, not measured. The count of step 2 says it.
6. **The room above.** 1,005 of 1,024 blocks is close. If the land of `LAND.md` stands higher, steps go to 112 at most, and floors come
   closer together.
