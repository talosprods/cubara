# Volcanoes

**Status: the design to build from**, for #351. The owner wants open gaps filled logically, not asked (`PHASE3_ARCHITECTURE.md` §12.22.9), so nothing here
waits for an answer. A value he did not give is **PROVISIONAL**, stands in one place in the code, and is in the table of §10. He sees the result, and his word
replaces ours. This document replaces the volcano of `PHASE3` §12.4 (tried, never built) for the reasons in §3.1.

**Labels on numbers.** [M] measured for this design with a small stand-alone program, on a laptop that was busy: eight seeds, 64 cells of 64 x 64 km each, on
the engine's own maps of 23 December 2026. [R] from this repository, with the place. [S] from a source, with the link. [C] calculated from the others.
[E] estimated: nobody has measured it. One block is one metre.

## 1. What the owner said

- *"gewoon vooral een donkere berg met lava denk ik. het hoeft niet opeens te onstaan"* (§12.22.4). In the world from the start: nothing erupts.
- A steep dark cone, as on earth, and rare (§12.22.9).
- On lava that rises and falls: *"zodat je hem soms kan gebruiken om diep de aarde in te reizen, maar soms ook niet"* (§12.22.4). It was written down as liked
  and not planned. It is a wish now, and §6 plans it.
- Diamond is not tied to volcanoes: *"vulkanen komen niet vaak genoeg voor om diamanten alleen daar te plaatsen"* (§12.22.5).
- There is no bottom to the world (§12.22.9).

**The rest of #351, checked.** *Ranges:* built (§12.14); steep young and gentle old ones with passes are §12.22.3 and #569. *Plateaus:* the ranges' map and the
rock steps of #570 give them; nothing here. *Islands:* §12.22.1 and #569. The one kind this document adds is the volcano that stands in the sea.

## 2. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| How is the mountain made? | A written-down cone laid over the finished land: `max(land, cone)` (§3) | The maps stay the same to the bit, as with the canyons (§12.21) |
| Where? | At most one in a cell of 64 km, mostly at the foot of young ranges; the seed and the maps decide (§4) | 0.45 to 0.69 ms a cell [M] |
| Of what? | Two new rocks, basalt and ash, in bands along the slope (§5.1) | Dark from every distance; far kinds 14 and 15 |
| The way down? | One winding pipe with a broken ledge, a chamber now and then, no end (§5.2) | A pure function of the place; no fall longer than 256 blocks |
| The lava's level? | **A number worked out from the seed and the tick.** Not blocks, not saved, not sent (§6) | 0 bytes, 0 edits; the other ways cost caches or a million edits |
| What does lava do? | Swims like water, burns 4 points each half second, destroys dropped items (§7) | Uses the health and the swimming that exist |

## 3. The shape

### 3.1 How real ones look, and ours

| | Mayon | Fuji | Ours |
|---|---|---|---|
| Height | 2,463 m [S1] | 3,776 m [S2] | 700 to 1,500 above its foot, half of them under 1,050 [M] |
| Steepest slope | 75%, 37° [S1] | 31 to 35° near the top [S2] | 31 to 36° [C]; 32 to 34° in the pictures [M] |
| Middle and foot | foot 3% [S1] | 23° falling to under 10° [S2] | 25° halfway, 12° at 0.7 of the radius, 6° at the foot [M] |
| Crater | 250 m across [S1] | 780 m across, 240 m deep, floor 100 to 130 m [S2] | 190 to 450 across, 55 to 135 deep [C] |

