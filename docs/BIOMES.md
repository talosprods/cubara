# Climate and biomes

**Status: the design to build from**, for block 3.6 (#360 to #365). The owner wants the open gaps filled logically, not asked
(`PHASE3_ARCHITECTURE.md` §12.22.9), so nothing here waits for an answer. A value he did not give is marked **PROVISIONAL**,
stands in one place, and is in the table of §16. He sees the result, and his word replaces ours.
Nothing of this document is built yet, except the two climate maps (§12.16 there).

**Labels on numbers.** [M] measured, with the place it is written down. [R] from this repository. [C] calculated for this design:
the climate's own noise done again in a small script (its hash gives the pinned values), over eight worlds of 524 km, on a rough
stand-in for the heights. Good for shares and sizes, not for a pin. [E] estimated: nobody has measured it.
"The M3" is the Apple M3 laptop, the machine with the least room. Walking is 5 blocks a second: 3 km in 10 minutes.

## 1. What the player sees

1. **Warm and cold, wet and dry lie scattered over the world.** There is no north and no equator. You walk a good hour through one
   kind of land, and within two and a quarter hours of the start you can have met eight of the ten [C].
2. **Height changes the land.** Every 100 blocks up it is a degree and a half colder. A valley full of jungle can have a mountain beside
   it with forest, then spruces, then meadow, then snow.
3. **The snow starts at another height everywhere.** In summer from about 500 blocks on a cool coast, 1,150 on a mild one, 2,000 far
   inland [C]. In winter it comes down.
4. **Behind a mountain range it is drier** than in front of it.
5. **You know the land by its ground**: grass, yellow dry grass, sand, the dark needle floor of the cold forest, mud, bare rock.
   A beach is sand, a river bed is gravel, a volcano is nearly black.
6. **You know the forest by its trees.** Six kinds, each with a shape of its own, and woods of trees thirty blocks high.
   One kind makes way for another over a walk of twenty minutes, never at a line.
7. **A desert is dry for hours, with an oasis now and then**: a pond with green round it. Nine places in ten have one within 10 km.
   A river that crosses the desert has a green strip along it that stops where the land rises.
8. **Now and then a flat delta**: wet meadows, mud, water, few trees, a wide view.
9. **It looks the same from afar.** From a peak you see the yellow of the desert behind the green of the forest, where they are.

Where two lands meet the ground changes from one block to the next, along a line with tongues and bays. No speckle.

## 2. What the owner said, and what follows from it

| His words | What follows |
|---|---|
| *"een soort koud/hydratatie population map moeten maken met randomheid"* | Two maps with their own randomness, warmth and humidity (§4.1). They exist |
| *"dan kunnen we dat combineren met de hoogte en daar de biomes en echte temperatuur uit afleiden"* | The real temperature is the warmth less the height (§4.2). The biome is read from the real temperature and the wetness, and from nothing else (§6) |
| *"warm en vochtig [...], maar wel hoog, wordt dan opeens koud en daardoor een andere biome"* | Height must count for much in this world, not for a little: 1.5 degrees in 100 blocks instead of 0.65 (§4.2) |
| *"dan heb je ook een wisselende ijshoogte denk ik"* | A snow line from the same sum, from the sea to 2,250 blocks (§4.3) |
| *"het hoeft ook niet consistent te zijn. wellicht kan je met de humidity meter wisselen tussen echt geen riveieren en veel breden wateren"* | The rivers and lakes (#569) read the same humidity, by name (§4.1). No rule asks for water everywhere |
| *"af en toe een oase in de woestijn. of een rivier zoals de nijl door een anders droog landschap. het mag best wel 10 kms zijn zonder goed water soms"* | An oasis so often that nine desert places in ten have one within 10 km (§9.1), and ground that is wetter beside water (§5) |
| *"een soort deltalandschap dat vlak is als nederland [...], maar denk het merendeel best flinke bergen of heuvels"* | #569 makes the flat land. Here it gets meadow, mud and few trees (§9.3) |
| *"een overdreven karikatuur versie van de huidige wereld biomes [...] grote bossen en bomen [...] geleidelijk van boomsoort wisselen naarmate je door het land gaat"* | Few kinds, each unmistakable. Large trees. The mix of trees changes over a belt (§6.3) |
| *"uitgestrekte hoogvlaktes met bergmeren enzo, wellicht zelfs boven een bomengrens"* | A tree line, and meadow above it (§6.2) |
| *"halfronden zie ik niet echt zitten"* | Nothing reads x or z except through noise (`there_are_no_hemispheres` holds it) |
| on the canyons' grass: *"het hoeft niet rommelig, maar vind die kleurlagen juist wel leuk staan"* | Clean fields of one colour with a clear edge (§6.3) |

## 3. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| Where do warmth and humidity come from? | `ClimateView::at(x, z)`, as built. One function, everyone reads it (§4.1) | It exists, in integers, on a lattice of 256 blocks [R] |
| How large is a climate zone? | Half of what is built: 20 km in one biome (over an hour) instead of 35 | From the start the cold plain lies 24 km away instead of 46, the desert 27 instead of 36 [C] |
| How cold does height make it? | One and a half degrees in 100 blocks, one constant (§4.2) | Of the land over 1,500 blocks 87% then lies above the trees and 51% is white in summer. With 0.65 it is 22% and 11% [C] |
| Summer and winter high up? | The same swing at every height. The term that lets it grow with height goes out | Every line on a mountain is then one division, and the seasons' formula stays as `SEASONS.md` §4.2 has it |
| Which biome? | The nearest of eight points in (temperature, wetness), and two rules at the tree line (§6) | A new biome is one file, as #362 asks |
| What makes ground wet? | The water beside it: near it the ground goes from the air's humidity to that of soaked ground (§5) | One rule gives the desert river's green strip, the oasis' ring, woods along a steppe river, and swamps |
| How do two biomes meet? | One line, bent by a slow noise. Only the trees mix (§6.3) | #362's jitter per column would speckle a belt of 1.5 km, not of 6 blocks [C] |
| What may a column wear? | One id, `SurfaceId`: a rule (bed, beach, steep rock, volcano) or a biome (§7) | One answer for blocks, coarse cells, far quads and trees (Rule 5) |
| How does the far terrain know? | The same id, 5 bits, in bits the face has left over (§10) | The face stays three words |
| How dense is a wood? | Up to four trees a chunk column, one a square of 8 x 8. Large crowns, not many (§8) | Today's one small oak a chunk column covers 8% of the ground at most [C] |
| How is a wood paid for? | From 512 blocks outward a square with a tree stands up as one block of leaves (§8.3) | Drawn as now a forest all round is 2 million triangles [C]. The whole far terrain at the gate's hill eye draws 147,000 [R `PHASE3` §9.14] |
| Oasis? | A dry lake that has a spring (§9.1) | The lakes already have a place, a shape and an id. Nothing new to draw |

## 4. The climate

### 4.1 Two maps, and one function for each thing

The maps are built (`crates/world/src/worldgen/climate.rs`, `PHASE3_ARCHITECTURE.md` §12.16): warmth and humidity, each three octaves of
noise on a bent grid, made at a point every 256 blocks, rounded once to an integer, and mixed in integers in between. Shares are read from
the noise's own quantiles, so they do not move with the scale: 15% of the land is polar, 20% tropical, 21% dry with the ranges' lee in [M, §12.16].

**One name for each quantity. Whoever needs it calls this, and never works it out again** (Rule 5):

| Quantity | The one function | Who reads it |
|---|---|---|
| Warmth: the year's mean at sea level, centi-°C | `Climate::t_sl` | evaporation of rivers and lakes (#569), everything below |
| Humidity of the air, per-mille | `Climate::wet` | rivers, lakes and basins (#569), snow (#371), the biome |
| **The real temperature**: the year's mean at height `y` | `Climate::t_at(y)` | the biome, the start of a world, the seasons (#370) |
| Half the difference between summer and winter | `Climate::amp` | the tree line, the seasons |
| The tropics' wet and dry season | `Climate::wet_amp` | the seasons |
| How far inland, in blocks | `Climate::inland`, new: the land field that `at_point` asks already, times 130,000 and at most 30,000 | beaches |
| How soaked the water beside it makes the ground | `Soaks::at`, in `worldgen/soak.rs` (§5) | the biome. Growth (#375) does not read it: a sapling asks for warmth, ground and room (`SEASONS.md` §8) |
| **What a column wears** | `WorldGen::surface_at(x, z)`, new (§7) | blocks, coarse cells, far quads, trees, the depth of the soil (#570) |

All but the last two hang on `ClimateView::at(x, z) -> Climate`. **The order never turns round**: the land makes the climate, land and climate
make the water, all three make the biome. So the climate reads no water, and nothing under `map/` reads `soak` or a biome.
`scripts/check-architecture.sh` holds the first today; it gains a block for the second, with its fixture.

**The scale is halved.** Four constants: `T_WAVELENGTH` 196,608 to **98,304**, `W_WAVELENGTH` 163,840 to **81,920**, `T_WARP_WAVELENGTH`
98,304 to **49,152**, `T_WARP_AMPLITUDE` 40,000 to **20,000**. PROVISIONAL.

| [C] | as built | **half, with §4.2** |
|---|--:|--:|
| Freezing line to freezing line, median | 74 km, 4 hours [M] | 37 km, 2 hours |
| Middle of all stretches walked in one biome (half of all ground lies in a longer one) | 35 km, 1 h 55 | **20 km, 1 h 10** |
| From a temperate start to the nearest jungle / desert / cold plain, median | 25 / 36 / 46 km | **22 / 27 / 24 km** |
| Kinds of land within 40 km of the start, of ten | 6.2 | **8.0** |

Why: *"10 kms"* is what the owner calls long. At the scale as built somebody who plays two hours sees two climates.
A stretch is still the 20 km #365 asks. A cold and a tropical land can come within 7 km of each other, in one place in thousands.

### 4.2 The real temperature

```rust
/// Centi-degrees colder for every 100 blocks above the sea. The only copy of this number.
pub const LAPSE: i32 = 150;                                    // was 65

pub fn t_at(&self, y: i32) -> i32 { self.t_sl - (LAPSE * (y - SEA_LEVEL)).div_euclid(100) }
```

- **One and a half degrees in 100 blocks.** PROVISIONAL. The real figure is 0.65 in 100 m, but our mountains are a third as high as the real
  ones. The owner wants height to turn a jungle *"opeens"* cold, so the whole range of climates has to fit in 3,300 blocks.
- **The swing is one map.** `at_point` adds `0.15 x height` to `amp` today. That goes out: `amp` is about 5 °C on a coast, 18 far inland,
  2 to 7 in the tropics, at every height.
- `map/water.rs` has a copy of the lapse rate of its own (`0.0065`, in `runoff`). It becomes `LAPSE` in #569's step, where the rivers move
  anyway. In `SEASONS.md` numbers move (its §2, §4.2 and §6) and no formula: it asks for `t_at` and `amp` by name.

### 4.3 The tree line and the snow line

The height above the sea where the warmest or the coldest time of the year crosses a limit `L`:

```
warmest:  h = (t_sl + amp - L) * 100 / LAPSE        L = 1,000: trees stop      L = 250: white all summer (SEASONS.md §4.3)
coldest:  h = (t_sl - amp - L) * 100 / LAPSE        L = 250: white in winter
```

| Warmth at sea level | Inland: trees to | white all summer from | white in winter from | On a coast: trees to | white all summer from | white in winter from |
|--:|--:|--:|--:|--:|--:|--:|
| -5 °C | 230 | 730 | the sea | no trees | the sea | the sea |
| 0 °C | 560 | 1,060 | the sea | no trees | 180 | the sea |
| 5 °C | 890 | 1,390 | the sea | 10 | 510 | the sea |
| 10 °C | 1,230 | 1,730 | the sea | 350 | 850 | 150 |
| 14.5 °C | 1,530 | 2,030 | the sea | 650 | 1,150 | 450 |
| 20 °C | 1,750 | 2,250 | 90 | 970 | 1,470 | 860 |
| 27 °C | 1,620 | 2,120 | 1,140 | 1,270 | 1,770 | 1,500 |

Blocks above the sea [C]; tops reach 2,000 to 3,300 (`PHASE3` §12.14). A mountain has forest, 500 blocks of meadow and rock, and white. One
degree warmer at its foot moves both lines 67 blocks. The snow itself is the seasons' (#371): this table is where its rule puts it.

### 4.4 The dry side of a range

As built, and it stays: the wind comes from `-x`, a place looks 32 km upwind on map level 0, and every four blocks that the highest ground there
stands above it take three per-mille of humidity, at most 600.

#361 asks that 80% of the crossings are drier behind than in front; measured is 67% [M]. That test measures the noise: with no shadow at all it
gives 26%, since the humidity changes by itself over 40 km. **It is replaced by one that asks the rule**: the same place with and without the
shadow term, 20 km behind a crest that stands 400 blocks over it, is at least 150 drier (or already under 150) in 95 of 100 crossings.
The strength of the shadow (`SHADOW_QUARTERS` 3) stays PROVISIONAL.

## 5. Wet ground

A desert river has a green strip, an oasis a green ring, a wet lowland a swamp. That is one rule (`worldgen/soak.rs`):

```
wetness = wet + soak * (ground - wet)
soak    = the most any water near gives:  1 - (d / reach)² - up / 10          (never under 0)
ground  = 1000, and up to 3 more for every per-mille of wet over 600          (what soaked ground holds: the more, the flatter the land lies)
```

- `d` is the distance to the water's edge, `up` how many blocks the ground stands over that water, both of the same river or lake.
- `reach` is 40 + 10 blocks for every block of half width; for a lake 64 + its radius. In air wetter than 700 per-mille it is up to 200 more, all of
  that from 900. At most 240: the lines within 256 blocks are known already (`river_ground::PAD`).
- **The edge has bays and tongues.** The noise of a land's patches moves it by up to a quarter of the reach: nothing at the water and at the end of the
  reach, most halfway. No noise of its own, so it costs nothing.
- Only water that is there counts: a wet line, a lake that is not dry. A dry bed wets nothing. The sea is salt and wets nothing, and neither does the
  lake of a closed basin.
- **What is over 1000 is only for flat land** (`worldgen/flats.rs`): whole where the land rises at most 1 in 50, nothing from 1 in 10. The rise is
  taken over 24 blocks to each of the four sides, the steepest counts, of the land before a river cut it; at points 24 blocks apart, and mixed between them, so
  it has no steps. A desert's strip and an oasis stay under 1000 and lie on any slope: this is what keeps a **swamp** off the hills, where its pools would lie
  like the steps of a rice field.
- Under water `soak` is 1.
- **It is the land as it was made.** Water a player leads somewhere, or takes away, changes no biome.

`PHASE3` §12.6 says "the larger of the humidity and the nearness of water". That gives the strip, but never a swamp: wet land is as wet already. The first
plan here was a sum, `wet + 600 - 600 * d / reach - 60 * up`. Drawn over the land of three worlds it was wrong at both ends: a desert's ground came to 660 at
the most, so its strip was straw with a single row of green, and a swamp was a seam of 60 blocks along a brook. **The mix gives both**, and the wider
reach in the wettest air makes a swamp a place: the reaches of the brooks of a wet lowland touch. What comes out, on level ground and going away from the
water [C]:

| Land | Beside the water | Further off |
|---|---|---|
| Desert (22 °C, 60) | green grass, to 87 blocks along a river 20 wide and 150 along one of 50 | dry grass, to 125 and 215 blocks; then sand |
| Grassland (12 °C, 380), steppe (9 °C, 200) | woods along the river | grass, dry grass |
| Giant forest (13 °C, 700) | the forest | the forest |
| The wettest forests (over 850), where they lie flat | swamp, some 200 blocks to each side of every brook | forest |
| Mountain brook | little: the ground rises faster than the water reaches | |

Every block the ground stands higher counts for a tenth: four blocks over the water a desert has no green any more, eight blocks over it only sand.

**A swamp has pools.** In the heart of its mud (`pools:` in `swamp.ron`, a third of the ground at most) a column's top block is water instead, one deep, but only
on **one step of the land in three** (heights that three divides), and only where none of the four columns beside it stands lower. Flat land still rises a block
every 25 or so: with water on every step a patch of mud was a stair of pools. So there is one level sheet in it, closed all round, with bare mud above and
below, and no water has to run. In the heart of three swamps 4, 10 and 13% was water [M]. It goes by the same question from a block, a chunk, a coarse cell and
a far quad up to 16 wide. **A stream does run**, and falls up to a block on its way past a pool that stands level. So a pool keeps three to eight blocks off a
river or a lake (`POOL_SHORE`): without that a row of single blocks stood on both sides of every brook, as a dam.

**How flat a swamp is** [M, 50,000 places in nine worlds]: half of it rises less than 1 block in 27, nine tenths less than 1 in 16. In each of three worlds asked
there is a place from which it goes on for 112, 128 and 160 blocks to every side, 99% of that ground within 1 block, and one more for every 20 blocks walked.
Wet land that keeps within 2 blocks over 100 was not found.

**Worked out** in four steps, each of which leaves most of the work out of the next:

1. **Which waters can reach a square** of 8 x 8 columns or more: their list is made once per job, when the first column asks. A river's line is cut in pieces of
   a few blocks; eight of them are asked as one stretch.
2. **A water that cannot win in that square goes out of its list**: another one gives more at every column of it, whichever way the noise bends the edge. A column
   beside a river then asks 5 to 14 waters of the 45 to 93 near by, and gets the same answer to the bit.
3. **A cell of 8 x 8 columns whose air cannot change its land** is settled at once, by the most and the least its columns can come to.
4. The rest go column by column, for the one water that gives the most. A coarse node keeps the land of a column it has asked.

Quads wider than 16 have no river in their ground yet (#355), but they do have its strip: they ask the river lines of their own map level, up to quads of 64 (some
8 km), and take the ground for what the river's bank would make of it. A river too narrow for a chain of such quads without a gap is left out, so a strip is
whole or not there. Wider quads show no wet ground: when those of 256 still did, a far patch took up to 450 ms longer.

## 6. From climate to biome

### 6.1 The nearest of eight

A biome file gives a point: a temperature and a wetness. A column takes the point nearest to its own, by

```
D = (t - point.t)^2 + 16 * (wetness - point.wet)^2          integers; equal: the first by name
```

One degree weighs as much as 25 per-mille of wetness. #362 has 100: then the temperature decides nearly alone and a desert reaches far into
the steppe. The points are in §7.1. No range, no table of cases, no order between biomes: a new biome is a new point.

### 6.2 Two rules where trees end

Trees need ten degrees in the warmest time of the year. Where `t_at(y) + amp < 1,000` there are none, and the column is

- **alpine meadow**, if trees would grow at this place at sea level: `t_sl + amp >= 1,000`;
- **tundra**, if they would not even there.

One rule for the far cold plain and for the mountain, and no height is written down anywhere.

### 6.3 Where two biomes meet

**The ground changes at one line, and the line is bent.** Before the nearest point is taken, two slow noises are added: up to 48 centi-°C to
the temperature and up to 12 per-mille to the wetness. Each has four octaves, of 1,024, 256, 64 and 24 blocks, that weigh 32, 16, 4 and 1: the first bends the
border, the second gives it bays and tongues, the last two an edge that is no ruler's from close by. PROVISIONAL.

- The border moves by 100 blocks in the middle, 400 in one place of ten, 1,070 in one of a hundred [C]. It gets tongues and bays, and now and
  then a loose patch: one of under 16 columns in some 20 km of border [C].
- **Tundra and alpine meadow** are parted by the warmth at the sea's level alone (§6.2): neither the height of the land nor the wetness moves that border, as they
  move all others. With the same bend for all it was the straightest of the sixteen pairs that meet often enough to measure: over 700 blocks its bays were 41 blocks deep in the middle of 67 places,
  against 99 for the others [M]. So the bend counts three times in that warmth (`BEND_SEA`), but what that adds goes no further than half of what the height of the
  land makes colder; now they are 93 [M]. Without that bound the belt of meadow between the last trees and the tundra was pinched to loose columns on land five to seven blocks
  above the sea. With it no bend shuts the belt, and none lies by the sea.
- **The air is mixed, not only the bend.** What a column's biome goes by is made at the points of an 8-block lattice: the climate, the fall with the height of the land, the
  bend, each rounded to a sixteenth of a centi-°C and of a per-mille. With the climate in whole centi-degrees and the land in whole blocks, as the rest of the
  world reads them, a border was a stair: one centi-degree is 20 blocks of level land, and one block up is one and a half, so it ran along ruler's lines.
- **The mix is exact.** A column gets of the four points round it so many 64ths, and nothing is rounded after it. Rounded there, the warmth and the wetness each
  jump at places of their own, and a border goes by both: it frayed into a dozen loose columns a kilometre [C].
- **The height is the land's**, before a river or a canyon is cut into it: a valley's floor belongs to the land round it, and no border climbs a river's bank. Rock,
  beds and beaches go by the ground as it is (§7.2).
- **No noise per column.** #362 asks for ±40 centi-°C by a column's own hash, and for a band of at most 6 blocks. Both cannot be: the warmth
  changes by about 5 centi-°C in 100 blocks, so that hash would speckle a belt of some 1,500 blocks, and the far terrain could not join its
  faces there.

**The trees mix over a belt.** How far a column is from the border, in centi-°C: `margin = (D2 - D1) / (2 * L)`, with `D1` and `D2` of the two
nearest points and `L` the distance between them. A square that could hold a tree (§8.1) follows the *second* biome with a chance that falls
from one half at the border to nothing at `margin = 240`. So its density and its kinds change together, over about 3 km on either side: twenty
minutes of walking from the last spruce to the first oak without one. Below a tree line the squares thin out over the last 160 blocks.

**As built** (`Biomes::among`). Below the line where trees end they thin out over 240 hundredths of a degree, 160 blocks up a slope or some three kilometres of
plain, to 15 in 100 of what the land has; over it the meadow's own low spruces stand, fewer and fewer, and 80 blocks up the last is gone. A quad wider than
16 asks for the middle of it, and with a draw of its own it follows one land or the other: so the far wood changes its colour over the belt as the near one
changes its trees.

**A chunk asks once.** The cells round the points are convex, and mixing stays between what it mixes. A chunk has 3 x 3 points of the lattice. If the extremes of
their air (coldest and warmest, driest and wettest) have one nearest point under every bend there can be, every column in the chunk has it, and nobody makes the
bend. Else the bend is made at the nine points and they are asked again; only where a border truly runs does each column ask. Of 4,224 chunks round 32 borders 3,465 ask
once, and 604 of the 759 others do hold two lands [M].

### 6.4 How much there is of each

| [C] | Of the land | The least in one of eight worlds | | Of the land | The least |
|---|--:|--:|---|--:|--:|
| Giant forest | 20% | 13% | Savanna | 8% | 5% |
| Grassland | 15% | 12% | Desert | 8% | 5% |
| Steppe | 13% | 10% | Rainforest | 7% | 4% |
| Taiga | 12% | 8% | Alpine meadow | 6% | 2% |
| Tundra | 10% | 6% | Swamp [M] | 2% | 1% |

7% of the land is white all summer. The swamp's share hangs on the rivers and on how flat the land by them lies: measured at 50,000 places in nine worlds it is
2.4%, between 0.9% and 5.0%, and it takes it from the giant forest and the rainforest.

## 7. The data

### 7.1 Ten files for nine biomes

`BiomeRegistry` in `cubara-voxel` loads `assets/biomes/*.ron` as the other registries do. The grassland has two files: the green one and the dry
one, the steppe #365 names.

```ron
// assets/biomes/savanna.ron
Biome(
    name:   "cubara:savanna",
    at:     Climate(t: 2600, wet: 420),          // or AboveTheTrees, or TooColdForTrees (§6.2)
    ground: (top: "cubara:savanna_grass", sub: "cubara:soil", sub_depth: 3),
    patch:  None,                                // or Some((block: "cubara:mud", share: 500))
    pools:  0,                                   // may be left out: how much of the ground is a pool in the heart of a patch (§5)
    bed:    "cubara:sand",                       // the ground under water
    trees:  (share: 35, groves: 120, mix: [("cubara:acacia", 1)]),   // of 1,000 squares of 8 x 8 (§8.1)
    by_water: Some((share: 260, groves: 200, mix: [("cubara:acacia", 2), ("cubara:oak", 1)])),   // may be left out: the trees by its rivers and ponds (§9.2)
)
```

| Biome | Point: °C, wetness | Top | Under it | Bed | Squares with a tree | Trees, by weight |
|---|---|---|---|---|--:|---|
| Tundra | too cold for trees | **lichen**, red heath in three tenths | soil 2 | gravel | 4 | spruce, low |
| Taiga | 0, 550 | **podzol**, four tenths moss | soil 3 | gravel | 700 | spruce 9, birch 1 |
| Giant forest | 13, 700 | **moss** with fallen leaves | soil 4 | gravel | 360 | oak 4, birch 1, giant 1 |
| Grassland | 12, 380 | grass | soil 4 | gravel | 20, in a grove 380 more | oak 3, birch 1 |
| Steppe | 7, 130 | **dry grass** | soil 2 | gravel | 2 | oak |
| Savanna | 26, 420 | **golden grass**, green in the wet half of the year (`SEASONS.md` §5.3) | soil 3 | sand | 35, in a group 120 more | acacia |
| Desert | 22, 60 | **sand** | sand 4 | sand | 0 | |
| Rainforest | 26, 850 | **full green grass** | soil 5 | gravel | 800 | jungle tree 14, giant 1 |
| Swamp | 16, 1,500 | grass, half **mud** | mud 3 | mud | 180 | oak 3, birch 2 |
| Alpine meadow | above the trees | **short grass**, flowers in three tenths | soil 1 | gravel | 60 | spruce, low, to 80 blocks over the line |

All numbers PROVISIONAL. Under `sub` comes the rock, which is not the biome's: `stone_at`, that comes with the canyons (#348), and the ores (#570).
`patch` has no noise of its own: it stands where the smaller octaves of the temperature's bend (§6.3: 256, 64 and 24 blocks, weighing 3, 3 and 1) are over the value
that gives its share, a table measured once (`PATCH_OVER`). One octave alone looked like a leopard's skin: spots of one size, evenly spread. So a patch is 20 to 150
blocks, with an edge like a border's, and lies three deep; a turf
as a patch (the taiga's moss) is that land's own ground, the turf over its soil, so that no step shows three green bands and no ground gets a second number. A turf that is no land's own (the tundra's red heath, the flowers above
the trees) lies over the soil of the land it patches, the same way. Five biomes use it, no more: clean fields are what the owner likes. The taiga's moss is
the giant forest's `forest_moss`: without it the cold wood's floor was one flat brown to the horizon.

### 7.2 Rules that go before the biome

`assets/worldgen/surfaces.ron`, the first that holds. Before all of them **a canyon says what it is** (`PHASE3_ARCHITECTURE.md` §12.21.13): what lies loose on
its own floor and the lush grass there are the same in every climate, and its bare wall is rock.

1. **Bed**: the column holds water. The biome's `bed`; but sand where the sea is at most 4 deep, so a beach goes on into the water.
2. **Beach**: the ground stands at the sea's level or one block above it, `inland < 1,500`, no step of 3 beside it, and it is no swamp.
   Sand, 3 deep; gravel where the year is colder than 2 °C.
3. **Rock**: the ground steps 3 blocks or more to one of its four neighbours (#359). Bare `stone_at`.
4. **Volcano**: on a cone of `VOLCANOES.md`, where the column record says `Cover::Bare` (its §5.1: the inner 0.55 of the radius, and patches out to 0.70).
   Bare `basalt` or `ash`, in every climate: a cone's slope never steps 2 and a hot land's tree line lies above its rim, so the cone itself has to say where it is
   bare, or a volcano in a jungle would be green. Where the cone's cover is the land's, the ground of the climate's biome lies on the basalt (#365), so a
   black top can stand on a foot of jungle. Snow lies on it as anywhere. Its lava's light is `LIGHT.md`'s.
5. The biome. A canyon's bench (`Cover::Bench`) wears the biome's top on bare rock, as §12.21.2 has it with grass.

### 7.3 What a column wears

```rust
// crates/world/src/worldgen/biome.rs
/// Which of the world's grounds a column wears, and which a far face names. Never saved. Under 32 (§10).
/// Every world has the first seven: 0 the land's own, 1 to 5 what lies loose on a canyon's floor, 6 its lush grass.
/// From 7 on a world with biomes has its own, worked out from the files at load.
pub struct SurfaceId(pub u8);

pub struct Surface { pub top: BlockId, pub sub: BlockId, pub sub_depth: u8 }

impl WorldGen {
    /// The one answer for a block, a coarse cell, a far quad and a tree. Once per column, never per voxel.
    pub fn surface_at(&self, x: i32, z: i32) -> SurfaceId;
}
```

- **One ground, one number.** A bed or a beach of sand or gravel is the sand or the gravel of a canyon's floor: the same block, three deep, the same number near
  and far. A ground that is one block all the way down reads as its surface layer that deep, under water too; only grass and soil have a soil layer.
- The table hangs in `WorldGen` as an `Arc<Surfaces>`, beside `maps`: built once from the registries, no global, no table in the `Copy`
  `TerrainBlocks` (#362 decision 5 says the same another way). The maps' climate comes with the job's tile (`WorldGen::over_tile`), as its rivers do.
- `layer_at` takes the depth from the surface (`sub_depth`) where it has `SOIL_DEPTH` today, and `material_at` the three blocks.
  `top_block`, `top_cover` and `ground_faces` get a `SurfaceId` where they have a `GroundLayer`. The rule which column a wide cell shows stays: `top_pick`.
- `World::over_test_land` keeps its one surface and its one oak, so the pictures that guard the drawing do not move (§13).

### 7.4 The blocks of the lands

16 x 16, drawn by `crates/render/examples/texture_art.rs` like the others. Colours are the mean, 0 to 255; the plain grass is (114, 146, 56),
soil (104, 68, 44), stone (126, 129, 136) [M].

**Every land has a ground of its own**, so that the ten are told apart at one glance, from a hill as from five kilometres: a wood's trees are not needed for it. The
grassland has the plain grass, which is the whole world's without biomes; the swamp shares it, and is known by its mud. Nothing in a picture stands out so much that it lies in rows, one a block, in a field of it.

| Block | Looks like | Digs like | Gives |
|---|---|---|---|
| `sand` | (219, 202, 148). Quiet: three or four faint wavy lines a shade darker, a few light grains. The same on all sides | soil: 45 ticks, by hand | itself |
| `gravel` | (134, 126, 116). Pebbles of 3 to 5 pixels in warm grey, light grey and two or three brown ones, dark gaps. Finer and warmer than cobble | 54 ticks, by hand | itself |
| `dry_grass` | the steppe. (172, 166, 92). Hay: short upright strokes, well away from the desert's sand, with a few blades still green | as grass | soil, as grass does |
| `savanna_grass` | (201, 165, 104). The same strokes in a pale golden straw, bright and warm | as grass | soil |
| `jungle_grass` | the rainforest. (57, 118, 44). A deep emerald, longer blades, little contrast from pixel to pixel: more of it flickered near by | as grass | soil |
| `forest_moss` | the giant forest. (81, 104, 49). Deep moss, short strokes every way, with a few fallen leaves in dull brown | as grass | soil |
| `tundra_lichen` | (147, 150, 110). A pale, greyish sage in a quiet mottle of two, late in summer | as grass | soil |
| `alpine_grass` | (126, 154, 58). Short, fresh mountain grass | as grass | soil |
| `tundra_heath` | (150, 76, 60). The tundra's patch: sprigs of a calm, russet berry red on dark stems, the sage ground showing between them, so that from near by it is low plants and no clay | as grass | soil |
| `alpine_flowers` | the meadow's patch: its grass with a few small flowers, white and yellow, in two loose clusters a tile. Only on top; the sides are the meadow's. In a drift one column of three has them, strewn by a hash of its place: on every block the one picture stood in rows | as grass | soil |
| `mud` | (74, 62, 53). Smooth and dark, greyer than soil, with flat short streaks where water stands, lighter and cooler. Not two or three large spots: in a field those were dots in rows | soil | itself |
| `podzol` | (98, 72, 50). A floor of needles: short crossing strokes in two dark browns, a rare green one. Darker and cooler than the orange brown of the first try. Sides: soil with a thin fringe of it | soil | soil |

**The turf hangs deep over its side**: 8 to 12 pixels of the top's colour, 8 to 13 of the rainforest's, over the soil. From below one sees more side than top, and with 4
pixels a hill of straw was brown, (131, 103, 59); now its side is (148, 136, 76) in the mean [M]. The far terrain's side colour is that mean, so it follows. Podzol keeps a
thin fringe, for needles are no turf.

**Mud is not the cracked mud of a canyon's floor** (#630): that is the bed of a pool that has dried, red brown (150, 98, 72) and full of cracks; a swamp is wet and dark. The
sand and the gravel are those of the canyons.

`basalt` and `ash` are not among them: the blocks, their pictures and their colours are `VOLCANOES.md`'s (its §5.1), and rule 4 reads them.

Each has an item of the same name (`PHASE2_ARCHITECTURE.md` §4.2). The five new trees add a log, leaves and planks each. A log makes four planks
in the colour of its own cut face and burns like oak: five recipes, five plank blocks that dig like the oak's. A recipe that asks for planks takes
every kind, mixed too: an item file may name a `group` ("cubara:planks", "cubara:logs"), and a recipe's key may name a group where it names an item now, as may what a
furnace takes (any log makes charcoal). So the bench,
the sticks and the wooden pick need no recipe of their own for each tree.

### 7.5 The six trees

```ron
// assets/structures/acacia.ron, one of its three forms
(
    share: 40, trunk: (6, 7), ragged: 350, grains: [31, 77, 250],
    bunches: [((5, 8, 2), (12, 2, 11)), ((4, 10, 2), (7, 1, 6)), ((-8, 4, -3), (8, 2, 7))],
    boughs:  [((0, 0, 0), (3, 3, 1)), ((0, -1, 0), (-3, 1, -1))],
),
```

| Tree | Tall, in blocks | Crown | Colours (bark; leaves) |
|---|---|---|---|
| **Oak** | 9 to 23 | round and wide (below) | as today; (54, 102, 44) |
| **Birch** | 13 to 24 | slim and loose: clouds on alternate sides of the stem under a round top, and twigs of leaves that hang two to five blocks down | white (224, 220, 210) with short dark dashes; fresh light green (112, 164, 80) |
| **Spruce** | 14 to 34 | skirts of needles from low on, each wider than the one over it; a tip of single blocks | mid brown scales (126, 97, 73); blue green (40, 80, 66) |
| **Acacia** | 11 to 18 | two or three flat plates, each on its own bough of a trunk that forks, together up to 20 wide | grey with furrows (142, 128, 112), cut face orange; olive (108, 134, 54) |
| **Jungle tree** | 19 to 38 | a wide round roof on boughs over a long bare trunk on roots; strands of leaves hang from it | grey brown with moss (156, 140, 110); deep full green (44, 114, 42) |
| **Giant** | 37 to 50, on **2 x 2** logs | a trunk bare for 18 to 24 blocks on wide roots; over it clouds of leaves one over the other under a round top, the lower ones on boughs | red brown with deep upright grooves (178, 116, 84); dark warm green (66, 100, 44) |

- A tree is **data**, as the oak of a wood is: a few forms of crown, each some bunches of leaves on a trunk of its own height, each form in three outlines.
  No shape stands in the code, so another tree is another file. All numbers PROVISIONAL.
- **Boughs and roots** are short lines of logs that belong to a crown. Without them an acacia's plates and a jungle tree's clouds float: leaves that
  hang beside a trunk need something to hang on. A bough's logs lie face to face, never corner to corner. They are a block of their own with bark all round
  (`*_bough`), since a log lies with its cut face up; it gives the log.
  What they add to a tree near by, its faces merged one kind of tree at a time outside the engine [C]: 13 to 28 logs and 98 to 182 triangles to an acacia of 380 to 702, 24 to 57 logs
  and 16 to 86 triangles to a jungle tree of 718 to 1,706, 48 to 87 logs and 40 to 68 triangles to a giant of 2,026 to 2,922. A birch is 206 to 586 triangles, a spruce 502 to 1,472.
- **A tip, and a strand that hangs free**, is a bunch one block wide. The rule that drops loose leaves takes two blocks off its end, so it is written two longer.
- **A birch's crown is closed** (`closed` in its file): what would be a window in a side of it, up to two cells wide, is filled, so a hole is only at
  its edge. Seen from the side two such windows were two eyes.
- A crown reaches 11 blocks at most, so a chunk asks the squares within that; a wide trunk turns about its own middle.
- **The barks are drawn light**: a trunk stands in the shade of its crown and shows a tenth of its texture's light there. As dark as real bark they were nearly
  black (measured: 3 to 11 in 100 of the light of the ground beside them).
- `density` goes out of the structure: how many there are is the biome's.
- Each kind has its sapling, by the oak's rules. None grows before #375.
- `grows_on` is a list since step 4: a sapling of the oak goes on the turf of every land and on podzol, on no rock, sand, gravel, mud or bare soil. In a world with
  biomes it is asked for saplings only; where the generator plants trees is the biome's.

**The oak of a wood, as built** (step 1: `assets/structures/forest_oak.ron`, `voxel/src/crowns.rs`). One round crown on one kind of trunk, a thousand times
over, was green drums on posts. So the oak of a wood is **seven forms of crown, each written down as a few balls of leaves**: small ones on trunks of 6 or 7,
larger ones on 8 to 12, and a giant on 15 to 17, three trees in a hundred and only in the heart of a wood. A trunk is as tall as its crown says. A form
stands there in **three outlines**, a block more or less here and there and never more than one; a tree is turned by quarters and has one of four greens. The
blocks and the models are grown from the same data, so another crown is another line in the file.

### 7.6 What grows on the ground

**Design only: nothing of this page is built, and the uses are proposals for the owner.** A land that has only its ground is bare from close by: nothing stands
at the height of a knee. Eight things, no more, so that he knows each by its outline.

| | Looks like | Stands | Use |
|---|---|---|---|
| **Tuft of grass** | seven blades, up to 10 pixels high, in the colour of the ground under it: green on grass, straw on dry grass | grass and dry grass, in thick and thin places | four make a bundle of thatch |
| **Fern** | eight leaves in a low star, 14 pixels wide, dark green | under trees, on podzol and grass | as the tuft |
| **Flower** | a stalk with one head of 4 pixels | open grass, in patches of one colour: white, yellow, blue or red | to plant where he likes; a colour for glass, one day |
| **Reed** | eight stalks, 20 to 28 pixels, some with a brown head | beside fresh water, at most one block above it, and in water one deep | thatch, the roof of `STRUCTURES.md` |
| **Dead bush** | six bare twigs, grey brown | sand, red sand, cracked mud, dry grass | a stick or two |
| **Cactus** | a ribbed column, two or three blocks high | desert, alone | a fence that pricks |
| **Boulder** | one to four blocks of the rock that lies under the land, in a heap | open and cold land, a canyon's floor | building stone without a mine |
| **Driftwood** | a bleached log, three to five blocks, lying along the water | beaches of a sea or a large lake | sticks and fuel on a coast without a tree |

**Two families, and neither asks for a second way of growing or drawing.**

- **What is as large as a block is a structure**: cactus, boulder and driftwood go into the land's `trees:` and stand on its squares of 8 x 8 (§8.1). A cactus is a
  trunk without a crown, a boulder a crown without a trunk, driftwood a trunk that lies. So they are solid, are dug as blocks, and are there at every level, by
  the code the trees have.
- **What is smaller is a plant**: the other five. Each is a block of `Shape::Cross`, as the sapling: in the cell on the ground, not solid, gone at one blow. The
  biome's file gets a list, `plants: [(block: "cubara:fern", share: 120)]`, and `surfaces.ron` one for a canyon's floor, which is the same in every land. A column
  holds a plant where its own hash is under the share, times 0 to 2 by the bend's two smallest octaves (§6.3): so there are thick and bare places, without a new
  noise. None in water (but the reed), beside a step of two, or in a trunk's cell. Only the blocks near by know of plants: no coarser level asks.

| How many in 1,000 columns | Tufts | Ferns | Flowers | Dead bushes | Squares in 1,000 with a boulder, a cactus |
|---|--:|--:|--:|--:|---|
| Grassland | 350 | | 25 | | 5 |
| Giant forest | 120 | 120 | 8 | | 10 |
| Taiga | 30 | 90 | | | 40 |
| Rainforest | 250 | 250 | 15 | | |
| Steppe | 250 | | | 4 | 15 |
| Savanna | 450 | | | 3 | 10 |
| Desert | | | | 6 | 8, 25 |
| Tundra | 120 | | | | 40 |
| Alpine meadow | 300 | | 60 | | 25 |
| Swamp | 200 | 60 | | | |
| A canyon's floor: lush; loose | 300; 0 | 100; 0 | 10; 0 | 0; 8 | 10; 40 |

Reeds: 400 in 1,000 of the columns that may hold one, 150 in a cold land. Driftwood: one square in 30 of a beach. All PROVISIONAL.

**How a plant is drawn.** Not as a picture with holes: a pixel that may still be thrown away takes from the M3 its way of never shading what is hidden, and a
sapling as it is drawn now is some hundreds of vertices. A plant is a small model of upright blades, each in one colour: a tuft 14 triangles, a fern 16, a flower 8,
a reed 16, a dead bush 12. One model a kind, an instance of 8 bytes a plant, one run a chunk, as the trees have it (`trees.rs`). Its hash turns it and makes it a
fifth higher or lower, so no two neighbours are alike.

- **Colour.** The foot of a tuft is the mean colour of its ground (the table of §10), its tips are a fifth lighter. So a plain has one colour, with its tufts and
  beyond them, and a tuft turns yellow when its ground does (`SEASONS.md` §5.3).
- **To 64 blocks, without a ring.** All stand up to 32 blocks. From there each sinks into the ground over 6 blocks, at a distance of its own hash; at 64 the
  last is gone. Flowers and reeds stand to 96: they are few, and a colour carries.
- **The ground under it stays.** To the mesher the cell is open: the same faces, merged as before, and no darker corner.
- **Light and shade.** The light of its own cell, sky and lamp, one value a plant. Every blade is shaded as a face that looks up, so a tuft is as bright as the
  ground it stands on, from whichever side he comes. The foot is 0.7 as bright as the tip. It casts no shadow.

**What it costs, counted by hand.** Up to 64 blocks, with the thinning, stand the plants of 7,500 columns (3,220 within 32 blocks and 4,290 beyond) [C]. A view
60 degrees high is 91 wide: with the chunks at its edges a third of them, 2,500.

| Eye | Plants in view | Triangles | On the M3, at most 2.2 ns each (§8.3) |
|---|--:|--:|--:|
| On a plain (grassland) | 940 | 12,800 | 0.03 ms |
| In a savanna, the thickest grass | 1,130 | 15,800 | 0.03 ms |
| In a giant forest | 620 | 9,200 | 0.02 ms |
| In a rainforest, the most | 1,290 | 19,100 | 0.04 ms |
| The wood eye, looking level | 0 | 0 | 0: the ground is over 50 blocks under it, so 250 plants are left, all below the picture |

Beside that some 30 runs to go through on the processor (3 µs [E]), 0.1 MB on the card, and 3 µs a chunk at the surface for the hashes [E]. A chunk with over 16
kinds of block takes 32 KB for 16: so no land has more than four kinds of plant. **The bar: 0.05 ms at every eye on the M3**, on and off by turns. Over it
go in turn: 48 blocks for 64, five blades for seven, half the tufts.

**In the hand.** A block can be put where a plant stands, and the plant is gone: else a field cannot be built on. He hits a plant only by its own outline, not by its whole
cell, so the ground behind it can be dug. It falls when its ground goes, as a sapling does, and flowing water takes it. Nothing grows back or spreads.

| Test | Goes red when |
|---|---|
| `a_plant_stands_on_its_ground` (100 chunks in every land) | a fern in sand, a reed on dry land, a flower inside a trunk |
| `every_land_has_its_plants` (the table, to a tenth, on a square kilometre) | a list is not read, or the thick places change the sum |
| `a_plant_is_the_same_from_every_question` (its chunk, one block, the chunk beside it) | a tuft is there for the eye and not for the hand |
| `plants_change_no_face` (100 chunks meshed with and without, to the bit) | a plant hides or darkens the ground |
| `a_field_ends_without_a_ring` (a plant's height against its distance: no step, nothing at 64) | grass jumps up as he walks |
| `a_plant_gives_way`, `a_plant_falls_with_its_ground` | a field cannot be built on; grass hangs in the air |
| Golden pictures: `eight_plants` beside a player, `a_plain_from_the_ground`, `a_wood_floor` | an outline or a colour changes |

In this order, each a step that can be seen: tufts and ferns; boulders, cactus and dead bushes; reeds, driftwood and flowers.

## 8. Trees

### 8.1 Where they stand

**The ground is divided in squares of 8 x 8, and a square holds one tree or none.** So at most four trees a chunk column. A chunk asks the 4 x 4
squares that can reach it (it asks 3 x 3 chunk columns now).

1. One hash of the seed and the square gives the place of the trunk in the middle 6 x 6 of the square, the draw and the kind; a second one its look: its
   crown, which way it is turned, its green, and how tall it is within what its crown says (§7.5). Trunks are at least 3 apart.
2. The square follows the biome of its trunk's column, or near a border now and then the one across it (§6.3). So a walk from a taiga into a giant forest
   shows spruces, spruces with an oak between, half and half, oaks with a spruce, over 6 km. **It asks what the ground there asks, water and all** (§5,
   `WorldGen::water_over`): a swamp has its own trees, and a tree by a river is the same one from its block, its chunk, a coarse node and a far patch.
   Only a square whose draw leaves room for a tree asks it.
3. It holds a tree if the draw is under `share * grove / 1000`. `grove` is a slow noise from 0 to 2,000, of 256 and 64 blocks: a forest has
   clearings. **Open land may have `groves` too**: over the thickest tenth of that noise, in places some 200 blocks wide, so many more of its 1,000
   squares hold one. So a meadow has small woods with lone trees between them, and a savanna groups of acacias, never a wood; nor do the trees along a dry land's river make one (§9.2).
4. The kind goes by the weights, and how large it is by where it stands (`Stature`): in the thick of a wood every crown of its kind, at its edge only the small ones, over
   the tree line the smallest. **Alone in open land** (a land with under 200 in 1,000) it is broad, and now and then the largest there is: a lone oak in a meadow
   is one of the wood's own, not the small one of today.
5. As now: not where a cave opened the ground or water stands, and only on a block of `grows_on`. New: not where the ground steps 2 or more (#359); and in a
   canyon only on its lush floor, not on a ledge of its wall or on what lies loose under it (`wood::grows_on`).

Seen from above the crowns cover about 45% of the giant forest (**as built 45%**), 55% of the jungle, 30% of the taiga, 3% of the savanna [C]. From inside a trunk
stands every ten steps. Today's oak wood is one tree in 48 squares.

### 8.2 Near, and in open land: as now

Blocks to 160 blocks, models to 1,024, three boxes beyond, a tint after that (`PHASE3` §9.7, §9.16). What changes: a model for each kind and
height, and a tint for each surface (§10) instead of a loop over at most eight trunk heights. The coarsest patch that carries trees one by one stays
today's (`far_trees::tree_level`), so a lone giant fades out at 2 to 4 km and not at 10.

### 8.3 A wood: from 512 blocks the square stands up

Drawn that way a wood cannot be paid for:

| In view, a giant forest all round, 1920 x 1080 [C] | Trees | Triangles, as trees are drawn now | **with this rule** |
|---|--:|--:|--:|
| to 160 blocks: blocks | 230 | 69,000 | 69,000 |
| 160 to 288, level 1: models | 520 | 156,000 | 156,000 |
| 288 to 512, level 2: models; **now three boxes** | 1,620 | 486,000 | **26,000** |
| 512 to 1,024, level 3: silhouettes; **now squares** | 7,110 | 1,280,000 | **43,000** |
| Today, one tree in 48 squares, all of it together | 300 | 39,000 | |

A wood is a place whose share, grove counted in, is at least 200 in 1,000. In a wood:

1. **Level 2 draws a tree as three boxes**, the ones the far trees are made of: 16 triangles, all facing the eye, and the same outline but for a block at
   the corners.
2. **From level 3 on, a square that holds a tree is drawn as ground that reaches to the top of its crown, made of its leaves.** A cell of level 3 is one
   square. That is one change in one function, the top of a cell (`cell_top`), and everything that is made for hills then works for a wood: merging, morph, the
   late cover, the far terrain. The ground under it is not drawn at all. Below the crown its sides are leaves in deep shade.
3. **A far quad of 16 looks at its four squares**: as high as the mean of their trees where two or more hold one, else ground. **Wider quads read the wood's
   share** (300 or more: they stand up, at the mean height of its kinds, in the mixed colour of its leaves). Not the draws, or one in eight would drop to the
   ground by chance. So beyond two kilometres a forest costs what a hill costs, and nobody ever lists millions of trees.

It is the same tree everywhere, with its own height and colour, and a tree outside a wood stays a tree. **No tree jumps**: trees of levels 1 and 2 move with the
ground under them already, by the morph's factor (`trees.wgsl`). The same factor now also takes every corner of a tree to its place in the next form: a round
crown to its boxes, the boxes to the square. At a ring both forms are one.

In the middle of a forest a frame of 1.0 ms becomes 1.35 to 1.5 ms on the M3 [E: 170,000 more triangles that face the eye at 1.6 to 2.2 ns and
93,000 that do not at 1.0 ns, its costs of `PHASE3` §9.8]. **This is the largest risk of this document, so it is built and measured first**
(step 1), with oaks alone. The levers, in this order: the three boxes from 160 blocks (that alone gives 1.2 to 1.25 ms [E]); fewer triangles a crown;
fewer trees.

**As built** (step 1, #364). The first two levers are in, the third is not.

- **Boxes from level 1 on**, in the leaves' own texture, as many as the outline of the crown asks (`Crown::boxes_within`): with its trunk a tree is some 50
  **A spruce's near boxes are a fir**, to 288 four bands of a skirt and a notch narrowing to the tip, further out a cone of
  5 steps: sought box by box its skirts were plates a block thick round a post, the plates were lost to sight and a band of
  square towers stood between the pointed spruces near by and far off. To 288 some 41 faces where there were 48, up to 30
  hundredths off its outline; further out some 26, up to 37 (measured; the lone slope was judged by eye).
  **Within 12 hundredths near by are oak, acacia and birch**; a giant is up to 17, a jungle tree up to 23, and more boxes
  would be faces on every far tree [M]. All other kinds are within 25 further out.
  **A wall of leaves in a wood's shade takes no corner shade** (`leaf_ao`): with it a row of a crown that lies deeper than
  those over and under it was a black slit.
- **A far wood of spruces is darker than its needles** (`far_colour: 82`, PROVISIONAL): a square lies in the open light and a near spruce shades itself.
  triangles at level 1 and some 30 at level 2, and no tree is drawn as a model of its blocks.
- **Fewer triangles a crown.** Two thirds of the first version's were small faces: every leaf had its own light and its own shade in the corners, so
  nothing merged. A leaf now has one shade a face, by how deep it sits (`leaf_ao`), and one of two lights: in the open, or under other leaves (`leaf_light`). And
  a crown is ragged by tufts of two blocks, not by crumbs of one.
- **A crown's boxes are lit alike**: each face that way as open and as much in daylight as the crown's own faces are that way in the mean. Box by box,
  two sets of boxes of one crown differed by 2.6 of 255 at 288. **Their tops go a step toward the next form** (`TOPS_OPEN`, PROVISIONAL): a top in blocks
  is a stair that shades itself, about 0.83 of the square's open top in the mean; the boxes to 288 go a quarter of the way from there to the open sky
  (about 0.87), those to 512 half of it (about 0.91), and the square is 1. The three brightnesses are of the shade in the corners alone and are rough.
- **The shade under the crowns** (`under_a_roof`, `wood_shade.rs`). Under three leaves or more the ground lies in the shade, as light at the trunk as at the
  edge of the crown, with the sun on it wherever there are fewer over it. By the rule of `LIGHT.md` alone it was full daylight or, between the trunks, a black
  cellar. It is a rule of the picture, not of the world: no animal and no crop reads it. **The leaves let that daylight down to the land** (`drawn_light`), or to the
  first block in its way, however tall the trees are: light that loses a level a block goes out 14 blocks under the top of a crown, which will do for an oak, and the
  floor of a rainforest and the feet of the giants were black. So a house under the giants has light at its windows and none under its roof, and so has one
  that stands where the trees were felled. Levels 1 and 2 give their ground the mean of the same shade, so nothing jumps at a ring; under standing squares no
  ground is drawn. A felled tree leaves none. Where standing squares end at a node that draws trees, their side is the side they have everywhere: a level of
  light less a block, as rock has it there, was a black hole in a green hillside. The cells inside a standing square have the shade too: to the coarse levels'
  light they were a cellar, and the slope beside a square had soot in its corners.
- **A row of level 3 keeps its ground.** A stored row there is four blocks and holds one block. The row with the ground's top in it holds the ground, and
  the wood over that top is kept beside it, as the water over a column is (`AnisoChunk::with_stands`). Handed to the wood whole, it took up to three rows of the
  ground with it, and a side of a hill showed trunk where it has soil.
- **A wood's own colours**: the four greens, a lighter bark, a floor of moss, and a tile of leaves without the lattice that the lone oak's shows by the hundred.
- **A tree does not bend into its next form.** The game changes level by dissolving one form into the other, each at its own height. The morph above ("no tree
  jumps") is for `--transition morph` alone: there a tree moves with its ground, and its form changes at the ring.
- At the rings of 288 and 512 a tree and its next form differ by at most 1.9 and 6.3 of 255 in colour, on the same ground.
- **A lone tree far away has the crown it has near by** (#365). Past the voxel rings a tree is at most three boxes, and each of the 21 forms of crown has boxes of its
  own on the graphics card, which has room for 32 (`far_trees.rs`, `MAX_FORMS`; a 33rd stops the game where they are handed over, not in the picture). Until then the
  shader had room for eight: birches, giants and spruces were missing beyond a kilometre, and nothing said so. Every tree is held against the view by the width
  of its own crown (`StandIn::wide`): by the oak's a giant at the edge of the screen would come and go.
- **Of a tree model only the faces toward the eye are handed over**, and its haze is worked out at the corners of its faces, not at every pixel (#365, `PHASE3` §9.7).

| Triangles in view from the wood eye (40 blocks up, the mean of ten directions), on the land with the mountains | No wood | A wood: land + leaves + trunks | More |
|---|--:|--:|--:|
| to 160 blocks: blocks | 52,822 | 72,186 + 109,389 + 11,882 | 140,635 |
| 160 to 288, level 1: boxes | 66,279 | 74,560 + 48,655 | 56,936 |
| 288 to 512, level 2: fewer boxes | 96,163 | 96,541 + 81,406 | 81,784 |
| 512 to 1,024, level 3: squares that stand up | 171,329 | 48,383 + 95,785 | −27,161 |
| **All of it** | **386,593** | **638,787**, for 3,588 trees and the squares | **252,194** |

The rule above allowed some 255,000 more. (Before the mountains this eye stood elsewhere: 316,302 and 514,957, 198,655 more.) The frame's time is measured on the laptops and the M3 (`--bench wood`, the row in `BENCHMARKS.md`).

## 9. Special places

### 9.1 The oasis

A desert has dry lakes: the lakes of #353 are chosen without the climate, and where nothing flows in they are flat bare ground with a place, an
outline and an id (`Lake { dry: true, .. }`). **An oasis is a dry lake with a spring** (`map/lakes.rs`): in dry land (`wet < 250`), of map level 2 (a pond
35 to 170 blocks long), and `id % SPRING == 0`. It keeps its water at the lake's own level, its place and its id. The water beside it does the rest (§5): a
ring of green, dry grass, sand. In a cold dry land it is a pond with a few woods round it.

How many: *"10 kms zonder goed water soms"* is read as nine desert places in ten with an oasis, a lake or a river of 8 blocks wide within 10 km. Measured at
174 desert places in eight worlds [M]: 70% without a spring, 93% with one dry pond in five an oasis; the nearest oasis then lies at 6 km in the middle, and
one place in five has none within 10 km. (Streams of 2 to 8 wide are left out of the count: with them it is 97% without any oasis, half of the places within
2.7 km of one.) So `SPRING` is 5. PROVISIONAL.

Round the pond stands a small dense grove: the trees of a desert's river (§9.2), and by a pond or a lake `groves` counts whatever the grove's noise says. So every
oasis has its trees: 42 in 100 squares within 16 blocks of the shore hold one [M, six ponds].

### 9.2 The river through dry land

Whether a river lives through a desert is #569's: it loses water by the kilometre, and a large one arrives. Its strip is §5. With the climate at
half scale (§4.1) a river of 200 km meets a dry land more often than before. Where it has lost its water the bed goes on, and the strip ends.

**Its trees are named in the file of the dry land** (`by_water`, §7.1). By the rule of §5 the ground there is that of a wetter land, beside a hot desert's river of a
rainforest: with that land's trees a wall of jungle stood on a strip of 50 blocks. The desert, the savanna and the steppe name what stands along water in dry land: acacias
and low broad oaks, by the steppe birches and oaks. `share` is what stands at the water's edge. It thins out with the square of how wet the ground is and is the dry
land's own where that is under 300 of 1,000. On sand stands nothing. Measured along a desert's river [M, eight places]: 20 in 100 squares hold a tree
within 16 blocks of the water, 9 farther off, none on the sand. A land without `by_water` leaves its rivers the trees of the ground there: a grassland its wood, a forest its swamp.

**From afar each of them stays a tree**, however close they stand (`open` in `wood.rs`). A wood's squares stand up from 512 blocks on (§8.3): the acacias along a
brook were a dark hedge there, and fell apart into trees as one came near.

### 9.3 The flat delta

#569 makes the plain flat within some kilometres of a large mouth in wet land. It gives that as one number of the place, 0 to 1,000 (`delta_at`).
Here it does one thing: the share of trees is lowered by nine tenths of it. The ground follows by itself: low, wet, so grass with mud at the
water. That gives the wide wet meadow. A delta is no biome (#365), it has no block of its own. **Not built**: nothing gives `delta_at` yet, so this part of step 6 waits
for #569's plain.

## 10. The far terrain wears the same

- **One set of rules.** A far quad reads columns for its top already: all of them up to quads of 8, 16 a quad beyond (`top_cover`). Each of these is
  asked by the rules of §7.2. There is no second rule for far away.
- **Which one shows.** Up to quads of 16 the picked column's, as in the voxel cell beside it (`top_pick`). Wider: the ground most of them have (equal: the
  lower id), and bare rock goes into the share of stone a face carries already (`mix`). So a range turns greyer as it gets steeper,
  and no quad of 100 blocks stands out as a speck.
- **A land with patches** (§7.1) wears them one by one up to quads of 16. A wider quad holds several, so it wears one ground in the mean of both colours by their
  share (`Surface::mixed`): the tundra goes over into its own far colour, and no quad flickers between grass and gravel.
- **A quad wider than 16 asks once.** Its climate and its biome are those of its middle; no border is narrower than such a quad. Its columns are asked only
  what they are, not what lies beside them: how much of the quad is bare rock its own fall says, the difference between the tops of the quads on both sides
  of it (`WorldGen::bare_rock`). That is for its top: a line drawn through what the voxels bare under the steepest dry quads of three worlds (`what_a_slope_bares` prints
  it), from a fall of 0.65 blocks a block to one tenth at 1.65. PROVISIONAL: such falls are rare in today's land, and new land draws the line again. Its walls get
  no share for the fall: they show the risers of the columns sampled in the quads on both sides of the wall, cliffs and all (`PHASE3_ARCHITECTURE.md` §9).
- **Room for the id.** A face stays three words. In the second word `top` goes from 18 to 14 bits (-8,192 to 8,191; the world spans -6,500 to
  4,096) and `rise` from 14 to 13 (8,191; a taller wall is two faces). That frees **5 bits: 32 surfaces**. Spoken for: 25, namely the seven every world has (§7.3; sand and gravel for beds
  and beaches are among them), ten biomes, mud, the heath and the flowers, four lands with their patches mixed in, and bare rock. Of the seven that
  are free, four are kept so: for a volcano's dark ground and for what a later land may need. Leaves take none, for the woods have a table of their
  own (below). Bare rock has a number in the generator's table that no face names: rock and volcano are the face's kind (`PHASE3_ARCHITECTURE.md` §12.27.2). The
  table refuses the 33rd.
- **Colours.** `far.wgsl` has one set of four colours for the whole world (top, side, soil, stone). Top, side and soil become a table of 32 rows,
  1.5 KB (the stone stays the face's kind of rock), read in the vertex stage where the four are read now. The pixel stage reads no uniform: that cost the M3 a quarter of its frames once (`BENCHMARKS.md` ⁶⁰).
- **The climate of a patch** is one `ClimateView`. Its points are the columns' own, 256 blocks apart, up to quads of 128; two quads apart beyond: at most
  some 20 x 20 points. The rain shadow goes by heights four points apart, near and far (`ClimateRules::relief`): reading them is nearly all a view costs.
- **Wet ground is where it is near by** (§5). Up to quads of 16 a far column is the near one, river and all. A wider quad asks the river lines of its own map
  level for the soak at its middle, up to quads of 64, which go on to some 8 km: so the green strip through a desert stands on its river from 5 km as from 500
  blocks. What makes a swamp are the brooks of map level 3, which wider quads do not have: where the air is wet enough for one, quads of 64 ask for those. Beyond
  that a strip is the sand round it and a swamp the forest. The trees on it ask the same: of 624 trees by the water 622 stand there in a patch of quads of 32 or 64 too, among
  727 [M].
- **Trees that are no longer drawn one by one** tint the ground by one mix of kinds, that of all lands without a wood (`weights_in_the_open`), as much as trees stand on it.
  By each surface's own mix was the plan; the tint is a few hundredths of a far top, and nobody sees which tree it is of. A wood is not tinted: it stands there in its leaves (§8.3).
- **The colours of the woods** are a table beside the grounds' (`far_wood::row_of`): six kinds of tree with four greens and the dark under their crowns, and one row a land, the mean of its
  own mix, the trees by the water of the dry lands (§9.2) after those. They are no surfaces, so they take none of the 32.

## 11. Cost

| What | Today, on the M3 | It may cost | First measured in |
|---|---|---|---|
| A chunk that holds the surface | 0.05 ms [M] | 5 µs more for its ground (one question; 256 columns at 20 ns where a border runs), 5 for its trees (16 squares at 0.3 µs) [E] | steps 3 and 1, `--bench worldgen` |
| The climate under a chunk | 17 µs if a lone chunk makes its own [M, §12.16] | nearly nothing: squares of 4,096 blocks are kept, 17 x 17 points, 0.43 ms once, 4.6 KB each, 64 at most. An accelerator, never a source (`PHASE3` §3) | step 2 |
| A node of level 2 | 0.73 to 0.87 ms [M] | 2% more for its ground, 30 µs for its 100 squares of trees; level 3 has 324 squares, 0.1 ms [E] | steps 3 and 1 |
| A level-0 job in a wood: ground, blocks, mesh | 1.3 ms on plain land, 2.9 along a river [M, §12.21.7] | a quarter more [E] | step 1 |
| A far patch | 17 to 220 ms on the Windows laptop [M] | 1.7 ms more for its climate; 1.2 ms for the squares of a wood, at quads of 16 only [E] | steps 3 and 1 |
| The far terrain on the GPU | | 0.03 ms at the flight eye (#363) | step 3 |
| A frame in a forest | | 0.35 to 0.5 ms more [E, §8.3] | step 1 |
| Memory; a tick of the server | | 0.3 MB of climate, 2 KB of colours, no surface is kept; nothing a tick | step 2 |

**What a wood costs the workers now**, without its trees / with them (times), in ms, one thread of GitHub's Linux, the fastest of three, run twice and
by turns with the code before. "Without" is the same land with the game's lone oaks. A level 0 to 2 entry is a column of chunks (16, 32 and 64 blocks wide), its jobs
sharing what they work out as in the game; a far entry is a whole patch of quads of that many blocks, the maps already made. Machines differ: read the factor.

| | Level 0 | Level 1 | Level 2 | Quads of 8 | 16 | 32 | 64 |
|---|--:|--:|--:|--:|--:|--:|--:|
| Rainforest | 0.85 / 1.25 (1.47) | 1.94 / 2.22 (1.14) | 4.49 / 5.06 (1.13) | 32 / 33 (1.04) | 54 / 58 (1.07) | 168 / 171 (1.02) | 83 / 93 (1.13) |
| Giant forest | 1.42 / 2.08 (1.46) | 6.99 / 8.76 (1.25) | 10.83 / 12.40 (1.14) | 97 / 98 (1.02) | 145 / 152 (1.05) | 257 / 261 (1.02) | 76 / 93 (1.24) |
| Taiga | 1.08 / 1.44 (1.33) | 3.33 / 3.74 (1.12) | 7.77 / 8.53 (1.10) | 83 / 84 (1.02) | 140 / 145 (1.03) | 360 / 368 (1.02) | 83 / 111 (1.34) |
| Grassland | 2.14 / 2.39 (1.12) | 17.93 / 22.19 (1.24) | 30.54 / 32.33 (1.06) | 124 / 126 (1.02) | 173 / 178 (1.03) | 200 / 206 (1.03) | 82 / 99 (1.21) |
| Savanna | 0.98 / 1.09 (1.11) | 2.45 / 2.63 (1.07) | 5.45 / 5.89 (1.08) | 52 / 53 (1.02) | 105 / 107 (1.03) | 185 / 190 (1.03) | 75 / 92 (1.22) |

The aim of 1.5 at level 0 is met. Quads of 64 are above the 1.15 that was aimed at in four of five: the bare ground under them became twice as cheap. What was done,
with the same blocks and pictures out of it:

- A far patch asks of a whole quad which lands can stand in it, and of a single square only where that leaves it open. Where water may wet the quad, its ground may be as wet as
  water makes any: the lands of that wetter air count too, and the trees a dry land has by its water (§9.2), or a river's would be gone from afar.
- It works out the air once a quad from its own view, and a wide quad keeps the columns and fits it has asked for.
- A world keeps the trees its jobs have worked out, by chunk column, and a chunk is made with its trees in one pass.
- A chunk is worked out once, for the job that draws it and for its neighbours' light.
- The mesher passes over rows of like cells, shades a face from a table and reads a chunk a word at a time; the ways through a node are flooded by rows.

**What wet ground adds to a far patch with its trees**, in ms, without / with the wet ground (times). One machine of GitHub (Linux), the two by turns, twice,
fastest of three, two patches a place (the last three: dry land full of rivers, and a swamp).

| | Quads of 16 | 32 | 64 |
|---|--:|--:|--:|
| Rainforest | 51 / 53 (1.04) | 146 / 156 (1.07) | 83 / 92 (1.11) |
| Giant forest | 123 / 129 (1.04) | 217 / 232 (1.07) | 84 / 92 (1.10) |
| Taiga | 118 / 141 (1.19) | 301 / 384 (1.27) | 100 / 345 (3.46) |
| Grassland | 146 / 162 (1.11) | 178 / 179 (1.00) | 87 / 90 (1.03) |
| Savanna | 93 / 97 (1.05) | 167 / 171 (1.03) | 87 / 87 (1.00) |
| Rivers in a desert | 101 / 111 (1.10) | 184 / 196 (1.07) | 89 / 94 (1.05) |
| Rivers in a savanna | 116 / 129 (1.11) | 171 / 181 (1.05) | 136 / 148 (1.08) |
| A swamp | 315 / 397 (1.26) | 256 / 313 (1.22) | 89 / 303 (3.40) |

The two large ones are the ground, not the trees: without its trees the same patch goes from 75 to 322 ms in the taiga and from 75 to 275 ms in the swamp. There the
air is wet enough that a patch of quads of 64 asks for the brooks a swamp is made of. What a far patch's trees cost over its bare ground stayed within 14 ms.

**A frame** in a wood is measured with `--bench wood` (at the place of `wood_eye`, in the lands' own wood). Pending (lead).

**The gate's frame, as counted** (#365: `frame_census`, at Low, 1920 x 1080, the mean along the bench's own camera path; its sums are the M3's lines to within
0.2%). Triangles a frame hands the GPU, lands off / on:

| | Valley | Pass | Peak | Flight |
|---|--:|--:|--:|--:|
| Voxels | 98,969 / 131,253 | 98,528 / 100,336 | 172,336 / 180,296 | 0 |
| - leaves that stand up as a wood, level 3 | 0 / 36,150 | 0 / 5,965 | 0 / 17,644 | 0 |
| - leaves and trunks at level 0 | 229 / 9,393 | 1,073 / 0 | 961 / 0 | 0 |
| Near trees' models, every face (before #365) | 59,232 / 72,835 | 53,568 / 27,138 | 90,573 / 40,615 | 0 |
| **Near trees' models, as handed over since** | **32,406 / 36,610** | **29,220 / 13,569** | **49,604 / 20,317** | 0 |
| - of these facing away from the eye | 5,589 / 277 | 19 / 7 | 10 / 24 | 0 |
| Far terrain | 82,295 / 82,930 | 105,239 / 106,914 | 104,297 / 105,931 | 93,305 / 93,259 |
| - of these a wood that stands up | 0 / 30,107 | 0 / 36,944 | 0 / 36,589 | 0 / 21,030 |
| - of these smaller than two pixels | 39,759 / 39,356 | 44,369 / 44,344 | 43,454 / 43,418 | 39,192 / 39,196 |
| Far trees on screen, 16 each | 7,464 / 40,812 | 7,291 / 33,472 | 7,287 / 34,152 | 0 |

| Far trees, lands on: before #365 > since | Valley | Pass | Peak |
|---|--:|--:|--:|
| Handed to the GPU | 13,818 > 2,917 | 8,351 > 2,358 | 7,964 > 2,400 |
| Of them on screen and over 3 pixels | 2,551 | 2,092 | 2,135 |
| Vertex runs (32 a tree > 20) | 442,176 > 58,340 | 267,232 > 47,160 | 254,848 > 48,000 |

- **The far trees were the waste**: 3.7 to 5.4 were handed over for each one seen, the rest stood beside or behind the eye. It is 1.1 now (`PHASE3` §9.16).
- **Half of every near tree's model faced away from the eye** and was handed over all the same. Only the faces on the eye's side are now (§8.3). What still faces away
  belongs to trees level with the eye, which is then between the two faces and sees neither: the lone oaks on the valley's floor.
- A giant costs no more than an oak far away: every tree of the woods goes at some 2,180 blocks, whatever its height (`SEEN_AS`). The many are oaks in the valley
  (two in three) and spruces at the peak (two in three).

**Step 6, wet ground, measured** (two builds of `feat/365-wet-ground`, one run each, on GitHub's Linux machines; what all the lands of steps 3, 4 and 6 add to the
same chunk without them, and in brackets what steps 3 and 4 alone add there): level land +11 and +12 µs on 53 and 69 (+8 and +9); a beach 23 and 24% (13 and 14%);
a bare flank 19 and 18% (15 and 14%); beside a river in each of ten lands 3 to 19% (0 to 4%), most in a desert. A far patch: 9% at most, at
quads of 2 beside a desert's river (2.4 of 25 ms), 6% at quads of 16, 4% at quads of 512. A coarse node
beside a river: 2 to 13% (0 to 6% without wet ground); on level land 19, 11 and 4% at levels 1, 2 and 3 (55, 22 and 4%).

**Wet ground beside the branch without it** (one thread of GitHub's Linux, by turns on one machine; a chunk that holds the surface). With the lands' trees a dry one takes
1.03 to 1.07 times as long (a taiga's 1.23, grassland's 1.12). Beside a river: desert 1.41, savanna 1.29, steppe 1.31, the other six lands 1.37 to 1.69, grassland's the most;
round a pond 1.36; **in a swamp 1.93**. Without trees the same chunks take 1.04 to 1.26 times, a swamp's 1.47. **Above the 1.3 that was aimed at.** The time goes to
the squares of trees that ask the water which land their ground is. A draw is first weighed under the dry air (`Wood::room_under`), which took the desert from 1.65 to
1.41, the savanna from 1.51 to 1.29 and the steppe from 1.60 to 1.31; in a land whose file names no `by_water`, water can make a dense wood of it, so every draw that
the most wooded land has room for still asks. The lever is one cheaper answer of the water.

**Rules written before the numbers.** Step 1 benches one build with the wood off and on, three runs each in turns, at an eye of its own: 40 blocks above a
giant forest that fills the view. It is measured on the laptops that build it (the GTX 1060 and the RTX 4060), and nothing waits for the M3: that machine is
the owner's own, and is measured when it is free. **Step 8, on in the game, does wait for the M3's number.** The gate's eyes keep their bar of 1,000. The
wood eye is reported beside them with a floor of 750 FPS at Medium on the M3 (chosen, not derived). Under it, or where a laptop's frame grows by more than
half, the levers of §8.3 go in, in their order. If all three are used up, the report says so with the numbers.

## 12. The other designs

| Design | How they meet |
|---|---|
| Rivers, lakes, delta (#569, #353 to #355) | They read `ClimateView::at` and `t_at`. **The climate at half scale has to be in before #569 measures its table of water**, or in the same version step. They give back the water's edge, `Lake::dry` and `delta_at` |
| Seasons and growth (`SEASONS.md`) | Read `t_sl`, `amp`, `wet`, `wet_amp` and `t_at`. `LAPSE` moves numbers there, no formula (§4.2). A ground's file names its straw and snowed pictures: green grass turns to straw, and that straw is the top of `dry_grass`; the savanna's golden grass does the opposite and turns green in the wet half of the year; the other turfs are to be chosen there; sand, gravel, mud, podzol and the steppe's dry grass get snow only. Its `places_on` is our `grows_on`, one list. A crown that stands as a square (§8.3) turns with the date as leaves do |
| Light (`LIGHT.md`) | Every leaves file says `light: Some(Dim)`. Under a wood that stands up there is no floor, so nothing to light |
| Rock layers and ores (#570) | Begin under `sub_depth`. Basalt is one more rock colour of the far face (kind 14; 2 to 12 are the rocks, 13 lava, 15 ash) |
| Canyons (§12.21) | Coloured bands are rock, no biome. A bench wears the biome's top |
| Caves (`CAVES.md`) | Under the ground nothing asks a biome. Ground is at most 6 blocks thick, a cave's roof is 8 |
| Volcanoes (`VOLCANOES.md`) | Rule 4 of §7.2 reads `Cover::Bare` from the column record: the cone says where it is bare. Basalt, ash and their colours are that design's |
| Flowing water (#345) | Changes no ground. A field a player waters stays what it was |
| Where a world starts (§12.16, item 7) | A world with lands starts at a place that is beautiful at first sight, and the new player looks that way (below, "Where a new player begins"). A world without lands keeps the rule as built. The same search will refuse a column within 1.3 R of a volcano's middle, from the day the volcanoes are in the game |

### Where a new player begins

`worldgen/start.rs`. The rings of places round the origin, 256 apart, as before. Every number is PROVISIONAL.

**Hard, without a block:** temperate (8 to 20 °C, humidity from 350), at midwinter 1 °C or colder, at midsummer 14 to 26 °C; the ground within
128 blocks rises and falls at most 90; not in the desert or the swamp.

**Each world wants a kind of start**, drawn from its seed, so that worlds do not all open on one land: open grassland (4 of 10), the edge
of grassland and forest (3), a clearing in the forest (3). Under the climate of a start no other land holds more than a rim of it.

**Scored by the view, off the nodes of the map:** the highest level ground within 128 blocks is where one would stand. From there sixteen ways
are read to 1,536 blocks (past 512 off the coarser map), only what is not hidden behind nearer ground: how far one sees, water 80 blocks off or more, ground 60 blocks
higher far off, another land, ground falling away at one's feet; a slope in the face and a horizon that leaves no sky count against.

**Hard, with the blocks, asked of the best of 48 places only:** on grass, dry, open sky, no trunk within 6 blocks, level in eight directions
(2 at 4 blocks, 4 at 8, 10 at 24), a tree within 240 blocks and water within 260. Of the first four that hold, the best.

A new player looks the best of the sixteen ways whose ground lies no higher than their feet for 20 blocks, with no trunk in the line; water
looked out over, read off the columns, counts for it. The look is level (3° down, 7° where the ground falls away). Three batches are searched
for the world's kind before the best of another kind is taken. The search has a budget, counted and never timed: after 40 regions of the fine map or 32 places asked for their blocks it takes the best it
has (twice that while nothing has water within 260 blocks, when water within 520 will do). Where nothing has water within 520 blocks by then it
walks on: of seeds 0 to 199 the worst asks 256 regions. One who returns keeps their own look. The search
reads the world as generated, so what has been built does not move the start; where something now stands on the column, the open one beside it.


## 13. What moves

- **Worlds that exist.** `WORLDGEN_VERSION` goes up twice: with the climate (step 2, because the rivers read it; in one go with #569 if that is still open) and when the
  biomes go on (step 8). The lead gives the numbers. A world of an older version is set aside untouched and a new one starts, as at every change of the land.
  Blocks are saved by name, so the new ones move nothing.
- **The ten lands are the game's only land** since step 8 (`WORLDGEN_VERSION` 19); until then they hung on a switch, `--biomes`, and that is gone. The climate's own
  numbers are in the maps of every world (`LandRules::DECIDED`); its grounds and its trees come from the asset files. `cubara_server::assets::world` puts them
  together, for the server that starts a world and for a client that joins one. `--bench wood` compares with the same land without its woods.
- **Golden pictures.** Those on the game's own land change: `maps_coast`, `maps_horizon`, `maps_mountains` in the renderer, `fresh_world_before_the_far_terrain` and
  `fresh_world_with_the_far_terrain` in the app. Each is in the PR with both pictures and the reason. All others stand on the test land, which keeps one ground
  and a frozen copy of today's small oak: the forest pictures read `oak.ron` now, and without that copy they would move for no reason.
- **Pins.** Step 2: the climate's, the rivers' (`WATER_PINS`) and the world hashes of `survival_replay`, `determinism` and `save_load`. Step 8: those hashes again.
- **Tests that ask something else.** `zones_are_large`: 30 km instead of 50 (chosen, not derived; 37 expected). `altitude_cools_at_the_lapse_rate`: the new number.
  `the_lee_side_is_drier`: replaced (§4.4).

## 14. Pictures before anything is built

Separate pictures without a word in them, in `shots/biomes`, each from the ground and from the air; the lead shows them. Until there is an answer the **bold** one
is built. 1 and 8 come from the map tool, the others from a scene made for the question, through `--screenshot`.

| | Question | Variants |
|---|---|---|
| 1 | How large a land is: one world, 200 x 200 km, the ten lands over the hills | A: as built; **B: half**; C: a third |
| 2 | The six grounds beside grass and stone, flat and on a slope | **A: §7.4**; B: paler and quieter; C: louder |
| 3 | A border between two grounds | **A: one bent edge**; B: the same with loose patches; C: mixed block by block over 6 blocks |
| 4 | The six trees beside a player, and each as a wood | **A: §7.5**; B: half as high again; C: today's size |
| 5 | How dense a wood is, from inside and from a hill | A: 30% under leaves; **B: 45%**; C: 60% |
| 6 | The same wood at 500 to 3,000 blocks | A: single trees; **B: squares that stand up**; C: the squares at one height |
| 7 | A river through a desert, an oasis | A: 30 blocks of green; **B: §5**; C: twice as wide |
| 8 | A mountain in summer, from its foot to its top | A: 0.65; B: 1.0; **C: 1.5 degrees in 100 blocks** |

4, 5 and 6 before step 1, 1 and 8 before step 2, 2 and 3 before step 4, 7 before step 6.

**Picture 1, decided: B, the lands at half the scale.** The largest lands (A) were liked most by the second opinion, but two hours on foot through one land is too long.
**Picture 8, decided: C, 1.5 degrees in 100 blocks**: forest, bare rock and snow stand above each other.
**Picture 7 is built as B**, with the trees of §9.2 on it.

## 15. Building it

```
1 a wood and what it costs ------------------------> 5 the other trees --.
2 climate and map --> 3 one ground, near and far --> 4 the ten grounds --+--> 6 wet ground --> 8 on in the game
                                                                         '--> 7 the dark volcano (after #351)
```

Step 2 as built moved nothing in the game: the rivers, the pins and the version moved at step 8 (§13),
and so does the winter bound on a world's start (§12).

**The cost of step 3's grounds** (`examples/climate_map.rs -- cost 7`, one run in release on GitHub's Linux, not a laptop's speed; the grounds' own, with
the switch on, against the same world with nothing worn):

| | level land | a border | a beach | a bare flank | §11 allows |
|---|--:|--:|--:|--:|--:|
| A chunk at the surface | 7.9 µs | 3.7 | 17.2 | 1.2 | 5 µs |
| Its trees, the nine chunks round it | 3.2 µs | 2.9 | 10.4 | 3.6 | 5 µs |
| A node of level 2, made | +208 µs (19%) | +172 (21%) | +1,380 (32%) | +169 (3%) | 2% |

| Far patch, level land | 1 | 3 | 4 | 5 | 7 | 9 | 12 |
|---|--:|--:|--:|--:|--:|--:|--:|
| the grounds, ms | 0.2 | 0.6 | 0.7 | 0.8 | 1.2 | 4.5 | 4.0 |
| with its trees, ms | 0.6 | 6.8 | 2.2 | 2.5 | 1.4 | 3.5 | 2.7 |

**Over what §11 allows, and why.**
- **A node, made**: every row of loose ground in a coarse cell asks what its column wears (some 1,400 asks a node of level 2 on level land; a row deeper
  than any loose ground, which is most of a node, asks nothing). In the whole job of a node, made and meshed, it is 1.3% at level 2 (26.4 to 26.8 ms on
  level land, the faces the same in number). Measured so before the last changes to the far rock, which a node does not read.
- **A chunk** on level land and at a beach: the shore asks the climate and the bend a column.
- **A far patch with trees at level 3** asks each tree candidate what it stands on; the widest patches pay for their climate (2.9 ms at level 12).

**The cost of step 4** (the air at the lattice's points, the patches), with the switch on, beside step 3's grounds: `cost 7` of both by turns, twice, on one
of GitHub's machines. The two turns lie within 4% of each other. With the switch off not one block differs and none of this is paid.

| Microseconds, step 3 and step 4 | level land | a border | a beach | a bare flank | §11 allows |
|---|--:|--:|--:|--:|--:|
| A chunk at the surface | 79 and 82 | 80 and 102 | 580 and 586 | 472 and 478 | 5 µs more |
| A node of level 1, made | 674 and 1,429 | 692 and 3,060 | 4,004 and 5,280 | 2,487 and 3,552 | |
| A node of level 2, made | 1,636 and 2,412 | 1,151 and 3,626 | 6,504 and 7,730 | 4,375 and 5,233 | 2% |
| A node of level 3, made | 2,512 and 2,762 | 4,547 and 5,678 | 14,744 and 15,248 | 10,194 and 10,599 | |

**Over what §11 allows, and by much in the coarse nodes of levels 1 and 2**: at a border a node of level 1 takes four times as long to make, one of level 2 three
times. A node is made and meshed on a worker, so it costs no frame, only how soon the land stands. Not looked into yet. A far patch costs the same as before
(within 2%).

Each step is one PR. Every new test is seen red once, with a table "injected, caught by" in the PR. A step that touches the world's making ends with
`--bench worldgen` against §11, two runs, by the lead.

| Step | He sees | Files |
|---|---|---|
| **1. A wood, and what it costs** (#364). `--biomes wood`: one giant forest of oaks over the whole land, no climate is read. Ends with the rule of §11 | a wood from inside, from a hill and to the horizon | `worldgen/trees.rs` (squares, grove), `worldgen/mod.rs` (`cell_top`), `world/src/far.rs`, `voxel/src/tree_shape.rs`, `oak.ron`, the renderer's `trees.rs`, `far_trees.rs`, `trees.wgsl`; the wood eye: `--bench wood` |
| **2. The climate and the map** (#361, #362). Moves the rivers (§13) | the ten lands of any seed as a map, the lines on a mountain (`examples/climate_map.rs`) | `worldgen/climate.rs` (four constants, `LAPSE`, `inland`, the kept squares), `voxel/src/biome.rs` (the registry), `assets/biomes/*.ron`, `worldgen/biome.rs` (nearest point, bend) |
| **3. One ground, near and far** (#362, #363) | beaches, beds of sand and gravel, bare steep rock, the same from near and from 100 km | `surfaces.ron`, sand and gravel (block, item, picture), `worldgen/biome.rs` (`surface_at`), `worldgen/mod.rs` (`layer_at`, `material_at`, `top_cover`, `ground_faces`), `render/src/far.rs`, `far.wgsl` |
| **4. The ten grounds** (#365) | yellow steppe, needle floor, desert, mud, borders with bays | dry grass, podzol, mud, a turf of its own for five more lands, `grows_on` as a list, the `ground` and `patch` of the ten files |
| **5. The other five trees** (#364, #365) | every land with its own trees, spruces that make way for oaks, bare heights | five structures, fifteen blocks and items, five recipes, the group in items and recipes, `tree_shape.rs` (`Tall`, `Cone`, `Flat`, 2 x 2), `worldgen/trees.rs` (kinds, belt, tree line) |
| **6. Wet ground.** After the lakes are in the blocks and #569 has set the water | the green strip in the desert, an oasis, a swamp, a delta's meadows | `worldgen/soak.rs` (the rule, and which water wins a square), `flats.rs` (how flat the land lies), `wears.rs` (who asks), `map/lakes.rs` (the spring) |
| **7. The dark volcano.** After `VOLCANOES.md`'s rock and cover (its PR 2) | a black cone over green land, near and far | rule 4 of §7.2 on that design's `Cover::Bare`, basalt and ash; the far face's rock colours |
| **8. On in the game.** First commit: the switch on and a list of every test that goes red, before one is touched | the world | the pictures, pins and version of §13; the switch goes; `--bench gate` and `--bench worldgen` before and after in the PR |

| Step | Test | Goes red when |
|---|---|---|
| 1 | `one_tree_from_every_question` (a chunk, its neighbours, one block, levels 1 to 3, a far patch) | a crown is cut off at a chunk's edge, or a level grows another tree |
| 1 | `a_wood_stands_as_high_as_its_trees` (level 3 and quads of 8: to the block; of 16: the mean) | a wood sinks or jumps at 512 or 1,024 blocks |
| 1 | `a_tree_ends_as_its_next_form` (the harness of `PHASE3` §9.7, at 288 and 512) | a tree jumps at a ring |
| 1 | `a_far_wood_costs_what_its_hill_costs` (quads of 32 and wider: at most 1.1 times the faces) | trees are listed one by one again far away |
| 2 | `biomes_are_large` (half of all ground lies in stretches of 15 km or more; 20 expected) | the scale changes, or height eats it up |
| 2 | `every_biome_occurs` (0.5% of the land in each of 8 worlds; the swamp from step 6) | a point of the table is swallowed by its neighbours |
| 2 | `the_lines_on_a_mountain` (the table of §4.3, to 10 blocks) | the fall is written down twice, or the swing grows with height again |
| 2 | `a_range_dries_the_land_behind_it` (§4.4) | the shadow's term is lost |
| 2 | `a_new_biome_is_one_file`, `the_nearest_biome_wins` | a name or an order stands in the code |
| 3 | `one_biome_leaves_every_block_as_it_was` (to the bit) | the new path changes what it should only carry |
| 3 | `the_far_ground_is_the_near_ground_at_the_join` (95% the same surface, colour within 3 of 255) | the far terrain gets a rule of its own |
| 3 | `a_far_face_keeps_its_fields` (32 ids at the lowest and the highest ground) | the 5 bits run into their neighbour |
| 3 | `rules_come_before_biomes` | a bed or a beach is grass |
| 4 | `a_border_is_bent_and_clean` (24 borders: no loose patch of under 16 columns, no straight run over 64 blocks, a fifth longer than the shortest way at least) | noise per column, a stair in the air, or a border like a ruler's |
| 4 | `the_bend_is_small_and_without_steps`, `the_air_is_mixed_from_its_four_points` | a step in the bend, or in the climate or the land it goes by |
| 4 | `a_chunk_that_asks_once_is_right` (4,000 chunks at borders, against every column asked) | the bend is left out of the bounds |
| 4 | `a_patch_has_its_share`, `a_land_wears_its_patches` | the table of shares is wrong, or no land reads its patch |
| 4 | `a_biome_is_the_same_from_every_question` (one column, a chunk's tile, a far patch's quads of 16) | the near and the far go by another air |
| 4 | `a_rule_is_asked_only_where_it_can_hold` (counted) | every column pays for the bend |
| 5 | `species_change_gradually_across_a_border` (half and half where two lands meet, a tenth some 190 hundredths of a degree on, none past 240) | the belt shrinks to a line |
| 5 | `a_recipe_takes_any_plank` (each kind, and two kinds mixed) | a bench can be made of oak only |
| 5 | `no_tree_stands_high_above_the_tree_line`; `the_trees_of_every_land_stand` (six places: each kind grows somewhere, its trunk whole to the ground under all four of its columns, the same from a chunk and from one block) | a tree on a white top; a giant that stands on air; a trunk cut by a neighbour's bough |
| 5 | `open_land_has_groves_and_lone_trees` (the grassland has woods with open land between them, the savanna never one) | the groves are gone, or fill the land |
| 5 | `the_foot_of_a_tall_tree_is_no_cellar`, `a_closed_roof_of_leaves_is_not_one_of_stone`; `an_edit_under_tall_trees_names_every_chunk_drawn_in_another_light` | a rainforest whose floor is black, or black by the chunk where its crowns close; a platform under a giant that leaves the old light below it |
| 5 | `a_house_where_trees_were_felled_is_dark`, `a_stone_in_the_place_of_a_bough_changes_no_light` | daylight in a room without windows, where a crown was; a shade that comes only when a chunk happens to be lit anew |
| 5 | `every_kind_of_face_survives_the_packing` (each of the 62 colours of a far wood) | from the second kind of tree on every far wood was one dark colour |
| 5 | `a_closed_crown_has_no_window_in_its_sides` | two dark holes in a birch, like eyes |
| 5 | `every_kind_of_tree_has_its_outline_from_afar`, `a_tree_of_every_kind_has_the_next_forms_outline` (pinned where each kind was measured) | a tree that changes shape at a ring, unseen because only the oak was asked |
| 5 | `a_far_wood_of_a_dark_kind_is_drawn_darker` | a far spruce wood lighter than the near one |
| 6 | `the_strip_stops_where_the_land_rises`, `a_dry_bed_wets_nothing` | the green climbs out of its valley, or follows a river without water |
| 6 | `a_desert_has_water_within_ten_km_nine_times_in_ten` (4 worlds; it sets `SPRING`) | no oasis, or one round every corner: over 99% of the places, or more of the ponds with water than about one in five |
| 6 | `a_swamp_lies_flat_and_wide` (three worlds: over 100 blocks to every side, single level sheets of water, streams between banks) | pools lie in steps or behind a dam of single blocks, or no swamp is wide enough to stand in |
| 6 | `a_swamp_keeps_off_the_slopes` (by the land's own height, no word of the rule's) | how flat the land lies is left out of the rule |
| 6 | `the_waters_left_out_give_no_column_more`, `a_column_by_a_river_asks_few_waters` | a list leaves out the water that wins, or leaves out nothing |
| 6 | `an_oasis_is_a_pond_with_green_round_it`, `wet_ground_is_the_same_from_every_question`, `far_quads_show_wet_ground_where_it_is` | a pond wets nothing; a column, a tile and a chunk differ; the strip is gone from afar, or dry land is shown as wet |
| 6 | `by_the_water_stand_the_trees_of_the_ground_there` (a swamp, eight places on a desert's rivers, six ponds) | a swamp has the forest's trees; a jungle stands along a desert's river, or a tree on its sand; an oasis is bare |
| 6 | `a_tree_by_the_water_is_the_same_from_every_question` | a block, a chunk, a coarse node and a far patch have other trees by the water; along a dry land's river they stand up as a wood |
| 6 | `where_water_makes_no_other_land_the_trees_are_those_of_the_air` | the bare land beside a strip asks the water for its trees |
| 6 | `a_delta_is_open_land` (a fifth of the trees beside it, at most) | `delta_at` is not read |
| 7 | `a_volcano_is_dark_from_afar` (near and far the same share of basalt, on a cone in a jungle and on one in the cold) | the far cone is grey or green; the tree line decides where a cone is bare |
| 8 | `a_joined_client_has_the_servers_land`, `a_world_without_its_lands_is_another` | who joins makes the land of the seed alone: grass under them where the others see sand, and no trees |
| 8 | `a_save_of_an_older_worldgen_version_is_set_aside_untouched` | a world of before the ten lands is opened on them, or changed |
| 8 | `every_kind_of_tree_holds_its_own_crown`, `a_felled_tree_takes_nothing_from_the_wood_round_it`, `a_row_of_crowns_loses_only_what_hung_by_the_log` (`SEASONS.md` §8.4) | every kind's leaves hang by the oak's reach, and a wood sheds round a tree that is felled |

New golden pictures: `wood_from_inside` and `wood_from_a_hill` (1), `beach` and `two_biomes_reach_the_horizon` (3), `ten_grounds` (4), `six_trees` (5), `desert_river` and `oasis` (6).

## 16. Choices filled in

What the owner did not say and the player will notice. All PROVISIONAL: one value or one file each.

| What the player gets | It could also be | Where it stands |
|---|---|---|
| One land is over an hour's walk wide, and most kinds lie within some two hours of the start | twice as wide, as built | four constants in `climate.rs` |
| Every 100 blocks up it gets one and a half degrees colder | 0.65, as in reality: mountains green to the top | `LAPSE` |
| In a mild land the tops are white all year from 2,000 blocks, near the sea from 1,150 | only the very highest tops are white | follows from `LAPSE` |
| Above the trees comes meadow with rock, then snow | bare rock at once | `alpine_meadow.ron` |
| The driest grassland is yellow all year and has no trees | green everywhere, yellow in winter only | `steppe.ron` |
| The cold plain is pale sage lichen with patches of russet-red heath | yellow grass, or snow all year | `tundra.ron` |
| Between two lands runs one clean edge, with bays and tongues | both grounds mixed over a strip | the bend in `biome.rs` (`OCTAVES`, `BEND_T`, `BEND_WET`, `BEND_SEA`) |
| Five lands have a turf of their own: a golden savanna, a full green rainforest, moss with fallen leaves under the giant trees, lichen and red heath on the tundra, a fresh meadow with drifts of small flowers above the trees | the same green or the same straw, told apart by the trees alone | `ground:` in the biome files, `texture_art.rs` |
| A turf hangs half a block deep over its side, so that a hill has its land's colour from below too | a thin edge, and brown hills | the same, `turf` |
| A sapling can be planted on the turf of every land | on green grass only | `grows_on` in `oak.ron` |
| Three tenths of the cold plain is heath and of the high meadow flowers, four tenths of a cold wood moss and half of a swamp mud, in patches of 20 to 150 blocks with an edge like a border's |
| The flowers are only for near by: in the smaller pictures of their tile they fade into its mean colour, so a far drift is a paler green | flowers as dots to the horizon | `FADED_KEEP` in `materials.rs` | small spots, evenly spread | `patch:` in the biome files, `PATCH` |
| The floor of a cold wood is a dark needle brown, with moss over four tenths of it | one brown floor without moss; an orange brown | `taiga.ron`, the picture `podzol` |
| A swamp's mud is dark and wet; the cracked red mud stays in the dry pools of the canyons | one mud for both | `mud.ron` |
| Straw and needles give soil when he digs them, mud gives mud | each gives itself | `drops:` in the block files |
| A valley or a canyon belongs to the land it is cut into | its own land down there, a little warmer | `still_air` in `wears.rs` |
| The kinds of trees change over a walk of twenty minutes | over a few hundred blocks | `BELT` |
| Giants stand wide apart, one in every seventeen squares, their trunks bare for some twenty blocks, with few oaks and birches between them | a forest of nothing but giants | `giant_forest.ron` |
| A few low spruces stand on the lower edge of the alpine meadow, and one now and then on the tundra | bare from the tree line on | `alpine_meadow.ron`, `tundra.ron` |
| A wood is dense: seen from above about half of the ground is under leaves, with clearings | a third: more open, and lighter for the computer | `trees:` in the biome files |
| Trees are big: an oak in a wood stands 9 to 17 blocks tall, one in thirty is a giant of 21 to 23 (as built, step 1); a jungle tree up to 36, a spruce up to 34, a giant up to 51 on a trunk of four logs | the small trees of today | `assets/structures/` |
| Every kind of wood gives planks of its own colour, and a recipe takes any of them | the same planks from every tree | the item files, `group:` in the recipes |
| From half a kilometre a wood is blocks of leaves, not single trees | single trees further out, and fewer of them | `WOOD_FROM` in `wood.rs` |
| In a desert nine places in ten have an oasis or a river within 10 km | rarer: a real find | `SPRING` |
| A desert river has 45 to 150 blocks of green on both sides | a narrow line, or nothing | `soak.rs` |
| Along a river through dry land stand acacias and low broad oaks, more of them close to the water, none on the sand; along a steppe's birches and oaks | the trees of the ground there: a jungle through the desert; or grass alone | `by_water:` in `desert.ron`, `savanna.ron`, `steppe.ron` |
| Round an oasis' pond stands a small dense grove | a few lone trees | the same, `groves` |
| Those trees stay single trees as far as trees are seen | from half a kilometre blocks of leaves, as a wood is: a dark hedge along the river | `open` in `wood.rs` |
| A swamp lies only beside the water of the wettest forests, where the land is flat, and is rare | a land as large as the others; one on slopes as well | `swamp.ron`, `RISES` in `flats.rs` |
| A swamp's water stands on one step of the land in three, a block deep, with mud round it | water on every step, or hardly any | `POOL_EVERY` in `wears.rs`, `pools:` in `swamp.ron` |
| A stream through a swamp's pool runs between banks of mud, three to eight blocks wide | a dam of single blocks on both sides of it | `POOL_SHORE` in `wears.rs` |
| Green by a river and a swamp are seen out to some 8 km; from farther the land there is sand or forest | further, at half a second more for a far patch | `SOAKED_QUAD` in `wears.rs` |
| A delta is wet meadow with few trees, without a block of its own | reeds, a ground of its own | `delta_at` |
| A beach is a narrow strip just above the sea; in the cold it is gravel | wide beaches of dunes | `surfaces.ron` |
| The wind always blows from the same side, so all ranges are dry on the same side | it turns from region to region | the shadow in `climate.rs`, as built |
| A shore that stands a block over the sea is sand even where the sea bed beside it is deep; a cold one is gravel, under water too | sand under water everywhere the sea is shallow | `surfaces.ron` |
| A bed and a beach lie three blocks deep, as on a canyon's floor, whatever the land beside them | as deep as that land's own ground | `Surfaces::new` |
| A canyon's floor is the same sand, gravel and lush grass in every land | desert and forest floors that differ | `Surfaces::pick` |
| Rock shows where the ground steps three or more **either way**: a ledge is bare, and so is the foot of a cliff | only the column that stands over the drop | `rock_step`, `Surfaces::pick` |
| Until the woods of step 1 stand, the oaks of today grow only in the biomes whose file has trees: none on steppe, desert, tundra or meadow | oaks on all grass | `trees:` in the biome files |
| Sand, gravel and mud are dug by hand and stay where they are when he digs under them. Volcanic rock needs a pick | they fall, as in the classic game (§17) | the block files |

## 17. Left out on purpose

- **Flowers, high grass, reeds, cactus, bushes.** No issue names them. §7.6 has them designed, not built.
- **Undergrowth** on the floor of a wood (ferns, young trees, a fallen trunk): an idea for the grounds (#365), from the first wood that was walked in.
- **Falling sand and gravel.** They should fall in the end, as in the classic game. It is a change to the simulation, not to the land; the list of things that will
  happen (`SEASONS.md` §8.1) is its home.
- **Snow, ice, autumn, rain.** The seasons'. **Animals and villages** by biome: later blocks, that read the biome from `surface_at`.
- **A colour of grass that slides from place to place.** #365 chose a block for each climate instead. **Crooked trunks.** (Boughs and hanging leaves were on this list and are
  in since step 5: five kinds with one round crown each differed in colour and little else, §7.5.)
- **Cold and heat for the player**: *"geen kou en warmte effecten"*.

**Where this differs from the issues**, for whoever builds from them:

| Issue | It says | Here, and why |
|---|---|---|
| #361 | 0.65 °C, a swing that grows with height, 80% of the crossings drier | 1.5, one swing, the test asks the rule itself (§4.2, §4.4) |
| #362 | ±40 centi-°C of noise per column; the ground's depth is 3 | a slow bend (§6.3); 1 to 5 by the biome |
| #363 | the ground's kinds in every vertex | 5 bits a face: the far terrain is made of faces since #422 |
| #364 | one tree a chunk column at most; kinds mix over the whole way between two climates; `places_on` | squares of 8 x 8, or no wood can be (§8.1); 3 km on either side, since that whole way is 28 km in the middle and all grassland would be half wooded [C]; `grows_on`, one list |
| #365 | patches of 20 km or more; nine files | stretches along a walk, 15 km at least (chosen, not derived); ten files, the steppe is one |
| `PHASE3` §12.6 | the larger of the humidity and the nearness of water | the sum (§5) |
