# The seasons and the growth of trees

**Status: the design to build from**, for blocks 3.8, 3.9 and 3.10 of `ROADMAP.md` (#369 to #375). Nothing in it waits for an answer.
A value the owner did not give is marked **PROVISIONAL**, stands in one place in the code, and is in the table of §15. He sees the result,
and his word replaces ours.

It stands on two things that are there or on their way: the climate of `PHASE3_ARCHITECTURE.md` §12.16, and `LIGHT.md`, whose step 2 is the
calendar (#367) and whose step 4 frees bits in the vertex. §14.3 lists what it changes in the issues, and why.

**Labels on numbers.** [R] from this repository, with the place. [C] calculated, from numbers of the repository or with a small sum over the
climate's own tables and noise (16,000 random places; its shares of polar and tropical land come out within a point of the ones §12.16
measured). [E] estimated: nobody has measured it. "The M3" is the Apple M3 laptop, the machine with the least room.
A **day** is a day of the game: 50 minutes. A season is 4 days, a year 16, or 13 hours and 20 minutes of play.

## 1. What the owner said

- *"seizoenen en dus biomes die met de seizoenen mee wisselen"*, and height as climate: *"uitgestrekte hoogvlaktes met bergmeren enzo, wellicht
  zelfs boven een bomengrens"* (`PROPOSAL_CLIMATE.md` §0).
- *"variatie in de seizoenen … hoeveel sneeuw er komt en hoe ver in de winter … 1 x in de 10-20 jaar sneeuw in de woestijn"* (the same).
- *"geen kou en warmte effecten. dat lijkt me voor de speler niet nodig, maar effect op de omgeving kan wel leuk zijn"* (the same).
- The world is *"een overdreven karikatuur versie van de huidige wereld biomes"*: a winter has to look like one.
- Height and climate together: *"dan heb je ook een wisselende ijshoogte denk ik"* (`PHASE3_ARCHITECTURE.md` §12.22.2). That is the snow line.
- Trees and saplings the way of the classic voxel game: *"vraag 2 ja"* (#374).
- *"een gamerule setting, waarbij je dit soort shit kan bijhouden en aanpassen per wereld"*.
- How a change may look: *"ik wil het liefst zo weinig mogelijk zien van de overgangen"*, and *"het is heel hinderlijk als terrein lijkt te
  flikkeren"*. He said it of the levels of detail. It holds for a season just as well: nothing may pop, nothing may twinkle.
- Everything open: *"alle gaten die nog open zijn lijken me logisch te vullen"* (2026-12-23). So §15.

## 2. What the player sees

### 2.1 One year in one valley

The middle one of all places where a world may start: 12.7 °C over the year at sea level, 13 °C warmer at midsummer and 13 °C colder at
midwinter [C from §12.16].

| When | What he sees |
|---|---|
| Spring, day 1 | The last snow melts from the valley. The white edge climbs the mountains: 750 blocks up on day 2, 1,500 on day 3 |
| Spring, day 1 to 2 | Bare trees get their leaves back, one tree a little before the next. On day 3 the wood is green |
| Summer | Green everywhere. Only the very highest tops, above some 3,000 blocks, stay white |
| Autumn, day 2 | The leaves turn, each tree its own colour: yellow, orange, red, brown |
| Autumn, day 3 to 4 | The leaves fall. Grass turns to straw. The tops of the mountains are white, and the white comes down: 1,500 blocks at mid-autumn, 400 on the last day |
| Winter, day 1 | Snow in the valley, on the grass, the roofs and the bare branches. It fills in over about a quarter of an hour, spot by spot |
| Winter, day 2 to 3 | The lakes close. For about a day the ice carries him; 300 blocks higher it carries for three days, at 700 blocks for four and a half |
| Winter, day 4 | It thaws. Open water between the ice is the sign to get off |

All of it is the same from his feet to the horizon: the snow line on the range 40 km away is where the snow line of the slope he stands on says it is.

### 2.2 Every climate

Days of the 16 in a year, in an ordinary winter [C].

| Place | Midwinter, midsummer | Snow | Bare trees | Water that carries | What stands out |
|---|---|---|---|---|---|
| Temperate valley (§2.1) | 0, 26 °C | 3.7 | 5.5 | 1.1 | Four clear seasons |
| Temperate, 700 blocks higher | -5, 21 | 5.9 | 7.3 | 4.5 | Winter comes a day earlier and stays a day longer |
| Mild coast | 4, 21 | 0 | 4.1 | 0 | Three days of autumn colour, no snow in most years |
| Dry grassland, far inland | -8, 28 | 6.0 | 7.1 | 5.1 | The hardest swing: hot summer, white winter |
| Cold forest of conifers | -12, 16 | 8.5 | (green all year) | 7.4 | Half the year white; for 5 days the sea carries too |
| Polar land | -26, 2 | 16 | (no trees) | 13.4 | Always white. Nearer the edge of the cold land the snow goes for a few days at midsummer |
| Cool desert | -2, 36 | 0 | | 2.5 | Too dry for snow. Once in some ten years it lies there white (§6) |
| Hot desert | 17, 35 | 0 | | 0 | Never any snow |
| Savanna | 19, 31 | 0 | 0 | 0 | No winter: green in the wet half, yellow for 4 days in the dry one |
| Rain forest | 20, 30 | 0 | 0 | 0 | Always green. Its seasons are not seen |

Of all land, 54% is white at midwinter; of the places where a world may start, 62%, and in 21% of those the trees keep their leaves [C].

### 2.3 What he notices in play

1. **A frozen river is a road, and no longer a border.** In winter he walks over rivers and lakes, in the cold land over the sea to an island.
2. **He can hack a hole in the ice**, and he can build on it.
3. **Trees grow from spring to autumn, not in winter.** A sapling planted in spring is a tree two to three days later. One planted at the end
   of autumn waits for spring.
4. **He sees how high he is**: the snow line is a line of height that everybody can read.
5. **Light keeps snow away.** Round a torch the ground stays clear, as in the classic game.
6. **Digging is not hidden from him.** A floor he dug stays bare, so he sees the rock. Under the ground there is no season at all.
7. **He is never cold.** No damage, no slower walking, no clothes. The owner was clear on that.

## 3. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| What is a season? | A temperature: the climate of the place, less for height, plus the time of the year. Everything seen follows from it (§4) | The snow line then follows height by itself, near and far, in every climate |
| Derived or stored? | Derived. No snow block, no ice block, nothing saved. Stored are only what a player did: a hole in the ice, a sapling, a leaf that is about to fall (§4.6) | A view of 262 km holds 216,000,000,000 columns [C]. Nobody can store snow for those, and near and far must be the same |
| How does the world change? | **The vertex stage works the season out, each frame, from one small map of the climate and one date.** No mesh, no far tile and no block is ever made again for it (§5) | Meshing everything again costs as much as loading the world, 8 to 15 seconds of the whole machine [R], and shows as patches jumping to white |
| How does nothing pop? | One picture turns into the next texel by texel, each texel fading in for half a minute, a whole change taking 8 to 15 minutes (§5.4) | A change at each 64th of a year, as #370 has it, turns a band of 196 blocks of height white in one frame [C] |
| What does it cost on the days in between? | Nothing. Where nothing is changing within reach, no map is read (§5.4) | About 40% of the year round the start [C] |
| Years that differ? | One number a winter and a region: how strong this winter is. It is colder and wetter, or milder (§6) | One number gives both of the owner's wishes: how much snow, and snow in the desert once in some twelve years [C] |
| Ice? | The water that is there, solid while the place is cold enough, and drawn closed a little later than it carries (§4.5) | What looks closed, carries. Always |
| Growth? | One moment, worked out when the sapling is planted, in a list of the world that does not care where anybody is (§8) | No chunk has to be loaded, nothing has to be caught up |

## 4. The rules

All of it is in `crates/world/src/worldgen/season.rs`: integers, no state, one table of constants `SEASONS`. The simulation asks it (ice,
growth); the shader has the same formula in floats, only for looks (§5.4), and a test holds the two together.

### 4.1 The date

```rust
/// What the seasons need of the date. A pure function of the calendar (#367): tick + time_offset, and the rules.
pub struct SeasonNow {
    pub cos: i32,       // the time of the year: 65,536 at midsummer, -65,536 at midwinter (`Angle::cos`, integer, a new value every tick)
    pub cooling: bool,  // from midsummer to midwinter
    pub winter: i32,    // which winter: counts up at midsummer, when a winter's number has no weight (§6)
}
```

Midsummer is the middle of summer, step 24 of the 64 of #367; midwinter is step 56. The date runs on smoothly. It has no steps of its own.

### 4.2 The temperature of a place

```
T = t_at(y) + amp * cos                          centi-degrees; t_at is §12.16's, 0.65 degrees colder per 100 blocks
W = wet + wet_amp * cos                          per-mille
```

and the winter's number of §6 on top. What follows from it [C]:

- At a swing of 13 degrees the temperature moves at most 0.1 °C a minute, so the snow line climbs or falls at most 16 blocks a minute.
- On a plain, where the climate changes 0.055 centi-degrees a block, the edge of the snow is 1,800 blocks wide and comes on at 3 blocks a second:
  walking pace.

### 4.3 What each temperature does

| What | Begins | Is complete | Only |
|---|---|---|---|
| Leaves turn | 17 °C | 13 °C | while it gets colder |
| Leaves fall | 8 °C | 5 °C: bare | in spring the same way back, straight to green |
| Grass turns to straw | 7 °C, or humidity 330 | 4 °C, or 270 | |
| Snow | 3.5 °C | 2.5 °C | open to the sky, and not too dry (§4.4) |
| Ice on lakes and rivers | 2 °C | -0.3 °C; **it carries under 0 °C** | open to the sky, still water |
| Ice on the sea | -4 °C | -6.3 °C; it carries under -6 °C | the same |
| Trees grow | | above 6 °C | §8 |

- **Each tree has a moment of its own**: one of 8, up to 1 °C early or late, from a hash of where its trunk stands. So a wood turns in some
  twenty minutes and never in one frame.
- **Every tree that turns is bare by midwinter.** Where the winter is mild the bands of the leaves move up with it: `bare = max(5, T at midwinter
  + 1)`, falling begins 3 degrees above that, turning 12. A tree whose midwinter stays above 6.5 °C (and its own moment) never turns. So in a
  mild place some trees stand bare between green ones, and no leaf is ever caught halfway when spring comes.
- Just after midsummer the turning fades in over a day. In cold land it is under 17 °C at midsummer already.
- Conifers, jungle trees and acacias keep their leaves (`deciduous: false`, #364).

### 4.4 Where snow lies

- **On the top of the highest block of a column**, not counting leaves, and never below the land as it was made. So: on the ground, on roofs
  and walls, on ledges of a canyon, on the ground under a tree. Not on a floor inside a house, not in a cave, not in a hole somebody dug.
- **On the highest leaves of a tree too.** Snow falls through leaves: the crown is white and the ground under it as well.
- **On the side of that top block, a white rim**, for blocks whose file names a picture for it: grass and other soft ground, leaves, planks. Bare rock
  keeps clean sides, so a mountain in winter is white ledges on dark rock.
- **Not where it is too dry.** Snow needs a humidity of 250, the line under which land is desert (#365). So a desert is, by definition, too dry for
  snow. Where it is really cold little is enough: the need falls from 250 at -10 °C to nothing at -20 °C. Without that 13% of the polar land
  would lie bare in winter [C].
- **Not next to a lamp**: a block with a lamp's light of 11 or more stays clear, as in the classic game.

### 4.5 Ice

A cell of water is ice to walk on when all of this holds: it is still water (a source, not flowing or falling), nothing but air stands above it in
its column, no hole was hacked in it (§7), and `T` at its height is under the number of §4.3 for its kind, sea or not sea.

- `World::ice_at(pos, &now) -> bool` is the one question. It asks the climate only for a cell of water with air above it.
- **The picture is a little stricter than the rule.** It is closed at -0.3 °C and carries from 0 °C. The shader and the simulation differ by at most
  0.04 °C (§5.2). So ice that looks closed always carries, and in a thaw the gaps show some three minutes before it stops.
- Closed ice is drawn level with the top of its cell, where his feet are. Open water lies two sixteenths lower; the surface rises as it closes.
- To flowing water a frozen source is still a source: a brook goes on under a closed lake, and a small fall stays open.
- **It is slippery**: his speed follows his keys in about half a second instead of at once.

### 4.6 Derived or stored

| Derived, by everybody, from the tick, the seed and the rules | Stored in the world, because somebody did it |
|---|---|
| The date, the temperature, how strong this winter is | `time_offset` and the game rules (#367) |
| Snow, straw, the colour and fall of leaves, ice | A hole in the ice: a block, and the moment it closes |
| Whether ice carries, whether a tree can grow now | A sapling: a block, and the moment it becomes a tree |
| | A leaf without a trunk: the moment it goes |

## 5. The change itself

This was the largest risk: a season may not mesh the world again, may not pop, and may cost nothing on the days in between.

### 5.1 The numbers that decide it

| Fact | Number |
|---|---|
| Nodes resident at the ground eye | 17,156 with 1.87 million triangles, up to 6,480 of them level 0 [R `PHASE3` §9.6.2, `LIGHT.md` §10.2] |
| One level-0 mesh job | 0.9 to 1.2 ms on the M3, 2.9 ms in a river valley [R §12.21.7] |
| Far patches held | 127 to 181 [R `PHASE3:2175`], each 17 to 220 ms to make on the new land [R `BENCHMARKS.md`, worldgen] |
| Making all of it: a cold start | 7.8 s on the fast laptop, 14.5 s on the M3 (old land), every worker busy [R `BENCHMARKS.md`] |
| Free bits in a vertex | 9, after step 4 of `LIGHT.md`. Today 0 [R] |
| Room on the M3 | 0 to 0.03 ms at its tightest eyes [R `LIGHT.md` §10.1] |

So the season may not touch a mesh, a tile or a block. It has to come out of the shaders, from very little, with next to nothing in the pixel.

### 5.2 One small map of the climate

One texture of 128 x 128 texels and two layers, four half floats a texel: `t_sl`, `amp`, `wet`, `wet_amp` of §12.16, with this winter's
number already mixed in (§6). 262 KB.

| Layer | A texel every | Reaches | Read by |
|---|---|---|---|
| near | 256 blocks: exactly the lattice of §12.16 | 16 km | the voxels, their water and trees, the far land close by |
| far | 4,096 blocks: exactly the steps of the rain shadow, so every height is read once | 262 km, the whole view | the far land and its trees |

- **It agrees with the simulation.** The near layer holds the same points as `ClimateView` and mixes them the same way. What differs is rounding: at
  most 0.04 °C [C]. A row of a vertex shader and a tick of the server can so never disagree about ice that looks closed (§4.5).
- Between 14 and 16 km a vertex mixes the two layers, so no line shows where they meet.
- **Who fills it:** `crates/app/src/season_map.rs`, on a worker. 32,768 points at 1.5 us [R §12.16] are 50 ms, at the start and once a year. Walking on moves
  it a row at a time, wrapped round: 128 points, 0.2 ms of a worker, every 256 blocks [C].
- Both layers need only the map regions of level 0, which are 1,049 km wide and are made before the first chunk [R §12.16]. So the map is there
  before the first picture, and no picture is ever shown without its season.
- The renderer gets plain numbers. It knows no climate and no world (`ARCHITECTURE.md` rule 3).

### 5.3 What a face carries

Four of the nine free bits, and both fields are in the mesher's merge key:

| Bits | Set for | By |
|---|---|---|
| `snow:1` | the top face of §4.4, and that block's sides where its file names a snowed side | the mesher; at levels 1 to 3 where `coarse_sky` is 15 (`LIGHT.md` §5.4) |
| `tree:3` | the faces of leaves: which of the 8 moments | the mesher, from the tree's foot (`trees_near`); a leaf that is an edit: from its place, `x >> 3, z >> 3` |

A water vertex has room of its own: two bits say "never freezes", "sea" or "other water".

**Which pictures a face goes through is not in the vertex.** It follows from the picture it has: a table of one row a texture layer, 4 KB, read in the
vertex stage. It is built from the block files:

```ron
season: Some(Leaf(autumn: ["oak_autumn_1", "oak_autumn_2", "oak_autumn_3", "oak_autumn_4"], bare: "oak_twigs", snowed_side: "oak_twigs_snow")),
season: Some(Ground(straw: "grass_straw", straw_side: "grass_straw_side", snowed_side: "grass_snow_side")),
```

A block that says nothing gets snow on its top and keeps its sides. All tops share one picture of snow.

### 5.4 What the shaders do

`season.wgsl` is put in front of every scene shader, the way `face.wgsl` is. In the vertex stage:

```wgsl
struct Look { now: u32, next: u32, cover: f32 }      // two pictures, and how far the one has turned into the other
fn season_look(layer: u32, snow_here: bool, tree: u32, t: f32, w: f32) -> Look {
    let row = seasons.rows[layer];
    var l = Look(layer, layer, 0.0);
    if row.kind == LEAF   { l = then(l, row.autumn + (tree & 3u), turned(t, tree));  l = then(l, row.bare, fallen(t, tree)); }
    if row.kind == GROUND { l = then(l, row.straw, max(cold(t), dry(w))); }
    if snow_here          { l = then(l, row.snowed, snow_cover(t, w)); }
    return l;
}
// The last change that has begun counts; everything before it is complete, because the bands of §4.3 do not overlap.
fn then(l: Look, picture: u32, cover: f32) -> Look {
    if cover <= 0.0 { return l; }
    return Look(select(l.now, l.next, l.cover > 0.0), picture, cover);
}
```

The flat word the pixel gets today, `layers`, holds two layers of 16 bits. An array texture has at most 256 layers, so it becomes four fields of 8:
the picture, the parent level's, the next one, and how far it is. **No input more than today.** In the pixel:

```wgsl
if cover > 0.0 {                                                        // most pixels, most of the year: no
    let next = textureSampleGrad(blocks, samp, in.uv, next_layer, uv_dx, uv_dy);
    tex = mix(tex, next, clamp((cover - next.a) * sharp + 0.5, 0.0, 1.0));
}
```

- **The next picture is the whole face as it looks when the change is complete, and its alpha says when each texel turns.** Close by, texels go one by one,
  each fading in for some 30 seconds. Far away the mean of the alpha is a half and `sharp` is 1, so the same line gives a plain mix. A field never flickers.
- **At full cover the vertex stage hands over the next picture as the only one.** So deep winter costs what summer costs: one sample a pixel.
- Both triangles of a quad begin at the same corner, so the flat value is one for the whole quad.
- The bands are written once, in `SEASONS`, and handed to the shader in its uniform.

**Three states for the voxels.** Twice a second the CPU looks at the climate over the voxels' box and its heights:

| State | When | What a vertex does |
|---|---|---|
| Green | nothing has begun anywhere in the box | nothing at all: one test |
| At rest | no band of §4.3 is crossed anywhere in the box | the season from one climate, in the uniform. No map is read |
| Changing | something is on its way | one read of the map, then the same sum |

Going from one state to the next shows nothing: at the moment it happens all three give the same picture.

### 5.5 Far land, trees, water: the same function

- **Far land** (`far.wgsl`) works its colours out per vertex. It calls the same function with the means of the pictures. A top is one height, so it has one
  cover and the snow line stays a true line of height. A wall takes the snowed side for the share of it that is surface block, which it knows (`mix`).
- **Trees not drawn one by one** colour the tops (`tree_tint`). That colour goes through the same leaf pictures, with the bands wider by the 1 °C the trees
  differ, so a far wood has the mean colour of the near one.
- **Tree models and silhouettes** (levels 1 to 3) and **far trees**: one season a tree, worked out at the middle of its crown. The model knows which
  of its leaves are open to the sky. Its moment comes from the same hash of its foot as at level 0, so a tree keeps its colour as he walks to it.
- **Water**: `water.wgsl` turns the water's picture into the ice's the same way, alpha to 1, and lifts the surface to the top of its cell. Far
  water does it with the mean colours; lakes and rivers get a far kind of their own (11; the canyon and `LIGHT.md` use 2 to 10), since the sea freezes later.
- **The covers and the dissolve** (`cover.wgsl`, the edited copy of `mesh.wgsl`) go through the same lines.

### 5.6 Rejected

| Way | Why not |
|---|---|
| Snow and ice as blocks, set by the tick | 80,000 columns round one player, some 1 MB of edits a winter for each place he visits [E], and none of it where he looks: the coarse levels never see edits. Mods for the classic game that do this are known to lag (#371) |
| Mesh again at each 64th of a year | 8 to 15 s of the whole machine every 12.5 minutes, and nodes turning white one by one |
| When-it-turns windows in the vertex (#370, #371) | 13 bits where 9 are free. All of it meshed again every year, because the winters differ. And a window has steps: 196 blocks of height turn in one frame |
| One temperature a node, kept up by the CPU | squares show on a slope; it is the lever of §10 all the same, with the slope added |
| Working it out per pixel | the pixel stage may not read a uniform: that cost the M3 a third of its frames before [R `BENCHMARKS.md` ⁶⁰] |
| Leaves drawn as nothing in winter (#371) | the blocks are still there. He would bump into air, and the trunk has no faces inside the crown |

## 6. Winters that differ

```rust
/// How strong this winter is here, -1000 (very mild) to 1000 (very strong). Integer value noise over the place, a new one every winter.
pub fn winter(seed: u64, x: i32, z: i32, winter: i32) -> i32;     // points 131,072 blocks apart, smooth between them; shaped as v * |v|
```

A strong winter is **colder and wetter**, a mild one warmer and drier: at midwinter up to 8 °C colder and 300 per-mille wetter. Summer is always the same.

- **The formula of §4.2 stays as it is.** With `d` the cold of this winter: `t - d/2` and `amp + d/2`. At midsummer that is `t + amp` whatever `d` is; at midwinter
  it is `d` colder. The same for the humidity, the other way round.
- **So the year changes at midsummer and nobody sees it**: there the number has no weight. A quarter of an hour early or late is 0.02 °C [C]. That is when
  the map of §5.2 is filled again. No mesh knows about it.
- Everybody computes it. Two players, a restart, a server and its clients: one winter. `winter(seed, x, z, 7)` can be asked in year 1.

What it does [C, small sums over the climate's tables]:

| | Ordinary winters | A strong one | A mild one |
|---|---|---|---|
| Snow in the valley of §2.1 | 3.7 days | 5.7 days, ice for 4.5 | 1.5 days, no ice |
| Mild coast | none | 3.7 days | none |
| A cool desert, not the driest | none | 5 days | none |

- **Snow in the desert: 8% of the winters, once in some 12 years, over all desert.** The gate asks for 5 to 10%. It is not spread evenly: a cool
  desert sees it every fourth to tenth winter, and 4 in 10 places never, most of them in the hot deserts.
- The length of the snow in temperate places varies by 0.23 of its mean (#372 asks for 0.2).
- #372's other rule holds with room: a hot place at sea level comes no lower than 5 °C in the strongest winter.
- **The levers, in this order:** the wetness (300), the cold (8 °C), the shape. The test of the gate is #372's: 2,000 desert columns, 10 seeds, 1,000 years.