S1: https://en.wikipedia.org/wiki/Mayon . S2: https://en.wikipedia.org/wiki/Mount_Fuji . A textbook gives cones of this kind 10 to 30° and up to 20 km across
([S3](https://opentextbc.ca/physicalgeologyh5p/chapter/types-of-volcanoes/)). A study of the 20 most even cones finds the lower half curved like a logarithm and the upper half straight or a parabola
([S4](https://ui.adsabs.harvard.edu/abs/2010JVGR..193..171K)). So the slope is real and only the size is cut: about half of Mayon. At full size one mountain would
be some 14 km from foot to foot and take three quarters of an hour to cross [C].

**It is laid over the land, not put into the rivers' climb.** §12.4 put a cone into the climb. That worked, but it changes the climb, the curves, the margins, the
lakes and every map near it. The canyons (§12.21) have since shown a cheaper way: leave the maps alone and change the finished ground. What we lose are rivers that
start on the flank and run on into the land; the gullies below stand in for them.

### 3.2 The function

`h0` is the land at the centre (map level 1), `Hv` the height, `R` the radius, `d` the distance to the centre, all in blocks, in `f64`, using only
`+ - * /`, `sqrt` and `floor` (rule 1). `noise` is `map::gradient::gradient_noise`; `(ux, uz)` is the direction, `(x, z) / d`.

```
fade(a, b, v) = clamp01((v - a) / (b - a))
w    = 1 + 0.10 * fade(0, 0.3 R, d) * noise(S_WARP, 1.3 ux, 1.3 uz)          // not a perfect circle
t    = d / (R * w)
p(t) = (1 - t)^2                       for t < 0.85
     = 0.0225 - 0.3 (t - 0.85)         for t < 1.3        // the same slope goes on, under the land
     = -0.1125 - 1.5 (t - 1.3)         to t = 1.5         // dives, so its edge is never seen
ribs = (noise(S_RIB, 5 ux, 5 uz) + 0.5 noise(S_RIB + 1, 11 ux, 11 uz)) * 0.028 Hv * fade(0.08, 0.28, t) * (1 - fade(0.5, 0.8, t))
cone = h0 + Hv * p(t) + ribs
```

The crater, with `rc = 0.05 R`, `depth = 0.6 rc`, `rim = h0 + 0.9025 Hv`, `floor = rim - depth`, `e = fade(0.4, 1, d / rc)`:

```
bowl  = floor + depth * (0.6 e + 0.4 e*e*(3 - 2 e))                          for d < rc:  cone = min(cone, bowl)
notch = fade(0.80, 0.92, ux * nx + uz * nz)                                  // (nx, nz): one of 16 directions from the seed
for d < 1.9 rc:  cone = min(cone, cone * (1 - notch) + max(floor + 0.5 depth - 0.12 max(d - rc, 0), floor) * notch)
```

**`ground = max(land, cone)`**, in 1/256 block. `land` is what the rivers and the canyons left. So the cone comes out of a plain with a soft foot, a hill sticks out
of the flank, and in the sea the same line gives an island with no rule of its own. On three places taken from the engine's maps the cone covered 30, 35 and
46 km² and the land stuck out of the inner 0.8 R on 0, 12 and 6% of it [M].

**How much they differ:** height by a factor of two, radius 1.9 to 4.5 km [M], outline by 10%, 30 or so gullies each their own, a notch on another side, and the
land they stand in. The notch is the way in on foot, and from that side one sees the lava.

### 3.3 Beside what is already there

| | |
|---|---|
| Rivers | None that drains 30 km² or more (§12.21's `A_SIDE`) comes in from outside: such a place is refused. A smaller brook ends at the foot. A column the cone raises holds no river water, by the canyons' rule (`lifted_at`) |
| Lakes, basins | A closed basin under the cone refuses the place: the canyons' own test of map level 1 (`canyon::basin_free`, its half for basins; the sea has the row below). A lake refuses nothing: the cone wins, and a lake whose pan comes within 1.3 R of the middle holds no water and is a flat dry pan (`LAND.md` §5.5) |
| Canyons | A place whose 1.3 R touches a canyon's box is refused. The canyons are asked for also while they are off in the game, so a volcano does not move the day they go on |
| Sea | Allowed, if the crater's floor comes 200 or more above it. Raised columns above sea level hold no water, below it they do |
| Caves | None in the cone's own rock and none in the neck: the cracks refuse all rock above the old land and the neck (`CAVES.md` §4.9). The pipe itself is a piece of the caves' one rule for a hollow (§5.2) |
| The far view's hole (#385) | Needs less than 1,024 up within 1,152 blocks. The steepest cone rises about 770, with ribs 810 [C]. The property test is run on volcanoes as well |

## 4. The place

### 4.1 The rule

The world has no plates, but it has ranges, and those are ribbons. On earth volcanoes stand in lines beside the mountains, 30 to 40 km apart in south-west Japan
([S5](https://pmc.ncbi.nlm.nih.gov/articles/PMC7490715/)). So a place **at the foot of a young range** scores best, and lines come by themselves.

Cells of 64 km, those of the canyons (`canyon::CELL`). For a cell: with chance `VOLCANO_CHANCE` **0.5** PROVISIONAL there is one, else stop. Then:

1. `Hv = 700 + 800 * lo01(hash)`, `R = Hv / (0.33 + 0.05 * hi01(hash))`.
2. The candidates are the nodes of map level 1 (one per 2,048 blocks) at least four from the cell's edge. So a volcano lies whole in its cell (at most 7,500 blocks
   from the centre to the end of the function against 8,192 [C]), a column asks one cell.
3. Score: `lo01(hash of the node) + 1.5 * foot * (0.3 + 0.7 * age)`, with `foot = min(m / 0.15, 1) * (1 - fade(0.35, 0.70, m))`, `m` and `age` from
   `RangeSteepness::range_and_age`.
4. In order of score, the first that passes: `h0 + 0.85 Hv >= 200`; from 1.3 R to 2 R the cone is under the land; no closed basin inside (`canyon::basin_free`'s test
   for basins, §3.3; a lake does not refuse); the upper half stands free of the land; the rows on rivers and canyons of §3.3. None passes: no volcano.

**The start of the world never lies on one.** A world starts on the nearest gentle temperate land round the origin, which may lie tens of kilometres out, not at the origin itself. That one
search (`SEASONS.md` §11.1) refuses every column within 1.3 R of a cone's middle, so nobody wakes on bare basalt or beside a stream of lava.

### 4.2 What that gives

| | |
|---|---|
| Cells with half land or more that have a good place | 262 of 265 [M] |
| Of the places on land, those in or beside a range | 67% [M] |
| **Volcanoes per 64 x 64 km cell of land**, at chance 0.5 | **0.57** (canyons: about 1.3 [R] §12.21) |
| In cells that are mostly sea | 0.25 a cell: volcanic islands [M] |
| Nearest one to the origin, round which the start is searched | half of the worlds within 28 km, nine in ten within 56 km; one in ten within 18 km [M]. **An hour and a half on foot** [C] |
| Nearest a foot can come to the origin | 10 km in these eight worlds [M]; 4 km by the rule [C]. The start itself may lie at a foot, never within 1.3 R of a middle (§4.1) |
| Cost of deciding a cell | 0.45 to 0.69 ms on one thread, once map level 1 is there [M]; about 20 ms where the canyons of the cell still have to be decided [M], as today |

He called them rare, and an hour and a half is rare on foot. But the far terrain reaches 262 km ([R] `FAR_VIEW_RADIUS`), so a player *sees* one long before he gets
there. #569 changes where the sea lies: PR 1 counts this table again.

### 4.3 The record

`Volcano { id: u64, centre, h0, hv, r, notch: u8, lattice }`. `id` is the hash of the seed and the cell. The cone is kept in 1/256 block **on a lattice of 16
blocks** and mixed in integers, as `Canyon::lift_at` does [R], so a column costs one lookup and no noise (the canyons' costs 2.3 ns [R] §12.21). Within `2 rc` of the
centre the function itself is asked, or the rim would be blunt. For the middle size that is 370,000 numbers, 1.5 MB [C], 25 to 60 ms to make on a worker [E].
Kept: 256 cells' decisions and 4 lattices.

## 5. The rock and the way down

### 5.1 Rock

| Block | Colour (sRGB) | Where |
|---|---|---|
| `cubara:basalt` | (44, 42, 48) | Most of the cone, and the neck round the pipe |
| `cubara:ash` | (100, 60, 56), a dark red-brown | Bands along the slope |
| `cubara:lava` | (255, 120, 24), glows | Streams on the flank only (§5.3) |

Basalt and ash are stone in all else: hardness 135, a pick of tier 1, each drops itself. Basalt differs from the rock that holds coal in #570 (72, 70, 76) by 13 in Lab,
basalt from ash by 24, ash from the reddest rock colour by 20 or 15 [C]; about 2 is the least one can see [E]. So nobody will take the one for the other, and nobody
looks for coal in a volcano: **no ore in the cone's rock**. It is new rock on top of the old layers.
The three blocks, their files and their colours are this design's. `BIOMES.md` §7.2 reads them and makes none.

**How it joins the layers of #570.** Above the old land (`land < y <= cone`) the block is the cone's: bands parallel to the flank,
`band = floor((cone(x, z) - y + 12 noise(S_BAND, x / 96, z / 96)) / 10)`, ash where the hash of the band's number is under 0.3, else basalt. Below the old land #570's rocks and
ores go on as if there were no volcano, cut only by the neck. The question is asked in one place, in front of `WorldGen::stone_at` (#570).

**What the surface wears** (`Cover`): `Bare` for `t < 0.55`; to 0.70 `Bare` or `Land` in patches of 32 blocks, turning over evenly; beyond that the land's own cover,
so grass and trees climb the foot. `BIOMES.md` §7.2 rule 4 reads this `Cover::Bare`: a bare column is bare basalt in every climate, so the cone is dark in a jungle as
on a cold coast, and where the cover is the land's the biome's ground lies on the basalt. Snow lies on it by the height, as anywhere.

**From afar.** `FarFace` has 4 bits for its kind: 0 ground, 1 water, 2 to 12 the rocks of #570, 13 lava. **Basalt takes 14, ash 15** (`PHASE3_ARCHITECTURE.md` §12.27.2). A bare cone is
dark to the edge of the far terrain. A quad takes the kind at its middle; where it is wider than 40 blocks the bands would flicker, so there it is always basalt.

### 5.2 The pipe

`D = floor - y` is the depth under the crater's floor. All choices come from hashes of the volcano's `id` and a whole number, never from a sum over the depth. So a cell at
-20,000 costs as much as one at the top, and **there is no bottom**.

- **The axis.** Every 128 blocks a knot, 26 blocks out from the centre line in one of 16 directions:
  `side(k) = (hash(id, S0) % 16 + k / 4 + 8 (k % 2) + hash(id, S1, k) % 3 - 1) % 16`; knot 0 is the centre. Between knots `t*t*(3 - 2t)`. Two knots after each other are at least
  112° and so 43 blocks apart [C]. That is more than two radii, so **no column of the pipe is open past two knots: a straight fall is under 256 blocks** [C]; 162 to 194 in
  four pipes [M]. A chamber can add its own height, 312 in all [C], but only far below the crater. `PIT_FLOOR_SEARCH` is 256 [R], so the far view always finds a floor.
- **The radius:** 12 to 17, a hash every 64 blocks, eased.
- **The ledge** winds down the wall: 3 wide, one turn in 48 blocks. The turn is found without trigonometry (`a = dz / (|dx| + |dz|)`, one quarter each). Each eighth of a turn
  is missing with chance 0.05. With no block placed a player got 133 to 311 deep in four pipes of 1,900 [M]: **he must bring blocks to bridge about one gap every
  two and a half turns** [C].
- **Chambers.** From 40 under the foot down, one per 384 blocks: an ellipsoid 30 to 54 in radius and 16 to 28 in half height, beside the pipe and open to it. The ledge breaks off
  there and goes on below.
- **Side tubes.** Two from each chamber: radius 3 to 5, five pieces of 64 blocks, never steeper than 1 in 4. They end blind, in the neck's basalt: no crack comes within 6
  blocks of a tube, so a tube joins no gallery. Who digs on from its end may find one. Tubes were not in the prototype.
- **The neck.** All rock within 10 blocks of the pipe, and 6 of a chamber or tube, is basalt, and in it no cave and no water. So sea, river and cave water never meet the
  lava in the pipe. The cracks of the caves refuse the neck, and with it all rock above the old land (`land < y`): their shape answers rock there (`CAVES.md` §4.9).
- **One rule for a hollow.** The pipe, its chambers and its tubes are a piece of the caves' one rule (`hollow`, `CAVES.md` §4.9), beside the cracks' own pieces: its shape
  answers air, and the pipe is `open`, a piece with no roof over it. So `pit_floor_over` walks down it, and the crater is open to the sky for `Column::top`, for the light's
  tops and for every coarse level, as a sinkhole is. Whichever of the two designs lands first asks the pipe in front of its own cave rule; the second moves it into `hollow`.

The generator says **air** in all of this. A chunk whose box lies more than 500 blocks from the axis asks nothing. A pipe with its chambers, 1,900 deep, is 1.34 to 1.50 million
cells, a layer of it 650 in the middle case and up to 8,700 through a chamber [M].

### 5.3 Streams

One to three streams run from a vent at `t = 0.12` to 0.25 down a gully to `t = 0.35` to 0.60, 6 to 12 wide, narrowing. They are blocks: `cubara:lava` for the top two of the
surface. They never change. Without them a volcano with its lava low would be a dark mountain and no more, and he asked for one with lava. From about 1.5 km the far quads are
wider than a stream and it is gone [C]; the plume of §8 takes over.

**A stream ends above water.** No lava block lies in a column that holds water, nor in one with water beside it (four ways) at the height of its lava or above: the
stream stops one column short. On the lowest cone that may stand in the sea the water line lies at `t = 0.15` to 0.23 [C], so there the streams end above the shore, and
one that would start under water is not there at all. Lava and water do not touch in the made land.

## 6. The lava's level

### 6.1 Four ways

| | How | Network and save | Work while it moves | What is wrong with it |
|---|---|---|---|---|
| **A. The level is a function of the tick; a sheet is drawn at that height** | `lava_level(volcano, tick)`. The generator says air. Who asks "is this lava?" compares `y` with the level | **0 and 0** | One small mask a block step; light (§6.5) | Two questions, "which block" and "is it lava", instead of one |
| B. The generator's blocks follow the tick | `block_at(x, y, z, tick)`, chunks made again | 0 and 0 | 16 chunks meshed again a block step in the middle case, up to 62 [M] | The land stops being a pure function of the place. Every cache of generated chunks, pit floors, coarse nodes and far patches, and `LIGHT.md`'s `FactsCache`, rests on that |
| C. The server changes the blocks | Edits | 650 to 8,700 edits a second at one block a second, 15 bytes each: 10 to 130 kB a second for each player [C]; over a million edits in the save | As B | It fills the save with lava, and a player's digging with it |
| D. Real fluid (#345) | Flow rules | As C, or more | Up to 4,096 cells a tick ([R] #345), for minutes | Runs out into every tunnel, stops when nobody is near, so the level depends on who was there |

**A.** It keeps rule 1 without trying: the same tick gives the same level on every machine. It is the only one that costs nothing when nobody is near, since a level that
nobody asks for is not worked out.

### 6.2 The rule

```rust
// crates/world/src/worldgen/volcano/level.rs, integers only
pub const PERIOD: u64 = 540_000;     // 150 minutes: three days of 50 minutes
pub const LOW_TICKS: u64 = 108_000;  // 30 minutes at the lowest
pub const FAST: u64 = 60;            // ticks for a block: 1 block a second
pub const SLOW: u64 = 240;           // near both ends: 1 block in 4 seconds
pub const CREEP: u64 = 64;           // how many blocks at each end go slowly
/// The top of the lava in 1/256 block. `tick` is the world's (`Sim::tick`).
pub fn lava_level(v: &Volcano, tick: u64) -> i32;
```

With `s = (tick + hash(id, S_PHASE) % PERIOD)`, `cycle = s / PERIOD` and `s % PERIOD` the place in the cycle:

1. **High**: `floor + 0.3 depth`. A lake in the crater, below the notch, so it never runs over.
2. **Falling** to `low`: 64 blocks slowly, then a block a second, the last 64 slowly.
3. **Low** for 30 minutes. `low = max(h0, sea) - 300 - hash(id, S_LOW, cycle) % 901`: another depth each time.
4. **Rising**, the same way round. What is left of the cycle is spent high.

Both ends of a cycle are high, so the level never jumps. It uses the world's tick, not the calendar: `/time set` does not move lava past somebody. Each volcano has its own
phase. Nothing is saved: after a restart the tick says where it stands.

| Over 419 places [M] | least | middle | most |
|---|---|---|---|
| Way from high to low, in blocks | 545 | 1,537 | 2,443 |
| Crater floor dry, minutes of 150 | 53 | 86 | 115 |
| **The way open to under the foot, minutes of 150** | **45** | **61** | **75** |

Real lava lakes do this, slower: at Halemaʻumaʻu the lake fell some 110 m in a few days in 1923 and came back within months
([S6](https://www.usgs.gov/observatories/hvo/news/volcano-watch-halemaumau-lava-lake-spectacularly-disappears-1923)). We take the shape of it and not the speed.

### 6.3 What the player sees and does

- **From afar** the plume tells it (§8): thick means the lava is high, a thin thread means the way is open.
- **Down** along the ledge is about 3 blocks of depth a second, so 9 minutes for the middle way, plus the gaps [C]. He can follow the lava down as it sinks.
- **He sees it coming.** It rises the first 64 blocks at a quarter speed: over four minutes in which the light from below gets nearer. Then a block a second. Climbing the ledge
  is 2 to 3 blocks a second [E], so who starts in time wins, and who has to bridge gaps has to hurry.
- **Still below when it comes?** Into a side tube, or dig sideways and wait. **Lava fills the pipe, the chambers and the crater. It does not enter tubes or anything a player dug.** It
  stands at the mouth as a glowing wall. He then waits for the next low (at most 105 minutes [C]) or digs up through rock. Else he burns, wakes at his spawn, and has his
  things ([R] `player.rs`: death keeps the inventory). No message and no rescue.
- **Leaving the game in the pipe** and coming back when the lava is high burns him. That is the rule, and it is hard; §11.

### 6.4 What a cell is

**A cell is lava if the generator has the pipe, a chamber or the crater there, its block is air, and its middle is under the level.** Plus `cubara:lava` itself. From that follows:

- A block a player placed in the pipe stays. Lava goes round and over it; it is dry again after. Take it away, and the lava is back in that place.
- A tunnel he dug is not the generator's air, so it stays dry, also below the level. A base beside the pipe is safe.
- A room built *in* the pipe, walls and all, does fill: its inside is still the generator's air. A platform does not hold the lava down. Both have one simple cause, and the
  first time he will see it happen from the ledge.
- Nothing is ever written, so nothing can be lost.

### 6.5 Drawing it, and what it costs

- **The sheet.** One flat surface at the level, a pipeline of its own, opaque, drawn after the ground with the depth test on. Its height is a uniform, eased between ticks, so it
  slides. Its outline is the mask of cells of that layer, in rectangles: 31 in the middle case and 106 at most [M]. The mask is worked out again when the level passes a whole
  block: up to 17,000 cell tests, 0.03 to 0.3 ms on a worker [E].
- **The walls** at tubes and tunnels: a level-0 chunk that holds cells of the pipe lists the faces between those and dry air, once, with its mesh job. The shader pulls their tops
  down to the level. So nothing is remeshed for them either.
- **Eye in lava:** the picture goes orange and opaque, with the code of the water's haze.

| Cost | |
|---|---|
| A tick, a player near a volcano | One level and one record lookup, tens of nanoseconds [E]; then an integer comparison a cell he touches, and the pipe's function for those under the level |
| A tick, nobody within a cell of 64 km with a volcano | Nothing but the lookup of the cell |
| Network, save, the world's hash | **0 bytes; unchanged.** The server already sends its tick ([R] `ServerMessage::Tick`) |
| Chunks remeshed for the lava | None before `LIGHT.md`'s step 15 |
| Light, from step 15 | The lava's top emits. 16 chunks solved again a block step in the middle case, 62 at most [M], at 1.0 to 1.3 ms ([R] `LIGHT.md` §5): **16 to 21 ms of a worker a second, 81 at worst** [C]; in the crater, wide but four times slower, about 90 [C]. Only while it moves with a player within level 0 |
| The lever | Move the light in steps of 4 blocks: a quarter of that |

**One thing has to change in the client.** The prediction runs its own `Sim`, whose tick only counts steps, and `game.rs:1194` throws the server's tick away. The lava needs the
server's. `LIGHT.md` step 1 keeps it as well; whichever PR is first does it.

## 7. What lava does

| To | What | With what exists |
|---|---|---|
| A player's movement | As in water: he sinks slowly, holding jump lifts him, a fall is broken | `physics::step` asks `is_water`; it gets "water or lava" |
| **His health** | **4 points of 20 as soon as he touches it and every 30 ticks after**: five hits, dead in 2.0 seconds [C]. He can swim 4 blocks in that time | `take_damage`, whenever `ticks_since_damage >= 30`. No new state in the player or the save |
| Breath | Nothing: he is dead before it counts | |
| Creative, spectator | Unharmed | The rule in `take_damage` |
| Dropped items | Gone on touch. This also ends the fall of what is dropped in the pipe | `Entities::tick` gets `is_lava` |
| Blocks | Nothing. No fire, no melting | |
| Water | They never meet in the made land: the neck keeps water from the pipe (§5.2) and a stream ends above water (§5.3). To water a player pours, lava is rock: the flow rule's `Solid` asks `holds` (`WATER_FLOW.md` §4.1). It runs over a stream and stands on the lava in the pipe; a water block the rising lava reaches is not asked while the lava holds its cell, and is water again when the level has gone by | `holds`, asked by the code of a cell |

No burning after he is out, no armour, no bucket of lava, no lava as fuel. Each is a mechanic of its own and none was asked for.

## 8. Light

| Step of `LIGHT.md` | Before it | After it |
|---|---|---|
| None | The sheet, the walls and the streams are drawn at full brightness, whatever the hour. That is already a volcano by night | |
| 1, the hour | | The cone goes dark at night, the lava does not |
| 9 and 15, lamps and lava | | `cubara:lava` emits 15. The sheet's cells go to the light jobs as lamps of 15, with the level in the job's key. Light goes 14 blocks: up the pipe's wall, not up the cone |
| 7, dark caves | The pipe is as light as any cave today | Going down is going into the dark, and red light from below means lava |

**The plume.** One soft upright quad per volcano in sight, four at most, nearest first, 300 to 600 blocks above the rim, fading in from 1.5 km and gone at 60 km. By day grey steam, at
night lit from below in orange. Its strength is 0.15 with the lava at its lowest and 1 when high. It is the only thing one can see of the lava from afar, and it
is a sign and not decoration: it says whether going there makes sense. Cost: four quads [C]. It comes from the seed and the tick, like the level.

## 9. Building it

One switch, `Maps::with_volcanoes`, off in the game until PR 7, as the canyons are. New code in `crates/world/src/worldgen/volcano/`.

**PR 1. The cone.** *Buildable from §3 and §4 alone. Sees: nothing in the game; a picture in the PR.*
- `volcano/mod.rs`: `Volcano`, the constants, `plan(maps, canyons, ci, cj) -> Option<Volcano>` (§4.1). `volcano/cone.rs`: §3.2, the lattice, `cone_at(x, z) -> i32` (`i32::MIN` outside),
  `max_in(min, max)`. Salts `S_*`: any constants, each used once.
- `map/maps.rs`: a `Store` like the canyons'; `Maps::with_volcanoes(seed)`; `prepare` and `ready` make and ask for it. `surface_bound` and `surface_bound_known`: the upper
  bound is the maximum of the maps' and `max_in`, the lower one stays.
- `worldgen/mod.rs`: `WorldGen::with_canyons` ends with `max(g, cone_at)`. `ground_at`, `lifted_at`, tiles and far quads all go through it, so it is one line in one place.
- `examples/volcano_map.rs`: counts §4.2's table again and draws a cone from above and in section.

| Test | The mistake it catches |
|---|---|
| `outside_a_volcano_the_land_is_the_same_to_the_bit` | the cone, or its cache, leaks into the maps |
| `a_volcano_never_lowers_the_land` | `min` for `max`, or the crater dug into the land |
| `the_cone_is_under_the_land_at_its_edge` (200 volcanoes, the whole ring) | a cliff in a circle at 1.5 R |
| `every_volcano_lies_whole_in_its_cell` | cut off along a cell's border |
| `no_big_river_and_no_basin_lies_under_a_cone`, `a_lake_under_a_cone_is_a_dry_pan` (no water in any column of a lake whose pan comes within 1.3 R) | a river that ends against a mountain, a lake on a slope |
| `surface_bound_holds`, with volcanoes | the top left out of the far view |
| `tile_column_and_far_quad_give_one_cone` | a jump where the levels meet |
| `the_same_volcano_whatever_is_asked_first` | an order that slips into the plan |
| #385's `no_ground_within_the_voxels_reach_is_out_of_their_box`, with volcanoes | the peak cut off near by |

Goldens: none. Measured: a cell's plan, a lattice, a level-0 column on and off a cone, and a node's job against §12.21's budget of 1.25 times.

**PR 2. Rock and cover.** `assets/blocks/{basalt,ash}.ron` with items and textures, `TerrainBlocks`, the question before `stone_at`, `Cover`, far kinds 14 and 15 in `far.rs` and `far.wgsl`.
After #570's block colours are in. Tests: `the_cone_is_dark_near_and_far` (one colour at every level; catches a far cone in the land's green), `old_layers_go_on_under_a_cone` (block for
block equal below the old land; catches bands that run too deep), `no_ore_in_the_cone`. Goldens: one new, a cone from 6 km. Measured: faces a node on a flank.

**PR 3. The pipe.** `volcano/pipe.rs`: `open(x, y, z) -> bool`, `neck(..)`; a piece of `hollow` (`CAVES.md` §4.9), or in front of `cave_at` in `level0` until the caves' step 5 is in. Tests:
`a_crater_is_open_to_the_sky` (`Column::top` of every column of the pipe's mouth is the floor the sky sees, from a column, from `row_is_cave` and in a far quad, with the cracks off
and on; catches a pit walk that asks the cracks alone), `no_gallery_enters_the_neck` (no cave block of the cracks within 10 blocks of the pipe, 6 of a chamber or a tube, or above the
old land under a cone; 100 pipes), `no_fall_is_longer_than_312`, and 256 from the crater (100 pipes, 4,000 deep; catches knots on one side),
`the_pipe_is_one_open_way` (flood fill from the crater to -3,000; catches knots too far apart or a neck across it), `chunks_agree_on_the_pipe_in_any_order`, also at -20,000 (catches a sum
over the depth), `no_water_and_no_cave_touches_the_neck` (in the sea too), `the_ledge_is_there_and_has_gaps`. Goldens: one new, down the pipe. Measured: a chunk with pipe, and one 600 blocks away.

**PR 4. The level and the harm.** `volcano/level.rs`; `World::lava_near(pos, tick)`, which gives the level once a tick and then `holds(cell)`; `sim/{lib,physics,player,entity}.rs`; the server's
tick into the prediction (`game.rs`, `predict.rs`).

| Test | The mistake it catches |
|---|---|
| `the_level_never_moves_more_than_a_block_in_60_ticks`, over 5 cycles, across their borders | a jump when the depth changes |
| `the_way_is_open_at_least_45_minutes` for every size and depth | a cycle that has no room for its own way |
| `a_block_in_the_pipe_survives_a_cycle`, and air dug beside it stays dry | lava that is written instead of asked |
| `a_cycle_sends_and_saves_nothing` (messages, edits, hash) | a way back to edits |
| `client_and_server_burn_on_the_same_tick`, joining at tick 1,000,000 | the prediction's own tick |
| `lava_kills_in_two_seconds`, not in creative; an item in it is gone | damage every tick, or never |
| `loading_gives_the_level_that_was_there` | a phase kept in memory |

Measured: `Sim::tick` with a player in the pipe and one far away.

**PR 5. The lava you see.** `render/src/lava.rs`, `shaders/lava.wgsl`, the mask and the faces of §6.5, `cubara:lava` and the streams, far kind 13. Until this is in, PR 4 would be invisible death, so
both stay behind the switch. Tests: `no_lava_touches_water` (every lava block of the streams of 200 cones, 50 of them in the sea: no water in its column or beside it; catches a stream that runs on under the sea),
`the_sheet_is_drawn_where_the_sim_burns` (mask against `holds`, 500 layers), `lava_stands_as_a_wall_at_a_tunnel`, `no_pipeline_is_made_after_start`.
Goldens: three new (the crater high, the pipe low, a stream). Measured: frame time beside the crater.

**PR 6. Light and plume.** With or after `LIGHT.md` step 15. `render/src/plume.rs`, the lava's cells in the light jobs. Tests: `lava_glows_at_every_level` (there already in `LIGHT.md`),
`the_light_moves_with_the_level` (catches a job's key without the level), `the_plume_follows_the_level`. Goldens: one at night. Measured: a worker's time while it rises, against §6.5.

**PR 7. On in the game.** The next `WORLDGEN_VERSION`; every golden whose land holds a volcano, each named and explained. The start's search refuses the cones (§4.1):
`no_start_lies_on_a_cone`, 1,000 seeds, beside `every_spawn_is_temperate_on_1000_seeds`. Measured: the gate, `BENCHMARKS.md`, and a flight past a volcano. Then
play it: walk to one, go down, and wait for the lava.

After PR 2 there are dark mountains, and one can stop there. PR 3 to 5 belong together. 6 can wait for the light.

## 10. Choices filled in

All PROVISIONAL. Only what a player notices.

| Question | We build | Could also be | Where |
|---|---|---|---|
| How high | 700 to 1,500 blocks above the foot | Twice that, as on earth: an hour to climb. Or 300 to 600, a hill with lava | `HEIGHT` in `volcano/mod.rs` |
| How steep | 31 to 36° at the top, soft at the foot | Steeper, only climbed with blocks | `SLOPE` |
| How rare | One per two cells of 64 km of land; the nearest some 28 km from the start | One in every cell (22 km), or one per three (43 km) [M] | `VOLCANO_CHANCE` 0.5 |
| Where | Mostly beside young ranges, sometimes alone, sometimes an island | Anywhere alike; or only in lines | the score in `plan` |
| How often the way opens | Every 150 minutes, three days; about an hour open | Each day, 15 minutes open: a race. Or each ten days: an event | `PERIOD`, `LOW_TICKS` |
| How fast it rises | A block a second, the first and last 64 at a quarter | 3 a second: nobody climbs away from it | `FAST`, `SLOW`, `CREEP` |
| How deep it opens | 300 to 1,200 under the foot, another depth each time | Always the same | the `low` line in `level.rs` |
| Is it lava below that | Always, so there is an end to each trip and not to the world | Now and then an empty pipe, with no end | the same line |
| The way down | A ledge with gaps: bring blocks | A whole ledge, a walk; or none, only for who builds | `GAP` 0.05 in `pipe.rs` |
| How deadly | Dead in 2 seconds, things kept | Slower and burning on after; or things lost in lava | `LAVA_DAMAGE`, `LAVA_EVERY` in `player.rs` |
| What it does to a base | Nothing beside the pipe; a room in the pipe fills | It runs into every tunnel | `holds` |
| The sign from afar | The plume's strength | None: go and look | `plume.rs` |

## 11. Left out, and where this is weakest

**Left out:** eruptions, new land, falling ash, earthquakes; lava that flows; obsidian, fire, buckets; hot springs; low wide shield volcanoes and calderas with a lake; rivers that start on
the cone (§3.1); an ore only volcanoes have (he said no); monsters; sound (the engine has none).

**Weakest, worst first:**
1. **The rhythm has never been played.** 150 minutes is long for who arrives at the wrong moment, and the plume only helps who understands it. The numbers are cheap to change, the feeling is not computed.
2. **Two questions for one cell.** Whatever is built later (placing, a map, monsters) must ask `holds` too, or lava is air to it. The flow rule's `Solid` asks it (§7). Not designed:
   what asks a player's water again when the level passes it, since the flow rule asks a cell only after an edit beside it. The test in PR 5 guards picture and simulation,
   nothing guards the next feature.
3. **Lava that stands as a wall** before a tunnel, and a room that fills through its walls, are not how lava behaves. It is the price of nothing being saved.
4. **Logging in inside the lava** kills. The mildest repair, if it turns out to matter: wake at the spawn.
5. **From 1.5 km to the crater's edge** coarse quads blunt the rim and can hide the lake; caves are drawn 24 deep only at coarse levels ([R] `DISTANT_CAVE_DEPTH`), so the pipe is a dark dent until one is near.
6. **The light's cost on the M3** is worked out from another machine's numbers.
7. **The land's shape is about to change** (#569, #570). The rule stays, the counts of §4.2 will not.
8. **The look of the cone** has been seen as shaded relief from above and in section only, not in the engine.
