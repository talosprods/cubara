# The mountains

**Status: the design to build from**, for block 3.5 of the roadmap (#357, #358, #359), and for where a river falls anywhere in the
world. It builds on `LAND.md`, which comes first. The gaps are filled logically and not asked (`PHASE3_ARCHITECTURE.md` §12.22.9): a
value the owner did not give is marked **PROVISIONAL**, stands in one place in the code, and is in the table of §13. He sees the
result, and his word replaces ours.

**Labels on numbers.** [M] measured for this design on the real ground of a young range (the prototype's height files of seed 1000:
squares of 4 and 19 km, with and without rock). [C] calculated: the rule of §5 run over that same ground, or a sum over the maps' own
noise. [R] from this repository, with the place. [E] estimated: nobody has measured it. Heights and distances are in blocks.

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
- Above all: *"ik heb liever dat het consistent goed is, dan dat je vage fouten hebt en te erg probeert"*.

## 2. What the player sees

1. **From the plain**: a young range on the horizon, grey cliffs and green ledges under the snow. An old range beside it is round
   and green to the top.
2. **You walk in along a river.** The valley opens. The floor is flat, a meadow 200 to 400 wide, with a slow river in it. On both
   sides stands a wall of rock, 80 to 220 high, and over its edge you see the mountain go on.
3. **Brooks come over the edge.** Every side valley ends high in the wall, and its brook drops from there to the floor. You pass one
   about every 200 blocks.
4. **After a kilometre the valley ends in a wall**, bent like a horseshoe, and the river itself comes over it: a fall of up to 140.
   Above it lies the next floor. A main valley is a stair of three to eight such floors, up to a bowl under the ridge.
5. **Some floors are lakes**, from wall to wall, with the fall at the far end dropping into the water.
6. **There is always a way.** Where a floor ends, just above a fall, the walls run out and the old slope comes down to the river. There
   you walk up without digging, or with a few blocks taken away. Straight up beside the fall you have to dig.
7. **In the hills and the old ranges** there are no such walls. There a river comes down in small falls of 6 to 24, where it steps
   off a hard layer of rock.
8. **At a canyon** the small rivers fall too: the brooks of the plateau from its rim, and those from outside out of a hole in its wall.

## 3. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| Where do valley floors and walls come from? | **One rule on the finished land**: old height in, new height out, by the height and the distance of the main river beside it (§5) | The maps, the climb and the rivers do not change, so nothing already proved about them has to be proved again. The canyons work the same way (§12.21) |
| Which rivers get such a valley? | Every river of map level 1 in a young range: one about every 2 km | Its line is there already and is handed down to the finer levels |
| How high are the walls? | 80 to 220: up to 96 of rim, and up to 144 for how deep the river has been laid | The voxels reach 1,024 up (#385). The 500 to 1,500 of #358 does not fit in that |
| What makes the big falls? | The river's drop is gathered into steps of at most 144, one every 1.0 to 1.4 km | A river in a young range falls 60 to 120 a km [M]: enough for a step a kilometre, not for a flat floor |
| What makes the falls beside them? | Nothing extra. The brook keeps its height up to the wall, and the wall is there | 5 falls a km of valley come out by themselves [C] |
| And in hills and old ranges? | A river falls 6 to 24 where it passes from a harder layer of rock onto a softer one (§6.2) | The layers are in the maps already (`map/rock.rs`) |
| Who says where a fall is? | One record, `Fall`, made in one place, handed out by the query everybody already asks for rivers (§6) | Near blocks, far terrain and water must show the same fall |
| Is there a way up? | Yes, at the lower end of every floor, by how the rule is made: there it changes nothing (§7) | 0 to 8 blocks to take away from one floor to the next and to the top [C] |
| The rock in the climb: on or off? | **On, as the first step** (§8). `LAND.md` and `ROCK_LAYERS.md` each left the switch to the other | Without it a young range is one slope: nine tenths of it lies between 27 and 45 degrees, and nothing is steeper [M] |
| Lakes? | One floor in four is a lake; the bowl at the top of a valley one in two (§5.5) | A lake is the floor dug out under the level of its own lip. No new kind of lake |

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
| Valleys with a flat floor and steep walls | floors 200 to 600 wide, walls 500 to 1,500 | **Kept.** Floors 200 to 400; walls 80 to 220, because the voxels reach no further (§5.6) |
| Side valleys that end high, with a waterfall | at 70% of the joins, 60 or higher | **Kept**, at nearly every brook that reaches a wall (§6) |
| Long lakes | one valley in seven, several km long, 80 deep | **Changed**: one floor in four, about a km long, 40 deep. Lakes of several km are `LAND.md`'s |
| Bowls with a small lake at the head of a valley | an extra bowl of 400 to 700 radius, back wall 300, 4 in 10 with a lake | **Kept without an extra feature**: the rule of §5 goes round the end of the line. Radius 300 to 400, back wall up to 220, a lake in one of two |
| Horns and sharp ridges | not a feature, what remains between bowls | **Kept as that.** A ridge is where two climbs meet, so it is a crease already. The test that a crest is under 60 wide 50 under its top is dropped: it asks for walls on both sides, and he wants a way up |
| Bare rock where it is steep, meadow where it is gentle, a tree line | rules of its own | **Dropped here**: `BIOMES.md` has all three (rock where the ground steps 3 or more, the tree line by warmth, the alpine meadow) |

## 5. The valleys: one rule

The maps do not change. The land is made as it is today, the old rivers in it, and then the rule lays the main rivers deeper and
presses the land beside them flat. Everything follows from one function of three numbers.

### 5.1 The stair of a main river

**A main river** is a line of map level 1 where the land is young. Young is a number, `youth`: the larger of range weight times age
and the weight of a plateau's ring, whose slopes are a young range's. From 0.3 a river is a main river. That is 13 to 15% of the land
[C], with a main river about every 2 km.

Such a line runs through a node of its map from the middle of one edge to the middle of the next: 2 to 3 km, with a drop of 100 to
350. **The heights at these two ends never change**, so one piece needs to know nothing of the next. Between the ends the drop is
gathered into steps:

```rust
/// How a river's drop is gathered. A pure value of its map-level-1 node (of map level 2 for a small ledge, §6.2).
pub struct Stairs {
    base: i32, // the old height at which the line leaves the node, 1/256 block
    step: u8,  // the height of one step, whole blocks
    n: u8,     // how many steps
    rim: u8,   // how high over the old river the floor reaches, blocks: 96 * youth. 0: a ledge, no valley
    kind: u8,  // Step or Ledge
}
```

`n` is the drop divided by 144, rounded up; `step` is the drop divided by `n`. Under 24 there is no stair. `level(was)` gives, for a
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

With `FLOOR_RUN` 220, `NOTCH` 10, `OPEN` 40, `KEEP` 32, `WALL` 6. With more than one main river near, the lowest answer counts. It
never returns more than `h`.

- **The floor.** Land that stood less than `rim` over the river is pressed flat. A thirty-second of its height is kept, so a meadow
  rises 2 or 3 blocks from the river to the wall, and the river falls 3 or 4 along the whole floor, a block at a time.
- **The wall.** Beyond the rim the land climbs six times as steep as it did, until it meets the old land: some 3 up for 1 along. The
  climb goes through the rock (`Stack::up_cliff`, §8): hard layers stand upright, soft ones are ledges. That is the wall he approved
  for the canyons (§12.21.2).
- **The lower end of a floor.** The old river comes down to the level, `deep` goes to 0, and the rim and the wall go with it. There
  the land is what it was, and there is the way up.
- **The upper end.** A block further up the river the level is a whole step higher: the head wall. `NOTCH` lets the lower floor reach
  some 90 further along the river than at the sides, so the wall bends round the fall like a horseshoe.
- **The head of the valley.** Where the line starts, `e` is the distance to a point, so floor and wall go round it: a bowl.
- **Side valleys** need nothing. Their land is lower than the land beside it, so the wall bends into them, and their brook arrives
  at its edge at the old height.

A main river's own level is the floor's at `over = 0`. A brook takes the same function at its own points, with `foot` in place of the
wall: it does not run down a wall, it falls (§6). Then one pass down the tree, highest node first, holds every line at or under the
level above it, so that water never climbs. That pass exists (`map/water.rs` does one). It has work at the lower end of a floor only,
and never over a longer stretch than 281 blocks [C]; a region of map level 3 has 896 around it, so two regions agree.
