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

