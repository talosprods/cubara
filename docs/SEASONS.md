# The seasons and the growth of trees

**Status: the design to build from**, for blocks 3.8, 3.9 and 3.10 of `ROADMAP.md` (#369 to #375). Nothing in it waits for an answer.
A value the owner did not give is marked **PROVISIONAL**, stands in one place in the code, and is in the table of §15. He sees the result,
and his word replaces ours.

It stands on the climate (`PHASE3_ARCHITECTURE.md` §12.16, as `BIOMES.md` §4 changes it: one and a half degrees colder every 100 blocks, one swing at every
height, zones half as large) and on `LIGHT.md`, whose step 2 is the calendar (#367) and whose step 4 frees bits in the vertex. §11 says how this meets the
designs made beside it, §14.3 what it changes in the issues.

**Labels on numbers.** [R] from this repository or a design beside this one, with the place. [C] calculated, from such numbers or with a small sum: the climate's
own noise and tables, the land's own coasts, heights from a rough copy of the maps (28,000 places, 1,600 starts; good for shares, not for a pin). [E] estimated:
nobody has measured it. "The M3" is the Apple M3 laptop, the machine with the least room. A bare §12.16, §12.21 or §12.22 is one of `PHASE3_ARCHITECTURE.md`.
A **day** is a day of the game: 50 minutes. A season is 4 days, a year 16, or 13 hours and 20 minutes of play.

## 1. What the owner said

- *"seizoenen en dus biomes die met de seizoenen mee wisselen"* (`PROPOSAL_CLIMATE.md` §0, as the next two).
- *"variatie in de seizoenen … hoeveel sneeuw er komt en hoe ver in de winter … 1 x in de 10-20 jaar sneeuw in de woestijn"*.
- *"geen kou en warmte effecten. dat lijkt me voor de speler niet nodig, maar effect op de omgeving kan wel leuk zijn"*.
- The world is *"een overdreven karikatuur versie van de huidige wereld biomes"*: a winter has to look like one.
- Height and climate together: *"dan heb je ook een wisselende ijshoogte denk ik"* (`PHASE3_ARCHITECTURE.md` §12.22.2). That is the snow line.
- Trees and saplings the way of the classic voxel game: *"vraag 2 ja"* (#374). A game rule: *"een gamerule setting, waarbij je dit soort shit kan … aanpassen per wereld"*.
- How a change may look: *"ik wil het liefst zo weinig mogelijk zien van de overgangen"*, and *"het is heel hinderlijk als terrein lijkt te
  flikkeren"*. He said it of the levels of detail. It holds for a season just as well: nothing may pop, nothing may twinkle.
- Everything open: *"alle gaten die nog open zijn lijken me logisch te vullen"* (2026-12-23). So §15.

## 2. What the player sees

### 2.1 One year in one valley

The middle one of all places where a world will start (§11.1): 19 °C at midsummer, 0 °C at midwinter, 100 blocks above the sea [C].

| When | What he sees |
|---|---|
| Spring, day 1 | The last snow goes from the valley. The trees are still bare. The white edge stands just above him |
| Spring, day 2 | The trees get their leaves back, one a little before the next, and the grass turns green. The edge climbs to 540 blocks above the sea |
| Spring, day 3 and 4 | All green; **here a new world begins**. The edge climbs on, to 1,000 |
| Summer | Green everywhere. Above some 1,200 blocks the tops stay white all year |
| Autumn, day 1 | The first trees turn, each its own colour: yellow, orange, red, brown. The white comes down again |
| Autumn, day 2 and 3 | The wood in full colour; on day 3 the leaves fall. Snow from 540 blocks up, then from 300 |
| Autumn, day 4 | Bare trees. The grass turns to straw. Towards the end of the day the first snow reaches the valley |
| Winter, day 1 | Snow on the grass, the roofs and the bare branches: it filled in over about a quarter of an hour, spot by spot. A quarter of an hour later the lake carries him |
| Winter, day 2 and 3 | White, up to the horizon. Lakes and rivers are roads |
| Winter, day 4 | Late in the day open water shows between the ice: the sign to get off. The snow stays until the first morning of spring |

**Higher up winter is longer.** In the valley the snow lies for 4.2 days and the lake carries for 3.5; 300 blocks above it 7 and 6.4; at the last trees, 730 blocks
above the sea, 9.5 and 9. All of it is the same from his feet to the horizon: the snow line on a range 40 km away stands where his own slope says it is.

### 2.2 Every kind of land

In an ordinary winter, in days of the 16 [C]. "55%, 5" means: in 55 of 100 places of that land, and there for 5 days (the middle of them).

| Land (`BIOMES.md` §7.1) | Midwinter, midsummer | Snow | Bare trees | Lakes and rivers carry | What stands out |
|---|---|---|---|---|---|
| Giant forest | 2, 24 °C | 55%, 5 | 71%, 6 | 50%, 4.6 | Oaks and birches turn and stand bare, the giants between them stay green |
| Grassland | -1, 27 | 67%, 5 | 86%, 6 | 67%, 4.7 | Green, straw, white |
| Steppe | -14, 22 | 64%, 6 | | 97%, 7.4 | The hardest swing. A third of it is too dry for snow and stays yellow |
| Taiga | -16, 15 | all, 9 | the birches, 10 | all, 8.4 | Half the year white, the spruces green. For 6 days the sea carries too |
| Tundra | -21, 1 | all | | all | Over half of it is white all year; the rest shows its yellow grass for some four days |
| Alpine meadow | -25, 6 | 90%, 12 | | all, 12 | Green for some four days at midsummer; a quarter of it never |
| Savanna | 16, 30 | | | | The golden grass turns green in the wet half of the year, for six days |
| Desert | 9, 31 | 2%, 1 | | 24%, 3.5 | Once in a long while it lies there white (§6) |

In the rainforest (18, 28) no season is seen, and a swamp goes with the forest round it. On a mild coast (9 and 21 °C) an ordinary winter brings no snow and no bare trees. Of all land 57% is white at midwinter
and 7% at midsummer [C], as `BIOMES.md` §6.4 has it.

### 2.3 What he notices in play

1. **A frozen river is a road, and no longer a border.** He walks over rivers and lakes, in the cold land over the sea to an island. Fast water stays open.
2. **He can hack a hole in the ice**, and he can build on it.
3. **Trees grow from spring to autumn, not in winter.** Planted in spring, a sapling is a tree two to three days later. Planted late in autumn, it waits.
4. **He sees how high he is**: the snow line is a line of height that everybody can read.
5. **Light keeps snow away.** Round a torch the ground stays clear, as in the classic game.
6. **Digging is not hidden from him.** A floor he dug stays bare, so he sees the rock. Under the ground there is no season at all.
7. **He is never cold.** No damage, no slower walking, no clothes. The owner was clear on that.

## 3. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| What is a season? | A temperature: the climate of the place, less for height, plus the time of the year. Everything seen follows from it (§4) | The snow line then follows height by itself, near and far, in every climate |
| Derived or stored? | **Derived**, by everybody, from the tick, the seed and the rules: the date, the temperature, how strong a winter is, snow, straw, leaves, ice, whether ice carries and whether a tree can grow. No snow block, no ice block. **Stored** is only what somebody did: the time offset and the game rules (#367), and a hole in the ice, a sapling and a leaf without a trunk, each a block and its moment (§8.1) | A view of 262 km holds 216,000,000,000 columns [C]. Nobody can store snow for those, and near and far must be the same |
| How does the world change? | **The vertex stage works the season out, each frame, from one small map of the climate and one date.** No mesh, no far tile and no block is ever made again for it (§5) | Meshing everything again costs as much as loading the world, 8 to 15 seconds of the whole machine [R], and shows as patches jumping to white |
| How does nothing pop? | One picture turns into the next texel by texel, each texel fading in for about a minute, a whole change taking a quarter of an hour (§5.4) | A change at each 64th of a year, as #370 has it, turns a band of 64 blocks of height white in one frame, and of 120 far inland [C] |
| What does it cost on the days in between? | Nothing. Where nothing is changing within reach, no map is read (§5.4) | Some 30% of the year round the middle start [C] |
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
    pub cos: i32,       // the time of the year: 65,536 at midsummer, -65,536 at midwinter (`Angle::cos`, integer)
    pub cooling: bool,  // from midsummer to midwinter
    pub winter: i32,    // which winter: counts up at midsummer, when a winter's number has no weight (§6)
}
```

Midsummer is the middle of summer, step 24 of the 64 of #367; midwinter is step 56. The date runs on smoothly. It has no steps of its own.

### 4.2 The temperature of a place

```
T = t_at(y) + amp * cos        centi-degrees; `t_at` is the climate's own: LAPSE colder every 100 blocks (`BIOMES.md` §4.2: 1.5 degrees)
W = wet + wet_amp * cos        per-mille
```

The winter's number of §6 comes on top. At the middle start's swing of 10 degrees `T` moves at most 0.08 °C a minute: the snow line climbs or falls at most
5 blocks a minute, far inland 9. On a plain the cold of winter changes 0.07 centi-degrees a block: there the edge of the snow is 1,400 blocks wide and comes on at
less than 2 blocks a second, slower than he walks [C].

### 4.3 What each temperature does

| What | Begins | Is complete | Only |
|---|---|---|---|
| Leaves turn | `u` 0.7 | 0.5 | while it gets colder |
| Leaves fall | `u` 0.2 | 0: bare | in spring the same way back, straight to green |
| Green grass turns to straw | 7 °C | 4 °C | |
| Dry grass turns green | `wet_amp * cos` 60 | 120 | so only in the tropics, in the wet half of their year |
| Snow | 3.5 °C | 2.5 °C | open to the sky, and not too dry (§4.4) |
| Ice on lakes and rivers | 3.5 °C | 1.7 °C; **it carries under 2 °C** | open to the sky, not where the river is fast (§4.5) |
| Ice on the sea | -4 °C | -6.3 °C; it carries under -6 °C | the same |
| Trees grow | | above 6 °C | §8 |

- **Leaves go by how far the year has got**: `u = (T - bare) / (T at midsummer - bare)`, 1 at midsummer and 0 where they are gone. `bare` is 5 °C, or one
  degree above the place's midwinter where that is more. So the colours come in the middle of autumn in every land, warm or cold, and every tree that turns
  is bare by midwinter. No leaf is caught halfway when spring comes.
- **Each tree has a moment of its own**: one of 8, up to 1 °C early or late, from the hash of its square. So a wood turns in the course of a day
  and never in one frame. A tree whose midwinter stays above 6.5 °C never turns: in a mild place some trees stand bare between green ones.
- Conifers, jungle trees, acacias and giants keep their leaves (`deciduous: false`, #364).

### 4.4 Where snow lies

- **On the top of the highest block of a column**, not counting leaves, and never below the land as it was made (in a natural open pit: its floor). So: on the
  ground, on roofs and walls, on ledges of a canyon, on the ground under a tree. Not on a floor inside a house, not in a cave, not in a hole somebody dug.
- **On the highest leaves of a tree too.** Snow falls through leaves: the crown is white and the ground under it as well.
- **On the side of that top block, a white rim**, for blocks whose file names a picture for it: ground with soil under it, and leaves. Rock and
  planks keep clean sides, so a mountain in winter is white ledges on dark rock.
- **Not where it is too dry.** Snow needs a humidity of 250, and less the colder it is: from 0 °C the need falls, and at -10 °C it is nothing. So a
  steppe with its hard winter lies white (two thirds of it) and a desert does not. With one need for both, only 6% of the steppe would be white [C].
- **Not next to a lamp**: a block with a lamp's light of 11 or more stays clear, as in the classic game.

### 4.5 Ice

A cell is ice to walk on when all of this holds. Its block is `cubara:water` (the sea, a lake, a river, a source: not water that flows or falls), nothing but
air stands above it in its column, no hole was hacked in it (§7), the river there is not fast (`rapid` 0, `WATER_FLOW.md` §7.1: less than a step every five
blocks), and `T` at its height is under the number of §4.3 for its kind, sea or not sea.

- `World::ice_at(pos, &now) -> bool` is the one question. It asks the climate only for a cell of water with air above it.
- **The picture is a little stricter than the rule.** It is closed at 1.7 °C and carries from 2 °C. The shader and the simulation differ by at most
  0.04 °C (§5.2). So ice that looks closed always carries, and in a thaw the gaps show for two to six minutes before it stops.
- Closed ice is drawn level with the top of its block, where his feet are. A lake lies two sixteenths lower, a river anywhere in its block; the surface
  rises as it closes.
- To flowing water a frozen source is still a source: a brook goes on under a closed lake, and a fall stays open.
- **It is slippery**: his speed follows his keys in about half a second and not at once.

## 5. The change itself

This was the largest risk: a season may not mesh the world again, may not pop, and may cost nothing on the days in between.

### 5.1 The numbers that decide it

| Fact | Number |
|---|---|
| Nodes resident at the ground eye | 17,156 with 1.87 million triangles, up to 6,480 of them level 0 [R `PHASE3` §9.6.2, `LIGHT.md` §10.2] |
| One level-0 mesh job | 0.9 to 1.2 ms on the M3, 2.9 ms along a large river [R `PHASE3` §12.21.7] |
| Far patches held | 127 to 181 [R `PHASE3` §9.8], each 17 to 220 ms to make on the new land [R `BENCHMARKS.md`, worldgen] |
| Making all of it: a cold start | 7.8 s on the fast laptop, 14.5 s on the M3 (old land), every worker busy [R `BENCHMARKS.md`] |
| Free bits in a vertex | 9, after step 4 of `LIGHT.md`. Today 0 [R] |
| Room on the M3 | 0 to 0.03 ms at its tightest eyes [R `LIGHT.md` §10.1] |

So the season may not touch a mesh, a tile or a block. It has to come out of the shaders, from very little, with next to nothing in the pixel.

### 5.2 One small map of the climate

One texture of 128 x 128 texels and two layers, 262 KB. A texel is four half floats: `t_sl`, `amp`, `wet`, `wet_amp`, with this winter's number mixed in (§6).

| Layer | A texel every | Reaches | Read by |
|---|---|---|---|
| near | 256 blocks: exactly the lattice of §12.16 | 16 km | the voxels, their water and trees, the far land close by |
| far | 4,096 blocks: exactly the steps of the rain shadow, so every height is read once | 262 km, the whole view | the far land and its trees |

- **It agrees with the simulation.** The near layer holds the same points as `ClimateView` and mixes them the same way. Only rounding differs, at most 0.04 °C [C]. So the picture and
  the server never disagree about ice that looks closed (§4.5).
- Between 14 and 16 km a vertex mixes the two layers. They differ by 0.3 °C there, 0.9 in one place of twenty [C]: 17 and 60 blocks of height, spread over two kilometres, and no line.
- **Who fills it:** `crates/app/src/season_map.rs`, on a worker. 32,768 points at 1.5 µs [R §12.16] are 50 ms, at the start and once a year. Walking on moves
  it a row at a time, wrapped round: 128 points, 0.2 ms of a worker, every 256 blocks [C].
- Both layers need only the map regions of level 0, which are 1,049 km wide and are made before the first chunk [R §12.16]. So the map is there
  before the first picture, and no picture is ever shown without its season.
- The renderer gets plain numbers: the texture, the date and `LAPSE`. It knows no climate and no world (`ARCHITECTURE.md` rule 3).

### 5.3 What a face carries

Four of the nine free bits, and both fields are in the mesher's merge key:

| Bits | Set for | By |
|---|---|---|
| `snow:1` | the top face of §4.4, and that block's sides where its file names a snowed side | the mesher, by the walk of `LIGHT.md` §5.1, going on down through leaves; at levels 1 to 3 where `coarse_sky` is 15 (its §5.4) |
| `tree:3` | the faces of leaves: which of the 8 moments | the mesher, from the tree's square of 8 x 8 (`BIOMES.md` §8.1; until that is built its chunk column), also where the square stands up as one block. A leaf that is an edit: 0, so a wood he planted turns together |

A water vertex needs two of its three last bits (word 2, 29 and 30, `WATER_FLOW.md` §7.3): never freezes, sea, other water.

**Which pictures a face goes through is not in the vertex.** It follows from the picture it has: a table of one row a texture layer, 4 KB, read in the
vertex stage. It is built from the block files:

```ron
season: Some(Leaves(autumn: ["oak_autumn_1", "oak_autumn_2", "oak_autumn_3", "oak_autumn_4"], bare: "oak_twigs", snowed_side: "oak_twigs_snow")),
season: Some(Ground(cold: "cubara:dry_grass", snowed_side: "soil_snow_side")),        // grass.ron: straw is the dry grass that is there already
season: Some(Ground(wet: "cubara:grass", snowed_side: "soil_snow_side")),             // savanna_grass.ron
```

A block that says nothing gets snow on its top and keeps its sides. All tops share one picture of snow. Some 15 new pictures in all.

### 5.4 What the shaders do

`season.wgsl` is put in front of every scene shader, the way `face.wgsl` is. In the vertex stage:

```wgsl
struct Look { now: u32, next: u32, cover: f32 }      // two pictures, and how far the one has turned into the other
fn season_look(layer: u32, snow_here: bool, tree: u32, c: Climate) -> Look {      // c: T, W and u of §4 at this vertex
    let row = seasons.rows[layer];
    var l = Look(layer, layer, 0.0);
    if row.kind == LEAVES { l = then(l, row.a + (tree & 3u), turned(c, tree));  l = then(l, row.b, fallen(c, tree)); }
    if row.kind == COLD   { l = then(l, row.a, cold(c)); }
    if row.kind == WET    { l = then(l, row.a, wet_half(c)); }
    if snow_here          { l = then(l, row.snowed, snow_cover(c)); }
    return l;
}
// The last change that has begun counts; everything before it is complete, because the bands of §4.3 do not overlap.
fn then(l: Look, picture: u32, cover: f32) -> Look {
    if cover <= 0.0 { return l; }
    return Look(select(l.now, l.next, l.cover > 0.0), picture, cover);
}
```

The flat word the pixel gets today, `layers`, holds two layers of 16 bits. An array texture has at most 256 layers, so it becomes four fields of 8:
the picture, the parent level's (which takes the same next one), the next one, and how far it is. **No input more than today.** In the pixel:

```wgsl
if cover > 0.0 {                                                        // most pixels, most of the year: no
    let next = textureSampleGrad(blocks, samp, in.uv, next_layer, uv_dx, uv_dy);
    tex = mix(tex, next, clamp((cover - next.a) * sharp + 0.5, 0.0, 1.0));
}
```

- **The next picture is the whole face as it looks when the change is complete, and its alpha says when each texel turns**: one pattern for all, put in when the
  pictures are loaded (the terrain writes alpha 1 itself [R `mesh.wgsl:370`]). Close by, texels go one by one, each fading in for about a minute. Far away the mean
  of the alpha is a half and `sharp`, which follows from the size of a texel on the screen, is 1: the same line gives a plain mix. A field never flickers.
- **At full cover the vertex stage hands over the next picture as the only one.** So deep winter costs what summer costs: one sample a pixel.
- Both triangles of a quad begin at the same corner, so the flat value is one for the whole quad. The bands come from `SEASONS`, in the uniform.

**Three states for the voxels.** Twice a second the CPU looks at the climate over the voxels' box and its heights. **Green**: nothing has begun anywhere in the box, and a vertex does one test and
no more. **At rest**: no band of §4.3 is crossed anywhere in it, and the season comes from one climate in the uniform, no map is read. **Changing**: one read of the map, then the same sum. Going from one
state to the next shows nothing: at the moment it happens all three give the same picture.

### 5.5 Far land, trees, water: the same function

- **Far land** (`far.wgsl`) works its colours out per vertex, and reads the map always. It calls the same function with the means of the pictures of its
  surface (`BIOMES.md` §10). A top is one height, so it has one cover, and the snow line stays a true line of height. A wall takes the snowed side for the
  share of it that is surface block, which it knows (`mix`).
- **Trees as models, boxes and far trees**: one season a tree, worked out at the middle of its crown, with the moment of the same square. So a tree keeps
  its colour as he walks to it.
- **A wood far away** is ground made of leaves (`BIOMES.md` §8.3): it turns, falls and goes white as leaves do. In the mixed colour of its kinds, which has no
  single tree, the bands are wider by the 1 °C the trees differ.
- **Water**: `water.wgsl` turns the water's picture into the ice's the same way, alpha to 1, and lifts each corner to the top of its block
  (`drop_16ths` to 0). A river's streaks stand still from the moment its ice begins, so the ice does not slide. Far water does it with the mean colours;
  a far water face says which water it is in the two `ice` bits of its word 2 (0 the sea, 1 a lake or a slow river, 2 never freezes:
  `PHASE3_ARCHITECTURE.md` §12.27.2), since the sea freezes later. Its kind stays 1: the sixteen kinds are used up.
- **The covers and the dissolve** (`cover.wgsl`, the edited copy of `mesh.wgsl`) go through the same lines.

### 5.6 Rejected

| Way | Why not |
|---|---|
| Snow and ice as blocks, set by the tick | 80,000 columns round one player, some 1 MB of edits a winter for each place he visits [E], and none of it where he looks: the coarse levels never see edits. Mods for the classic game that do this are known to lag (#371) |
| Mesh again at each 64th of a year | 8 to 15 s of the whole machine every 12.5 minutes, and nodes turning white one by one |
| When-it-turns windows in the vertex (#370, #371) | 13 bits where 9 are free. All of it meshed again every year, because the winters differ. And a window has steps: 64 blocks of height turn in one frame |
| Working it out per pixel | the pixel stage may not read a uniform: that cost the M3 a quarter of its frames once [R `BENCHMARKS.md` ⁶⁰] |
| Leaves drawn as nothing in winter (#371) | the blocks are still there. He would bump into air, and the trunk has no faces inside the crown |

## 6. Winters that differ

```rust
/// How strong this winter is here, -1000 (very mild) to 1000 (very strong). Integer value noise over the place, a new one every winter.
pub fn winter(seed: u64, x: i32, z: i32, winter: i32) -> i32;     // points 131,072 blocks apart, smooth between them; shaped as v * |v|
```

A strong winter is **colder and wetter**, a mild one warmer and drier: at midwinter up to 8 °C and 700 per-mille. Summer is always the same.
Most winters are ordinary; one in twenty is stronger than 500, one in twenty milder than -500 [C].

- **The formula of §4.2 stays as it is.** With `d` the cold of this winter: `t - d/2` and `amp + d/2`. At midsummer that is `t + amp` whatever `d` is; at midwinter
  it is `d` colder. The same for the humidity, the other way round.
- **So the year changes at midsummer and nobody sees it**: there the number has no weight. A quarter of an hour early or late is 0.03 °C at the very most [C]. That is when
  the map of §5.2 is filled again. No mesh knows about it.
- Everybody computes it. Two players, a restart, a server and its clients: one winter. `winter(seed, x, z, 7)` can be asked in year 1.

What it does [C]:

| Days of snow | A mild winter (-500) | An ordinary one | A strong one (500) |
|---|---|---|---|
| The valley of §2.1 | none | 4.2, and ice for 3.5 | 6, and ice for 5.5 |
| Cool coast (10 °C over the year) | none | none | 4.6, and ice for 3.7 |
| A cool desert far inland (17 °C over the year) | none | none, but ice for 4 | 5.3, and ice for 5 |

- **Snow in the desert: 7% of the winters, once in some 14 years, over all desert.** The gate asks for 5 to 10%. It is not spread evenly: the cooler
  half of the desert sees it, in the middle once in nine years, and the hot half never.
- Where a world starts, the length of the snow varies by a third of its mean, year by year (#372 asks for a fifth), and one winter in fourteen brings none there.
- #372's other rule holds: at sea level a hot place never freezes. The strongest winter there can be ends at 0.1 °C.
- **The levers, in this order:** the wetness (700), the cold (8 °C), the shape. The test of the gate is #372's: 2,000 desert columns, 10 seeds, 1,000 years.

## 7. What the player builds, digs and places

| He | In winter | When spring comes |
|---|---|---|
| puts a block on snowy ground | It stands on the ground; snow is not in its way. Its top is as white as the place at once | The white goes. The block stays |
| digs | The snow goes with the block. The floor and the sides of the hole are bare, so he sees what he digs. Filled up to its old height it is white again | |
| builds a roof | The roof turns white, the floor under it clears | |
| sets a torch | Clear ground for three blocks round it: his path, his door | |
| looks at ice | The ray stops on it, as on a block. Placing puts the block on top. A bucket finds ice, not water | The ice goes from under it. **The block stays where it is, above the water**, as in the classic game. A season never moves or takes anything he made |
| breaks ice | A hole: 0.75 seconds with the bare hand, faster with a pick. It yields nothing | |
| walks on ice, or falls on it | As on ground, but slippery | It shows gaps for some minutes. Then he is in the water, and what lies on the ice falls in too |
| swims where it closes | Who is in the top layer can always climb out on top. Who is under a closed lake has 15 seconds of breath, and can hack through from below | |

**A hole is a block**: `cubara:water_open`, water in everything but one thing: it does not freeze. So it is seen, sent and saved like any other block. It
closes again after a day, by the list of §8.1. The rule of flowing water reads it as the `cubara:water` it stands for (one line in `WATER_FLOW.md` §4.1's table
of codes), so nothing flows when a hole is made or closes. Everything that asks "is this water" asks the class of the block and not one id.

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

- One entry a place; it goes when the block it is about goes. The moment is counted in calendar time, `tick + time_offset`, so `/time` lets a sapling age too.
- `Server::tick_world` looks at the first entry: one comparison a tick when nothing is due. A tick takes at most one tree and eight leaves; the rest wait their turn, in order.
- **Chunks that are not loaded do not matter.** What stands at a place is a function of the seed and the edits (`World::block_at`), for any place at any
  time. So a tree 10 km from everybody grows at its moment, in the tick it would have grown in with him beside it. Nothing sleeps, nothing is caught up. While no
  server runs, the clock stands still, and so does the wood.

### 8.2 Saplings

- A leaf that is broken, or falls (§8.4), sometimes leaves a sapling, rolled with the world's own dice (`Sim::roll`). **A whole tree gives about three**,
  whatever its size: the leaves' file holds the chance, 1 in 20 for today's oak of 65 leaves, 1 in 50 for `BIOMES.md`'s of 157 [C].
- One a species, a block and an item of one name: two crossed pictures, not solid. It is planted on the blocks its species grows on (`grows_on`), with air above. When the
  ground under it goes, it drops as an item. One sapling is enough, also for the giant tree with its trunk of 2 x 2.
- Drawn in the small pass of `LIGHT.md` step 10 for torches (`render/src/props.rs`): whichever comes first makes it. The cut-out stays out of the pass of the terrain.

### 8.3 A sapling becomes a tree

**The moment is worked out once, when it is planted.**

```
need  = 2 to 3 days, its own number from a hash of the seed, the place and the tick (species file: grow_ticks: (360000, 540000))
walk on from now in 64ths of a year: a step counts where T is 6 °C or more, with each winter's own strength (§6)
the moment is where `need` is full; at most eight years ahead, else it never grows here
```

That is some 10 sums in summer, 512 at the very most. Planted on the third day of spring: a tree by the end of spring or the first day of summer. Planted on
the last day of autumn: a tree in the next spring. In the tundra never, and on a mountain up to some 270 blocks above the last wild tree.

At its moment:

1. Its height comes from the hash. **There is room** if every cell of the trunk and the crown is air, a plant or leaves.
2. Room: the whole tree at once, as edits, in one batch through the one door for edits, so that water and light notice. Leaves of a neighbour stay his.
3. No room: **the next try is in the next season**, on its first day with 6 °C, at a moment and with a height of its own again. So a sapling in a cellar waits for ever and costs four looks a year.

### 8.4 Leaves without a trunk fall

- When a log or a leaf is broken, one flood from the logs that are left says which leaves round it still hold: through leaves that hold, at most 6 steps. Each of the others
  gets a moment, 5 to 45 seconds later. Placing a log runs the same flood and takes names off the list.
- **Only a leaf within its reach of the change is judged.** One further on never hung by it, and its own log may stand past what the flood looked at. In a wood, where crown
  touches crown, giving that one a moment too made the trees that stand shed, one leaf after another, through the whole wood (found on the day the ten lands went on).
- At its moment a leaf goes, with its chance of a sapling. Nothing else is asked then.
- So a felled tree loses its crown in some forty seconds, in the same order on every machine, whether he waits for it or walks away.
- **Leaves he placed himself stay for ever.** They are a block of their own, `cubara:oak_leaves_placed`, with the same look; the item names it (`places`). In a world from before
  this, every leaf that is an edit was placed by a player, so loading renames them.
- A species with a wide crown names a longer reach in its file, and its leaves hang by that one: 9 for an oak of the woods, 14 for a jungle tree. A test holds every shipped tree together.
- **So in a closed wood part of a felled crown stays up**, where a neighbour's trunk is near enough to hold it.

## 9. Players, saves, commands

- **Several players.** Each machine works the season out from the server's tick, the offset and the rules (#367's `Effect::Calendar`). Nothing is sent for it. A hole, a grown
  tree and a fallen leaf are edits like any other. The list of §8.1 is the server's alone.
- **Whether ice carries is the server's to say.** The client predicts with the same function; a few ticks apart in the second a lake closes, and the usual correction does the rest.
- **Shards**: an entry belongs to whoever has its chunk, and goes along when that is handed over.
- **Saved** in `level.ron`: the list, with names and not ids. `FORMAT_VERSION` goes up by one, to the next free number on the day the pull request goes on (`PHASE3_ARCHITECTURE.md` §12.27.4: flowing water takes one too); an old world loads with an
  empty list. **`WORLDGEN_VERSION` stays**: nothing the land is made of changes, so every world that exists has seasons from the first start.
- **`/time set spring|summer|autumn|winter`**: on to the first morning of the next such season. **`/time add <days>`**. Never back (#367). `/time` alone also says where the snow lies:
  `Day 2 of winter, year 3, 14:32. Snow here from 40 blocks up.`
- **The game rule `seasons`**, on unless switched off. Off: for the temperature it is always the first day of summer. The calendar and the sun run on, trees grow all year where it is warm enough.
- **`--season spring|summer|autumn|winter|<0..64>`** holds the date for the window, `--screenshot` and `--bench`, beside `LIGHT.md`'s `--time`. **Without it a screenshot, a bench and a test have no
  season at all**: the state "green" of §5.4, today's picture to the bit. That is why no golden image moves.

## 10. Cost

| What | Cost | First measured in |
|---|---|---|
| A vertex while something changes: one read of the map, some 20 operations | 0.01 to 0.03 ms a frame at the M3's gate eyes, the far land included [E, from `LIGHT.md`'s two reads at 0.02 to 0.05]. **Budget: 0.02 ms** (#371) | step 1 |
| A vertex at rest, a vertex in the green state | some 10 operations, under 0.01 ms [E]; one test | step 1 |
| A pixel | one test of a flat number; a second sample only on faces that are changing. Inside the same budget | step 1 |
| More quads, from `snow` and `tree` in the merge key | budget: 3% of the vertices at every eye (#371) | step 1, its first commit: `geometry_census`, no GPU |
| A mesh job | one comparison a top face; the tops come from `LIGHT.md`'s walk. +1% [E] | step 1 |
| The climate map | 50 ms of a worker at the start and once a year, 0.2 ms every 256 blocks walked, 262 KB [C] | step 1, a line `SEASON:` in `--bench worldgen` |
| Pictures | some 15 layers more, 1.4 KB each. The array stays within 256 layers, a start-up check | step 2 |
| The server: ice | a temperature for each cell of water a player touches, 50 ns from the kept squares of `BIOMES.md` §11 [E] | step 3 |
| The server: a log or leaf broken | one flood over the crown, the chunks round it read once: 0.3 to 1 ms [E]. **Budget: 0.5 ms**; lever: keep those chunks between two blows | step 5 |
| The server: the list | one comparison a tick. A leaf that goes: one edit. A tree: 160 to 650 edits, 1 to 2 ms, one a tick [E] | steps 5 and 6 |
| Sent, saved | nothing for the seasons; some 30 bytes an entry of the list | |

**Rules written before the numbers.** One build against itself: no `--season`, `--season winter`, and the date on which most faces at that eye are changing (the census names it). Three runs of
each in turns, as `LIGHT.md` §11.3 does it; "loses" is a mean more than 0.5% lower, or an eye that held 1,000 FPS and no longer does. The laptops that build it measure. The M3 is the owner's own:
its row follows when it is free, and nothing waits for it.

- It loses on **the read of the map**: the voxels take the climate from their node's own entry, which grows from 16 to 32 bytes and is read together with the origin; the slope over
  the box comes from the uniform, or squares would show on a hillside. The map stays for the far land.
- It loses on **the second sample**: that machine once lost a quarter of its frames to a few live values too many in the pixel stage, also where the branch was not taken (⁶⁰). First lever: while nothing
  changes, the voxels go through a set of pipelines with the season compiled out, built at start-up beside the other. Second: whole faces turn, each at its own moment, chosen in the vertex stage (§12, 1C).
- It has **more than 3% more vertices**: the rim goes from leaves first, then from the ground.

## 11. The other designs

### 11.1 What this needs from the climate and the biomes

`BIOMES.md` was written at the same time, and each has read the other. This is all that is asked of it.

| What | Arguments | Range, or what it says |
|---|---|---|
| `ClimateView::at -> Climate` | a column, in blocks; no date | `t_sl` -2,500 to 3,000 and `amp` 160 to 2,200 centi-degrees, with no height in the swing; `wet` 0 to 1,000 and `wet_amp` 0 to 300 per-mille |
| `Climate::t_at`, and its `LAPSE` | a height, in blocks | 150 centi-degrees colder every 100 blocks. The shader gets the same constant |
| `LATTICE`, the points of it | | 256 blocks, bilinear between them, one map level |
| a tree's file | | `deciduous`, `grows_on`, the shape; from here come `grow_ticks`, the chance of a sapling and the leaves' reach |
| a ground's file | | `season`, the names of §5.3. New for that design: the savanna's grass names green grass for the wet half of the year |
| **where a world starts**: `Climate::is_temperate` | a height | **new: at midwinter 1 °C or colder.** One more bound on one line: the warm end of its band is no longer 20 °C but the lesser of 20 °C and `amp` + 1 °C |

**Why the start.** Today it is the nearest temperate land to the origin. In nearly half of all worlds that is a coast, where the year swings little, and only 39% start where it ever snows in an ordinary winter.
In the default world, the one a first start gives, midwinter is some 10 °C there: no snow and no bare tree [C]. With the bound every start is white in winter, the lake carries and the trees go bare. It costs
distance: half of the starts within 8 km of the origin instead of 2, one in ten beyond 35, the farthest at 84 of the 128 the search walks [C]. The start is worked out and not saved, so it moves together with the next
step that raises `WORLDGEN_VERSION`, at the latest `BIOMES.md`'s step 2, which moves every start already. Until then he goes to a winter with `/tp`.

**One search finds the start, and every bound on it lives there.** `Server::world_spawn` walks out from the origin over the temperate land (`gentlest_land`), takes the gentlest of
the nearest, and looks for open ground beside it (`open_surface_near`). A design that keeps the start away from something adds its bound to that search and to no other place:
this one the winter; the caves their pits (`pit_near`, as today); `VOLCANOES.md` every column within 1.3 R of a cone's middle, bare basalt and lava being no place to wake
(`no_start_lies_on_a_cone`, beside `every_spawn_is_temperate_on_1000_seeds`). The origin itself is no start, so nothing may lean on where the origin lies.

If the numbers of that design move, the tables of §2 and §6 move and no code here does. Its lines of height (its §4.3) are drawn where the snow is complete, 2.5 °C; the edge named here is the middle of the change, 3 °C,
33 blocks lower. With that one difference both come out the same [C]. Growth does not read its `soak_at`: a sapling wants warmth, ground and room, not water.

### 11.2 The rest

| Design | How they meet |
|---|---|
| Light (`LIGHT.md`) | Uses its calendar (step 2), four of its nine bits (4), its tops (5) and `coarse_sky` (6). The lamp's level in the vertex keeps snow away. Snow is a picture like any other, so night, shade and lamps fall on it by themselves, in all three modes |
| Flowing water (`WATER_FLOW.md`) | Water that flows or falls, and a fast river, never freezes. A frozen source still feeds. `water_open` reads as `cubara:water`. Bits 29 and 30 of its word 2 are the seasons'. Its queue and the list of §8.1 stay two: the one is busy for a few ticks, the other waits for days |
| Rivers and lakes (#352 to #355) | One question: is this water sea or not (`water_kind`). The far terrain says it in two bits of a water face's word 2, not with a kind: 2 to 12 are the rocks (`PHASE3_ARCHITECTURE.md` §12.27.2) |
| Canyons, rock, volcanoes (§12.21, #570, #351); villages | Nothing to do. Ledges turn white, walls stay bare: white stripes on red rock. Lava's light keeps the snow off round it. Roofs turn white, floors stay clear |
| Caves (`CAVES.md`) | No season under the ground, and no ice there: ice needs the open sky. A sinkhole is open, so its floor turns white |

## 12. Pictures, before anything is built

To the owner and to the second opinion on looks (§12.22), without a word in the picture. Each question from the ground and from the air. Until there is an answer the **bold** one is built.

| | Question | Variants |
|---|---|---|
| 1 | The edge of the snow, on a slope and on a whole range | **A: spot by spot, a narrow edge (1 °C, 67 blocks of height)**; B: a wide one (3 °C); C: whole blocks, one by one |
| 2 | Snow in a wood | A: on the tops only; **B: tops and a white rim**; C: half of every side too |
| 3 | A bare tree, alone against the sky and as a wood | **A: twigs painted on closed blocks**; B: twigs with holes, the sky through them; C: bare branches of wood |
| 4 | Autumn | A: one colour a species; **B: four colours, mixed**; C: the same, louder than real |
| 5 | Ice, on a lake and on a river that goes down | A: clear, dark water under it; **B: pale blue with cracks**; C: white, with patches of snow |

1 and 2 before step 1, 3 and 4 before step 2, 5 before step 3. If B wins at 3, the leaves of trees near him (to 48 blocks) go through the pass of the saplings, and the trunk keeps its faces inside the crown: 16 quads a
tree [C]. The rest of this design does not change.

## 13. Tests, and the mistake each one catches

Each is seen red once, with the defect beside it put in, in the PR of its step.

| Step | Test | Goes red when |
|--:|---|---|
| 1 | `a_year_is_smooth` (1,000 places, every ten seconds of two years: no cover moves more than 3%) | a jump at midsummer, at midwinter, at the change of the year or between two bands |
| 1 | `the_snow_line_follows_the_lapse_rate` (gate item 5: 1,000 slopes, 8 seeds; half cover within 2 blocks of `(t_sl + amp * cos - 300) * 100 / LAPSE + SEA_LEVEL`) | height or the swing is applied wrongly |
| 1 | `seasons_are_bit_identical` (a hash over a grid and a year, on three systems); `the_shader_is_the_rule` (4,096 places and dates drawn off screen, within 0.04 °C); `walking_keeps_the_map_right` (5,000 blocks each way) | a float got into the rule; the map lies half a texel off, a layer or a row is taken for another |
| 1 | `near_and_far_show_one_season` (goldens of the join: winter, and a day of change) | the far land has a formula of its own |
| 1 | `a_season_makes_nothing_again` (a year in 200 frames: 0 mesh jobs, 0 far patches, 2 maps) | the date got into a mesh or a tile |
| 1 | `no_season_is_todays_picture` (every golden there is); `the_three_states_show_one_picture` | the green state changes a pixel; the season jumps when he walks |
| 1 | `floors_pits_and_caves_stay_bare`, `roofs_and_the_ground_under_trees_turn_white` | the mask reads the wrong top |
| 2 | `every_tree_that_turns_is_bare_at_midwinter` (all climates, all eight moments); `a_tree_keeps_its_moment_at_every_distance` (blocks, model, boxes, square, far) | leaves jump from orange to green in spring; one of them hashes another place |
| 3 | `ice_that_looks_closed_carries` (100,000 places and dates, both kinds of water); `a_frozen_lake_is_walkable_in_winter_and_not_in_summer` (server and prediction) | the margin is swapped or too small; one of them asks another date |
| 3 | `water_that_flows_or_has_a_roof_does_not_freeze`, `a_swimmer_gets_out_of_closing_ice`, `a_hole_closes_after_a_day_and_no_water_moves`, `what_stands_on_ice_stays_in_spring` | ice where no sky is; a player shut in; the list forgets the hole, or the flow reads it as a drop; a season removes a block |
| 4 | `midsummer_knows_no_winter`; `desert_snow_comes_once_in_ten_to_twenty_years` (gate item 5), `the_tropics_almost_never_freeze` | the change of the year shows; the winter's number is halved: 4.1% [C] |
| 5 | `a_whole_tree_gives_about_three_saplings` (1,000 trees; a replay gives the same); `a_felled_tree_loses_its_crown_and_its_neighbour_keeps_his`, `every_shipped_tree_holds_its_own_leaves`, `placed_leaves_stay` | the dice are not the world's; the reach is short or long; old worlds lose their hedges |
| 6 | `growth_does_not_care_who_is_near`, `a_save_in_between_grows_the_same_tree`; `a_sapling_grows_only_in_season`, `no_room_means_the_next_season`, `time_ages_a_sapling` | the list hangs on what is loaded; the walk over the year counts winter; a tree cuts through a house |
| the start | `every_start_has_a_winter` (1,000 seeds, beside `every_spawn_is_temperate_on_1000_seeds`) | the bound is lost: 39% are left [C] |

New in `check-architecture.sh`, with a fixture each: a number of §4.3 written in a shader; a scene shader that shows a face without `season_look`.

## 14. Building it

One PR each, with its rows for `BENCHMARKS.md`. 2, 3 and 4 come after 1, in any order; 6 after 5; 7 last. Two machines: one takes 1, 2, 4, the other 5, 6, 3.

### 14.1 The steps

**Step 1. Snow, near and far.** *The largest risk, so the first.*
- **Sees:** `/time set winter`: snow from his feet to the horizon, where there is a winter (§11.1). In spring the edge climbs the mountains. Near and far in one PR, or a green circle lies in a white land.
- **First commit: count.** The bit `snow`, its rule, `geometry_census` on the game's land. Then the rule, the map, the shaders.
- **Files:** `world/src/worldgen/season.rs`, `app/src/season_map.rs`, `render/src/season.rs`, `shaders/season.wgsl` (new); `voxel/src/{voxel,mesh,registry}.rs`, `render/src/{materials,scene,far,trees}.rs`, all scene
  shaders; `app/src/day.rs`; `server/src/lib.rs` for `/time`; `PHASE3` §5 gets a line that points here.
- **After** `LIGHT.md` 1, 2 and 4. The rule, the map and the far land need only 1 and 2 and can be built ahead behind `--season`. `LIGHT.md` 5 gives the roofs; if that is not there yet, a top
  counts from the land as it was made, and floors inside a house turn white until it is.
- **Then** the rules of §10.

**Step 2. The year of the trees.** Sees: woods that turn, each tree its own colour, stand bare and get their leaves back, at every distance; grass that turns to straw. The bits `tree`, the pictures, the block
files, `trees.wgsl` (3 of the 4 free bits of an instance), `far_trees.wgsl`, `tree_tint`. After 1. The oak first; #364's species bring their own files. Straw is the picture of `BIOMES.md`'s dry grass: whichever comes first draws it.

**Step 3. Ice.** Sees: he walks over the lake, hacks a hole, builds a hut on it, and falls in when he ignores the gaps. `World::ice_at`, physics, the aim ray, mining, `water_open`, `water.wgsl`, two bits of the water vertex, two of a far water face (`PHASE3_ARCHITECTURE.md` §12.27.2). Being slippery is its last
commit, which can go out alone. After 1; the list of 5, or it brings the list.

**Step 4. Winters that differ** (#372). Sees: `/time add 16` a few times: the same valley with hardly any snow, and deep in it; one year the desert is white. `winter()` in `season.rs`, mixed in by `season_map.rs`, the gate's line. After 1.

**Step 5. Saplings and falling leaves** (#374). ***Needs nothing of the above and can start today.*** Sees: leaves drop saplings, he plants them, a felled tree loses its crown. `world/src/due.rs`, `render/src/props.rs` (new), `DropRule` with a chance, a
crossed `Shape`, `places` on an item, `grows_on` in the species file, save and hash. A golden of a sapling.

**Step 6. Growth** (#375). Sees: `/time add 3`, and his row of saplings is a wood. `grow_ticks`, the walk over the year, the room, the next season. After 5, `LIGHT.md` 2 and the first file of 1. If step 4 comes later, it works the moments of the list out again.

**Step 7. The sixteen pictures** (#371, gate item 6). Valley, pass, peak and lake, in the middle of each season, in the light of late morning. After 1 to 3 and the biomes' blocks (#365), so that he judges the final look. Gate items 5 and 6 get their
lines in `check-phase-gate.sh`; 6 passes on his word alone.

**Where one can stop:** after 1 there is a winter. After 5 wood no longer runs out. Each is whole.

### 14.2 What moves

- **Goldens**: none in step 1 to 6 but the new ones; without `--season` nothing changes. **Hashes**: the survival replay moves in step 5 (it fells a tree) and is pinned again, said in the PR.
- **The start** moves for every world made after it (§11.1), with its pins, in the step that raises the version. **Worlds that exist** load, have seasons at once and keep every block and their start. Their trees drop saplings and lose their leaves by the new rule.

### 14.3 What this changes in the issues

| Issue | It said | Now | Why |
|---|---|---|---|
| #361 | a world starts on the nearest temperate land | that has a winter | §11.1 |
| #367 | a new world starts on the first morning of spring | on the third: `START_TICKS` 393,750 | On the first two thirds of the starts lie in snow, on the second four in five have bare trees, on the third none [C]. The issue's own reason was that nobody should start in winter |
| #370 | snow under 0 °C from a humidity of 200, ice under -2 °C | 3 °C, 250 and less where it is cold, and 2 °C | Under 0 °C the valley of §2.1 is white for one day and not for four. A fixed need of humidity leaves the steppe bare (§4.4) |
| #370, #371 | windows of 64ths of a year, in the vertex, meshed again every year; bare leaves drawn as nothing; nothing to aim at in ice | a temperature, every frame and every tick (§5); the ray stops on ice | §5.6; else his block lands on the bed of the lake |
| #372 | two linked anomalies, new at the new year | one number, new at midsummer | Simpler, and the change cannot be seen |
| #374 | leaf decay | the same, worked out when the log goes and not leaf by leaf | One flood instead of one a leaf |
| #375 | one timer in ticks for saplings | one list for saplings, leaves and holes, in calendar time | One thing to save, hash and test; `/time` ages a wood |

## 15. Choices filled in

He left these open and asked for them to be filled in logically. All PROVISIONAL. Without another word: `SEASONS` in `worldgen/season.rs`.

| What we build | The other way | Where |
|---|---|---|
| Every world starts where winter brings snow, ice and bare trees | the nearest mild land, as now: then six worlds in ten start where it never snows | `Climate::is_temperate` |
| Snow lies under 3 °C: four days in the valley where you start | only under freezing: one day | `SEASONS` |
| Snow comes and goes in a quarter of an hour, spot by spot | in one moment | `SEASONS`, the width of a band |
| Snow is there to look at: it does not slow you down and you cannot dig it up | snow as a block, with snowballs | §4.4 |
| What you build turns white too, but a floor you dug stays bare | only nature turns white | `snow` in the mesher |
| A torch keeps the snow away round it | snow lies up to the torch | `SEASONS` |
| A wood turns yellow, orange, red and brown, each tree at its own moment, and stands bare for six days. In mild land it stays green | one colour; everywhere bare, or always green | the block files, `SEASONS` |
| A wood you planted yourself turns all at once, in one colour | each tree its own, which would have to be stored | `tree` in the mesher |
| Green grass turns to straw in the cold; the savanna's golden grass turns green in the wet half of the year | grass never changes | the block files |
| Lakes and slow rivers carry you a little after the snow comes, the sea only in cold land. Fast rivers stay open | the sea never freezes, or everything does | `SEASONS` |
| You can hack a hole in the ice, and after a day it has closed again | it stays open, or ice cannot be broken | `HOLE_TICKS`, `ICE_HARDNESS` |
| Ice is slippery | it walks like ground | `ICE_GRIP` in `physics.rs` |
| What you built on the ice hangs above the water in spring | it falls or breaks | §7 |
| One winter in twenty is strong and one in twenty mild, region by region | every winter the same | `SEASONS` |
| A desert is white once in some fourteen years: the cool ones more often, the hot ones never | every desert equally | `SEASONS` |
| A sapling is a tree after two to three days, and waits in winter | one day, or a whole season | `grow_ticks` in the species file |
| It needs room, not light; without room it tries again next season | it pushes through, or gives up | `server/src/lib.rs` |
| A whole tree gives about three saplings, a large tree no more than a small one | every leaf the same chance: 26 from a giant | the leaves' files |
| A felled tree loses its leaves in some forty seconds; leaves you placed stay | leaves stay for ever | `world/src/due.rs` |
| Your first morning is the third of spring: green, with white mountains | the first, mostly still in the snow | `START_TICKS` (#367) |
| Seasons can be switched off for a world | always on | game rule `seasons` |

## 16. Left out on purpose

- **Longer nights in winter**: the owner fixed a quarter of the day as dark. Cold and warmth for the player: §2.3, 7.
- **Falling snow, rain, wind**: weather is not in phase 3 (`ROADMAP.md`). Snow comes without a cloud until then.
- **Snow with a thickness, footprints, snowballs**: they need blocks; §5.6. **Leaves that whirl down or lie on the ground**: for later; nothing here is in their way.
- **Crops**, until he shapes them. They can use the list of §8.1 and the 6 °C as they are.
- **Woods that spread by themselves**: a world that changes where nobody is would have to be stored.
- **Lamps that melt ice**: the server works out no light until a rule asks for it (`LIGHT.md` §4.2), and this is no reason to begin.

## 17. Where this design is weakest

1. **The cost on the M3 is an estimate**, of the read in the vertex stage and of the second sample in the pixel, and that machine has 0 to 0.03 ms. There is a rule for it (§10), and step 1 is about nothing else.
2. **"Nothing on the days in between" holds for 30% of the year** round the middle start: from the third day of spring to the third of summer. The other days something changes on some slope within reach, and every vertex pays its read.
3. **A bare tree of closed blocks may look like a bush on a pole.** Only a picture can tell (§12, 3).
4. **A frozen river going down is drawn as a ramp where its water drops a block, and the rule has a step there.** Fast rivers stay open so that these are rare; picture 5 looks at one.
5. **The shares are from a sum**: the real noise of the climate and the coasts, but heights from a rough copy and a coarse search for the start. The tests of step 4 and of the start ask the real land. Nobody has looked at
   the default world's new start: some 13 to 21 km from today's [C].
6. **A grown or felled tree is an edit, and the coarse levels do not see edits**: from more than 160 blocks away a planted wood is not there and a felled one still is. That was so before; planting makes it show.
7. **One cover a quad.** On wide flat quads at levels 2 and 3 a neighbour can be some percent whiter for some minutes. Expected to be too little to see; the golden of a day of change looks for it.
