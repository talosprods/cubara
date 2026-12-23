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
| Years that differ? | One number a winter and a region: how strong this winter is. It is colder and wetter, or milder (§6) | One number gives both of the owner's wishes: how much snow, and snow in the desert once in some fourteen years [C] |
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

A strong winter is **colder and wetter**, a mild one warmer and drier: at midwinter up to 8 °C and 400 per-mille. Summer is always the same.
Most winters are ordinary; one in twenty is stronger than 500, one in twenty milder than -500 [C].

- **The formula of §4.2 stays as it is.** With `d` the cold of this winter: `t - d/2` and `amp + d/2`. At midsummer that is `t + amp` whatever `d` is; at midwinter
  it is `d` colder. The same for the humidity, the other way round.
- **So the year changes at midsummer and nobody sees it**: there the number has no weight. A quarter of an hour early or late is 0.02 °C [C]. That is when
  the map of §5.2 is filled again. No mesh knows about it.
- Everybody computes it. Two players, a restart, a server and its clients: one winter. `winter(seed, x, z, 7)` can be asked in year 1.

What it does [C, small sums over the climate's tables]:

| Days of snow | A mild winter (-500) | An ordinary one | A strong one (500) |
|---|---|---|---|
| The valley of §2.1 | none | 3.7, and ice for a day | 5.3, and ice for four days |
| Mild coast | none | none | 3.7 |
| A cool desert that is not the driest (humidity 150) | none | none | 4.9 |

- **Snow in the desert: 7% of the winters, once in some 14 years, over all desert.** The gate asks for 5 to 10%. It is not spread evenly: half of the
  cool desert sees it every sixth to twenty-fifth winter, and the hot desert never.
- The days of snow in temperate places vary by a quarter of their mean, year by year (#372 asks for 0.2).
- #372's other rule holds: at sea level a hot place comes no lower than 0.4 °C in the strongest winter there can be.
- **The levers, in this order:** the wetness (400), the cold (8 °C), the shape. The test of the gate is #372's: 2,000 desert columns, 10 seeds, 1,000 years.


## 7. What the player builds, digs and places

| He | In winter | When spring comes |
|---|---|---|
| puts a block on snowy ground | It stands on the ground; snow is not in its way. Its top is as white as the place at once | The white goes. The block stays |
| digs | The snow goes with the block. The floor and the sides of the hole are bare, so he sees what he digs. Filled up to its old height it is white again | |
| builds a roof | The roof turns white, the floor under it clears | |
| sets a torch | Clear ground for three blocks round it: his path, his door | |
| looks at ice | The ray stops on it, as on a block. Placing puts the block on top | The ice goes from under it. **The block stays where it is, above the water**, as in the classic game. A season never moves or takes anything he made |
| breaks ice | A hole: 0.75 seconds with the bare hand, faster with a pick. It yields nothing | |
| falls on ice | As on ground, with the same damage | |
| stands on it in a thaw | It has shown gaps for three minutes. Then he is in the water, and what lies on the ice falls in too | |
| swims where it closes | Up is always free: he climbs out on top. Under a closed lake he has 15 seconds of breath, and he can hack through from below | |

**A hole is a block**: `cubara:water_open`, water in everything but one thing: it does not freeze. So it is seen, sent and saved like any other block. It
closes again after a day, by the list of §8.1. Everything that asks "is this water" asks the class of the block and not one id; running
water brings more ids anyway.

**The sides of the simulation that must know about ice**: `Sim::step_player` (walking), `tick_entities` (things that lie on it), the aim ray, and mining, which
takes `ICE_HARDNESS` for a cell that is ice. A frozen cell stays water for whoever is inside it, so he can swim up and out. `World` gets
the date handed in (`&SeasonNow`); it keeps none (`ARCHITECTURE.md` rule 2).

## 8. Growth

### 8.1 One list of things that will happen

```rust
// crates/world/src/due.rs: the world's, not a chunk's. Ordered, saved, hashed.
pub enum What { Grow { species: SpeciesId }, Fall, Close }       // a sapling becomes a tree; a leaf without a trunk goes; a hole in the ice closes
pub struct DueList { at: BTreeMap<[i32; 3], (u64, What)>, order: BTreeSet<(u64, [i32; 3])> }
```

- One entry a place. The moment is counted in calendar time, `tick + time_offset`, so `/time` lets a sapling age too.
- `Server::tick_world` looks at the first entry: one comparison a tick when nothing is due. A tick takes at most one tree and eight leaves; the rest wait their turn, in order.
- **Chunks that are not loaded do not matter.** What stands at a place is a function of the seed and the edits (`World::block_at`), for any place at any
  time. So a tree 10 km from everybody grows at its moment, in the tick it would have grown in with him beside it. Nothing sleeps, nothing is caught up. While no
  server runs, the clock stands still, and so does the wood.

### 8.2 Saplings

- A leaf that is broken, or falls (§8.4), leaves a sapling 1 time in 20, rolled with the world's own dice (`Sim::roll`). An oak has 65 leaves, so about three a tree [C].
- One a species, a block and an item of one name: two crossed pictures, not solid. It is planted on the blocks its species grows on (`places_on`), with air above. When the
  ground under it goes, it drops as an item.
- Drawn in the small pass of `LIGHT.md` step 10 for torches (`render/src/props.rs`): whichever comes first makes it. The cut-out stays out of the pass of the terrain.

### 8.3 A sapling becomes a tree

**The moment is worked out once, when it is planted.**

```
need  = 2 to 3 days, its own number from a hash of the seed, the place and the tick (species file: grow_ticks: (360000, 540000))
walk on from now in 64ths of a year: a step counts where T is 6 °C or more, with each winter's own strength (§6)
the moment is where `need` is full; at most eight years ahead, else it never grows here
```

That is some 10 sums in summer, 512 at the very most. So: planted on the third day of spring, a tree by the end of spring or the first day of summer. Planted on
the last day of autumn, a tree in the second half of the next spring. In polar land and high above the tree line, never.

At its moment:

1. Its height comes from the hash. **There is room** if every cell of the trunk and the crown is air, a plant or leaves.
2. Room: the whole tree at once, as edits, through the one door for edits, so that water and light notice. Leaves of a neighbour stay his.
3. No room: **the next try is in the next season**, on its first day with 6 °C, at a moment and with a height of its own again. So a sapling in a cellar waits for ever and costs four looks a year.

### 8.4 Leaves without a trunk fall

- When a log goes, every leaf within 6 steps of it, from leaf to leaf, gets a moment 5 to 45 seconds later. When a leaf goes, so do the leaves beside it.
- At that moment: is there still a log within 6 steps, through leaves? Then it stays. Otherwise it goes, with its chance of a sapling.
- So a felled tree loses its crown in some forty seconds, in the same order on every machine, whether he waits for it or walks away.
- **Leaves he placed himself stay for ever.** They are a block of their own, `cubara:oak_leaves_placed`, with the same look; the item names it (`places`). In a world from before
  this, every leaf that is an edit was placed by a player, so loading renames them.
- A species with a wide crown names a longer reach in its file. A test holds every shipped tree together.

## 9. Players, saves, commands

- **Several players.** Each machine works the season out from the server's tick, the offset and the rules (#367's `Effect::Calendar`). Nothing is sent for it. A hole, a grown
  tree and a fallen leaf are edits like any other. The list of §8.1 is the server's alone.
- **Whether ice carries is the server's to say.** The client predicts with the same function; a few ticks apart in the second a lake closes, and the usual correction does the rest.
- **Shards**: an entry belongs to whoever has its chunk, and goes along when that is handed over.
- **Saved** in `level.ron`: the list, with names and not ids. `FORMAT_VERSION` goes up by one; an old world loads with an empty list. **`WORLDGEN_VERSION` stays**: nothing the land
  is made of changes, so every world that exists has seasons from the first start.
- **`/time set spring|summer|autumn|winter`**: on to the first morning of the next such season. **`/time add <days>`**. Never back (#367). `/time` alone also says where the snow lies:
  `Day 2 of winter, year 3, 14:32. Snow here from 40 blocks up.`
- **The game rule `seasons`**, on unless switched off. Off: for the temperature it is always the first day of summer. The calendar and the sun run on, trees grow all year where it is warm enough.
- **`--season spring|summer|autumn|winter|<0..64>`** holds the date for the window, `--screenshot` and `--bench`, beside `LIGHT.md`'s `--time`. **Without it a screenshot, a bench and a test have no
  season at all**: the state "green" of §5.4, today's picture to the bit. That is why no golden image moves.

## 10. Cost

| What | Cost | First measured in |
|---|---|---|
| A vertex while something changes: one read of the map, some 20 operations | 0.01 to 0.03 ms a frame at the M3's gate eyes [E, from `LIGHT.md`'s two reads at 0.02 to 0.05]. **Budget: 0.02 ms** (#371) | step 1 |
| A vertex at rest, a vertex in the green state | some 10 operations, under 0.01 ms [E]; one test | step 1 |
| A pixel | one test of a flat number; a second sample only on faces that are changing. Inside the same budget | step 1 |
| More quads, from `snow` and `tree` in the merge key | budget: 3% of the vertices at every eye (#371) | step 1, its first commit: `geometry_census`, no GPU |
| A mesh job | one comparison a top face; the tops come from `LIGHT.md`'s walk. +1% [E] | step 1 |
| The climate map | 50 ms of a worker at the start and once a year, 0.2 ms every 256 blocks walked, 262 KB [C] | step 1, a line `SEASON:` in `--bench worldgen` |
| Pictures | some 60 layers more, 1.4 KB each. The array stays within 256 layers, a start-up check | step 2 |
| The server: ice | a temperature for each cell of water a player touches, 50 ns with the four lattice points kept [E] | step 3 |
| The server: the list | one comparison a tick. A tree some 100 edits, under 1 ms; a leaf at most 377 look-ups, 0.2 ms [E] | steps 5 and 6 |
| Sent, saved | nothing for the seasons; some 30 bytes an entry of the list | |

**Rules written before the numbers.** Three runs of each side in turns on the M3, as `LIGHT.md` §11.3 does it; "loses" is a mean more than 0.5% lower, or an eye that held 1,000 FPS and no
longer does. One build against itself: no `--season`, `--season winter`, and the date on which most faces at that eye are changing (the census names it).

| It loses on | Then |
|---|---|
| the read of the map | the voxels take the climate from their node's own entry, which grows from 16 to 32 bytes and is read together with the origin; the slope over the box comes from the uniform. The map stays for the far land |
| the second sample | whole faces turn, each at its own moment, chosen in the vertex stage (§12, 1C) |
| more than 3% more vertices | the rim goes from planks first, then from leaves |

## 11. The other designs

### 11.1 What this needs from the climate and the biomes

`BIOMES.md` is being written at the same time. This is all that is asked of it.

| Name | Arguments | Range |
|---|---|---|
| `climate(maps, x, z) -> Climate`, and `ClimateView::at` | a column, in blocks; no date | `t_sl` -2,500 to 3,000 and `amp` 160 to 2,650 centi-degrees; `wet` 0 to 1,000 and `wet_amp` 0 to 300 per-mille |
| `Climate::t_at(y)` | a height, in blocks | 65 centi-degrees colder every 100 blocks |
| `LATTICE`, the points of it | | 256 blocks, bilinear between them, one map level |
| a species' file | | `deciduous`, `places_on`; from here come `grow_ticks` and the leaves' reach |
| a ground block's file | | the names of its straw and snowed pictures (§5.3), or nothing |

If its numbers change, §2 and §6 move and no code here does. One remark for its designer: with 0.65 °C every 100 blocks a temperate mountain is green to the top in summer unless it stands above
3,000 blocks. If a caricature wants white tops all year, that one number does it, and trees, snow and ice follow.

### 11.2 The rest

| Design | How they meet |
|---|---|
| Light (`LIGHT.md`) | Uses its calendar (step 2), its nine bits (4), its tops (5) and `coarse_sky` (6). The lamp's level in the vertex keeps snow away. Snow is a picture like any other, so night, shade and lamps fall on it by themselves. One scene path: a modern mode gets the seasons with it |
| Flowing water (#344 to #347) | Water that flows or falls never freezes; a frozen source still feeds it. `water_open` is of the class of water. Its queue and the list of §8.1 stay two: the one is busy for a few ticks, the other waits for days |
| Rivers and lakes (#352 to #355) | One question: is this water sea or not (`water_kind`) |
| Canyons and rock layers (§12.21, #570) | Nothing to do. Ledges turn white, walls stay bare: white stripes on red rock |
| Volcanoes (#351) | Lava's light keeps the snow off round it. Far lava (kind 10) never turns |
| Structures and villages | Roofs turn white by the rule. A house keeps its floor clear |
| Caves (#535) | No season under the ground, and no ice there: ice needs the open sky |

## 12. Pictures, before anything is built

To the owner and to the second opinion on looks (§12.22), without a word in the picture. Each question from the ground and from the air. Until there is an answer the **bold** one is built.

| | Question | Variants |
|---|---|---|
| 1 | The edge of the snow, on a slope and on a whole range | **A: spot by spot, a narrow edge (1 °C, 150 blocks of height)**; B: a wide one (3 °C); C: whole blocks, one by one |
| 2 | Snow in a wood | A: on the tops only; **B: tops and a white rim**; C: half of every side too |
| 3 | A bare tree, alone against the sky and as a wood | **A: twigs painted on closed blocks**; B: twigs with holes, the sky through them; C: bare branches of wood |
| 4 | Autumn | A: one colour a species; **B: four colours, mixed**; C: the same, louder than real |
| 5 | Ice | A: clear, dark water under it; **B: pale blue with cracks**; C: white, with patches of snow |
| 6 | Grass in winter without snow | **A: straw**; B: grey green |

1, 2 and 5 before step 1, 3, 4 and 6 before step 2. If B wins at 3, the leaves of trees near him (to 48 blocks) go through the pass of the saplings, and the trunk keeps its faces inside the crown: 16 quads a
tree [C]. The rest of this design does not change.

## 13. Tests, and the mistake each one catches

Each is seen red once, with the defect beside it put in, in the PR that brings it.

| Test | Goes red when |
|---|---|
| `a_year_is_smooth` (1,000 places, every ten seconds of two years: no cover moves more than 3%) | a jump at midsummer, at midwinter, at the change of the year or between two bands |
| `the_snow_line_follows_the_lapse_rate` (gate item 5: 1,000 slopes, 8 seeds; the height of half cover within 2 blocks of `(t_sl + amp * cos - 300) * 100 / 65 + SEA_LEVEL`) | height or the swing is applied wrongly |
| `seasons_are_bit_identical` (a hash over a grid and a year, on three systems) | a float got into the rule |
| `the_shader_is_the_rule` (4,096 places and dates drawn off screen, within 0.04 °C of `season.rs`) | the map lies half a texel off, or a layer is taken for the other |
| `walking_keeps_the_map_right` (5,000 blocks each way; the map is the one made there) | a row goes to the wrong place |
| `near_and_far_show_one_season` (goldens of the join: winter, and a day of change) | the far land has a formula of its own |
| `a_season_makes_nothing_again` (a year in 200 frames: 0 mesh jobs, 0 far patches, 2 maps) | the date got into a mesh or a tile |
| `no_season_is_todays_picture` (every golden there is) | the green state changes a pixel |
| `the_three_states_show_one_picture` (the same frame in two states where they meet) | the season jumps when he walks |
| `floors_pits_and_caves_stay_bare`, `roofs_and_the_ground_under_trees_turn_white` | the mask reads the wrong top |
| `every_tree_that_turns_is_bare_at_midwinter` (all climates, all eight moments) | leaves jump from orange to green in spring |
| `a_tree_keeps_its_moment_at_every_distance` (blocks, model, silhouette, far) | one of them hashes another foot |
| `ice_that_looks_closed_carries` (100,000 places and dates, both kinds of water) | the two margins are swapped or too small |
| `a_frozen_lake_is_walkable_in_winter_and_not_in_summer` (server and prediction) | one of them asks another date |
| `water_that_flows_or_has_a_roof_does_not_freeze`, `a_swimmer_gets_out_of_closing_ice` | ice where no sky is; a player shut in |
| `a_hole_closes_after_a_day`, `what_stands_on_ice_stays_in_spring` | the list forgets it; a season removes a block |
| `midsummer_knows_no_winter` | the winter's number is mixed in wrongly, and the change of the year shows |
| `desert_snow_comes_once_in_ten_to_twenty_years` (gate item 5) | the wetness is halved |
| `leaves_drop_a_sapling_one_time_in_twenty` (10,000 leaves; a replay drops the same) | the dice are not the world's |
| `a_felled_tree_loses_its_crown_and_its_neighbour_keeps_his`, `every_shipped_tree_holds_its_own_leaves`, `placed_leaves_stay` | the reach is short or long; old worlds lose their hedges |
| `growth_does_not_care_who_is_near`, `a_save_in_between_grows_the_same_tree` | the list hangs on what is loaded |
| `a_sapling_grows_only_in_season`, `no_room_means_the_next_season`, `time_ages_a_sapling` | the walk over the year counts winter; a tree cuts through a house |

New in `check-architecture.sh`, with a fixture each: a number of §4.3 written in a shader; a scene shader that shows a face without `season_look`.

## 14. Building it

```
pictures:    1 snow, near and far --> 2 the year of the trees --> 7 the sixteen pictures
                    |------------> 3 ice
                    '------------> 4 winters that differ
play:        5 saplings and falling leaves --> 6 growth
```

One PR each, with its rows for `BENCHMARKS.md`. Two machines: one takes 1, 2, 4, the other 5, 6, 3.

### 14.1 The steps

**Step 1. Snow, near and far.** *The largest risk, so the first.*
- **Sees:** `/time set winter`: snow from his feet to the horizon. In spring the edge climbs the mountains. Near and far in one PR, or a green circle lies in a white land.
- **First commit: count.** The bit `snow`, its rule, `geometry_census` on the game's land. Then the rule, the map, the shaders.
- **Files:** `world/src/worldgen/season.rs`, `app/src/season_map.rs`, `render/src/season.rs`, `shaders/season.wgsl` (new); `voxel/src/{voxel,mesh,registry}.rs`, `render/src/{materials,scene,far,trees}.rs`, all scene
  shaders; `app/src/day.rs`; `server/src/lib.rs` for `/time`; `PHASE3` §5 gets a line that points here.
- **After** `LIGHT.md` 1, 2 and 4. Its step 5 gives the roofs; if that is not there yet, a top counts from the land as it was made, and floors inside a house turn white until it is.
- **Red when wrong:** the first ten rows of §13. Then the M3's rule of §10.

**Step 2. The year of the trees.** Sees: woods that turn, each tree its own colour, stand bare and get their leaves back, at every distance; grass that turns to straw. The bits `tree`, the pictures (four for autumn, twigs, straw), the block
files, `trees.wgsl` (3 of the 4 free bits of an instance), `far_trees.wgsl`, `tree_tint`. After 1. The oak first; #364's species bring their own files. Red: rows 11 and 12, and `a_year_is_smooth` once more.

**Step 3. Ice.** Sees: he walks over the lake, hacks a hole, builds a hut on it, and falls in when he ignores the gaps. `World::ice_at`, physics, the aim ray, mining, `water_open`, `water.wgsl`, two bits of `WaterCell`, far kind 11. Being slippery is its last commit,
which can go out alone. After 1; the list of 5, or it brings the list. Red: rows 13 to 16.

**Step 4. Winters that differ** (#372). Sees: `/time add 16` a few times: the same valley with hardly any snow, and deep in it; one year the desert is white. `winter()` in `season.rs`, mixed in by `season_map.rs`, the gate's line. After 1. Red: rows 17 and 18.

**Step 5. Saplings and falling leaves** (#374). ***Needs nothing of the above and can start today.*** Sees: leaves drop saplings, he plants them, a felled tree loses its crown. `world/src/due.rs`, `render/src/props.rs` (new), `DropRule` with a chance, a
crossed `Shape`, `places` on an item, the ground's rule, save and hash. Red: rows 19 and 20, and a golden of a sapling.

**Step 6. Growth** (#375). Sees: `/time add 3`, and his row of saplings is a wood. `grow_ticks`, the walk over the year, the room, the next season. After 5, `LIGHT.md` 2 and the first file of 1. If step 4 comes later, it works the moments of the list out again. Red: rows 21 and 22.

**Step 7. The sixteen pictures** (#371, gate item 6). Valley, pass, peak and lake, in the middle of each season, in the light of late morning. After 1 to 3 and the biomes' blocks (#365), so that he judges the final look. Gate items 5 and 6 get their
lines in `check-phase-gate.sh`; 6 passes on his word alone.

**Where one can stop:** after 1 there is a winter. After 5 wood no longer runs out. Each is whole.

### 14.2 What moves

- **Goldens**: none in step 1 to 6 but the new ones; without `--season` nothing changes. **Hashes**: the survival replay moves in step 5 (it fells a tree) and is pinned again, said in the PR.
- **Worlds that exist** load, have seasons at once and keep every block. Their trees drop saplings and lose their leaves by the new rule.

### 14.3 What this changes in the issues

| Issue | It said | Now | Why |
|---|---|---|---|
| #367 | a new world starts on the first morning of spring | on the third | On the first a third of the starts lie in snow and half have bare trees, on the third none [C]. The issue's own reason was that nobody should start in winter |
| #370 | snow under 0 °C from a humidity of 200, ice under -2 °C | 3 °C, 250, and 0 °C | Under 0 °C half of the starts never turn white; from 200 on, 13% of the desert does every year [C] |
| #370 | windows of 64ths of a year; nothing to aim at in ice | a temperature, every tick; the ray stops on ice | §5.6; else his block lands on the bed of the lake |
| #371 | windows in the vertex, everything meshed once a year, bare leaves drawn as nothing | §5 | §5.6 |
| #372 | two linked anomalies, new at the new year | one number, new at midsummer | Simpler, and the change cannot be seen |
| #375 | one timer in ticks for saplings | one list for saplings, leaves and holes, in calendar time | One thing to save, hash and test; `/time` ages a wood |

## 15. Choices filled in

He left these open and asked for them to be filled in logically. All PROVISIONAL. Without another word: `SEASONS` in `worldgen/season.rs`.

| What we build | The other way | Where |
|---|---|---|
| Winter is white in most of the temperate land: snow lies under 3 °C | only under freezing: then half of all worlds start where it never snows | `SEASONS` |
| Snow comes and goes in a quarter of an hour, spot by spot | in one moment | `SEASONS`, the width of a band |
| Snow is there to look at: it does not slow you down and you cannot dig it up | snow as a block, with snowballs | §4.4 |
| What you build turns white too, but a floor you dug stays bare | only nature turns white | `snow` in the mesher |
| A torch keeps the snow away round it | snow lies up to the torch | `SEASONS` |
| A wood turns yellow, orange, red and brown, each tree at its own moment, and stands bare for five days | one colour, or always green | the block files |
| In mild land trees stay green all winter | everywhere bare | `SEASONS` |
| Grass turns to straw in the cold, and on the savanna in the dry time | always green | the block files |
| Lakes and rivers carry you from 0 °C, the sea from -6 °C | the sea never freezes | `SEASONS` |
| You can hack a hole in the ice, and after a day it has closed again | it stays open, or ice cannot be broken | `HOLE_TICKS`, `ICE_HARDNESS` |
| Ice is slippery | it walks like ground | `ICE_GRIP` in `physics.rs` |
| What you built on the ice hangs above the water in spring | it falls or breaks | §7 |
| One winter in twenty is strong and one in twenty mild, region by region | every winter the same | `SEASONS` |
| A desert is white once in some fourteen years, the cool ones more often, the hot ones never | every desert equally | `SEASONS` |
| A sapling is a tree after two to three days, and waits in winter | one day, or a whole season | `grow_ticks` in the species file |
| It needs room, not light; without room it tries again next season | it pushes through, or gives up | `server/src/lib.rs` |
| A felled tree loses its leaves in some forty seconds; leaves you placed stay | leaves stay for ever | `world/src/due.rs` |
| Your first morning is the third of spring: green, with white mountains | the first, often still in the snow | `START_TICKS` (#367) |
| Seasons can be switched off for a world | always on | game rule `seasons` |

## 16. Left out on purpose

| Left out | Why |
|---|---|
| Cold, warmth, clothes | The owner: *"geen kou en warmte effecten"* |
| Falling snow, rain, wind | Weather is not in phase 3 (`ROADMAP.md`). Snow comes without a cloud until then |
| Snow with a thickness, footprints, snowballs | They need blocks; §5.6 |
| Longer nights in winter | He fixed a quarter of the day as dark |
| Leaves that whirl down, leaves on the ground | A nicety for later; nothing here is in its way |
| Crops | Until he shapes them. They can use the list of §8.1 and the 6 °C as they are |
| Woods that spread by themselves | A world that changes where nobody is would have to be stored |
| Lamps that melt ice | The simulation does not know light (`LIGHT.md` §4.2) |

## 17. Where this design is weakest

1. **The read in the vertex stage on the M3 is an estimate**, and that machine has 0 to 0.03 ms. There is a rule for it, and step 1 is about nothing else.
2. **"Nothing on the days in between" holds for 40% of the year** round the middle start. The other days something changes on some slope within reach, and every vertex pays its read.
3. **A bare tree of closed blocks may look like a bush on a pole.** Only a picture can tell (§12, 3).
4. **The shares are from a sum**: the real temperature and humidity, but land and heights drawn at random. Step 4's test asks the real land.
5. **A grown or felled tree is an edit, and the coarse levels do not see edits**: from more than 160 blocks away a planted wood is not there and a felled one still is. That was so before; planting makes it show.
6. **One cover a triangle.** On wide flat quads at levels 2 and 3 a neighbour can be some percent whiter for some minutes. Expected to be too little to see; the golden of a day of change looks for it.
