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
2. **Height changes the land.** Every 100 blocks up it is one degree colder. A valley full of jungle can have a mountain beside it
   with forest, then spruces, then meadow, then snow.
3. **The snow starts at another height everywhere.** In summer from about 1,600 blocks in a cool land, 2,250 in a mild one, 2,900 in
   the tropics, and lower by the sea than inland [C]. In winter it comes down.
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
| *"warm en vochtig [...], maar wel hoog, wordt dan opeens koud en daardoor een andere biome"* | Height must count for much in this world, not for a little: one degree in 100 blocks instead of 0.65 (§4.2) |
| *"dan heb je ook een wisselende ijshoogte denk ik"* | A snow line from the same sum, 900 to 2,900 blocks (§4.3) |
| *"het hoeft ook niet consistent te zijn. wellicht kan je met de humidity meter wisselen tussen echt geen riveieren en veel breden wateren"* | The rivers and lakes (#569) read the same humidity, by name (§4.1). No rule asks for water everywhere |
| *"af en toe een oase in de woestijn. of een rivier zoals de nijl door een anders droog landschap. het mag best wel 10 kms zijn zonder goed water soms"* | An oasis so often that nine desert places in ten have one within 10 km (§9.1), and ground that is wetter beside water (§5) |
| *"een soort deltalandschap dat vlak is als nederland [...], maar denk het merendeel best flinke bergen of heuvels"* | #569 makes the flat land. Here it gets meadow, mud and few trees (§9.3) |
| *"een overdreven karikatuur versie van de huidige wereld biomes [...] grote bossen en bomen [...] geleidelijk van boomsoort wisselen naarmate je door het land gaat"* | Few kinds, each unmistakable. Large trees. The mix of trees changes over a belt (§8.2) |
| *"uitgestrekte hoogvlaktes met bergmeren enzo, wellicht zelfs boven een bomengrens"* | A tree line, and meadow above it (§6.2) |
| *"halfronden zie ik niet echt zitten"* | Nothing reads x or z except through noise (`there_are_no_hemispheres` holds it) |
| on the canyons' grass: *"het hoeft niet rommelig, maar vind die kleurlagen juist wel leuk staan"* | Clean fields of one colour with a clear edge (§6.3) |

## 3. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| Where do warmth and humidity come from? | `ClimateView::at(x, z)`, as built. One function, everyone reads it (§4.1) | It exists, in integers, on a lattice of 256 blocks [R] |
| How large is a climate zone? | Half of what is built: 23 km in one biome (77 minutes) instead of 33 | From the start the jungle lies 20 km away instead of 29, the cold plain 23 instead of 50 [C] |
| How cold does height make it? | One degree in 100 blocks | With 0.65 only 43% of the land over 1,500 blocks lies above the trees, with 1.0 it is 69% [C] |
| Summer and winter high up? | The swing shrinks with height and is gone at 4,000 blocks: `Climate::amp_at(y)` | As built it *grows* with height. Then the trees of a mild land would stop at 4,600 blocks, above every top, and no snow would last a summer [C] |
| Which biome? | The nearest of eight points in (temperature, wetness), and two rules at the tree line (§6) | A new biome is one file, as #362 asks |
| What makes ground wet? | The humidity **plus** what the water beside it gives (§5) | One sum gives the desert river's green strip, the oasis' ring, woods along a steppe river, and swamps |
| How do two biomes meet? | One line, bent by a slow noise. Only the trees mix (§6.3) | #362's jitter per column would speckle a belt of 1.5 km, not of 6 blocks [C] |
| What may a column wear? | One id, `SurfaceId`: a rule (bed, beach, steep rock, volcano) or a biome (§7) | One answer for blocks, coarse cells, far quads and trees (Rule 5) |
| How does the far terrain know? | The same id, 5 bits, in bits the face has left over (§10) | The face stays three words |
| How dense is a wood? | Up to four trees a chunk column, one a square of 8 x 8. Large crowns, not many (§8) | Today's one small oak a chunk column covers 8% of the ground at most [C] |
| How is a wood paid for? | From 288 blocks outward a square with a tree stands up as one block of leaves (§8.4) | Drawn as now a forest all round is 2 million triangles; a whole frame at the gate's eyes is 175,000 to 240,000 [C, M] |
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
| **Half the difference between summer and winter** at height `y` | `Climate::amp_at(y)`, new | the tree line, the seasons |
| The tropics' wet and dry season | `Climate::wet_amp` | the seasons |
| How far inland, in blocks | `Climate::inland`, new: the land field that `at_point` already asks, times 130,000, 0 to 30,000 | beaches |
| What the water beside it adds to the ground | `WorldGen::soak_at(x, z, surface)`, new (§5) | the biome, growth (#375) |
| **What a column wears** | `WorldGen::surface_at(x, z)`, new (§7) | blocks, coarse cells, far quads, trees, the depth of the soil (#570) |

All but the last two hang on `ClimateView::at(x, z) -> Climate`. **The order never turns round**: the land makes the climate, land and climate
make the water, all three make the biome. So the climb never reads the climate, the rivers never read `soak_at`, and nothing under `map/`
reads a biome. `scripts/check-architecture.sh` holds the first today; it gains a block for the other two.

**The scale is halved.** Four constants: `T_WAVELENGTH` 196,608 to **98,304**, `W_WAVELENGTH` 163,840 to **81,920**, `T_WARP_WAVELENGTH`
98,304 to **49,152**, `T_WARP_AMPLITUDE` 40,000 to **20,000**. PROVISIONAL.

| [C] | as built | **half** |
|---|--:|--:|
| Freezing line to freezing line, median | 74 km, 4 hours [M] | 37 km, 2 hours |
| Middle of all stretches walked in one biome (half of all ground lies in a longer one) | 33 km, 1 h 50 | **23 km, 1 h 15** |
| From a temperate start to the nearest jungle / desert / cold plain, median | 29 / 34 / 50 km | **20 / 29 / 23 km** |
| Kinds of land within 40 km of the start, of ten | 6.6 | **8.0** |

Why: *"10 kms"* is what the owner calls long. At the scale as built somebody who plays two hours sees two climates.
A stretch stays over the 20 km #365 asks. A cold and a tropical land can come within 7 km of each other, in one place in thousands.

### 4.2 The real temperature

```rust
/// One centi-degree colder for every block above the sea.
pub fn t_at(&self, y: i32) -> i32 { self.t_sl - (y - SEA_LEVEL) }

/// Summer and winter grow alike with height; at SWING_ENDS there is no difference left.
pub fn amp_at(&self, y: i32) -> i32 {
    let h = (y - SEA_LEVEL).clamp(0, SWING_ENDS);          // SWING_ENDS = 4_000
    self.amp * (SWING_ENDS - h) / SWING_ENDS
}
```

- **One degree in 100 blocks** (was 0.65). PROVISIONAL. The real figure is 0.65 in 100 m, for mountains three times as high as ours.
  The owner wants height to turn a jungle *"opeens"* cold, so the whole range of climates has to fit in 3,300 blocks.
- **The swing.** `at_point` adds `0.15 x height` to `amp` today. That goes out, and `amp` is the swing at sea level: about 5 °C on a coast,
  18 inland, 7 in the tropics. PROVISIONAL.
- Both are straight lines on purpose. Every line on a mountain then has a height that is one division (§4.3), and a shader can do the
  same sum for the snow of any day (#371).
- `map/water.rs` has its own copy of the lapse rate (`0.0065`, in `runoff`). It becomes `t_at` in #569's step, where the rivers move anyway.

### 4.3 The tree line and the snow line

The height above the sea where the warmest or the coldest time of the year crosses a limit `L`:

```
warmest:  h = (t_sl + amp - L) * 4000 / (4000 + amp)        L = 1,000: trees stop      L = 0: white all summer
coldest:  h = (t_sl - amp - L) * 4000 / (4000 - amp)        L = 0: white in winter
```

| Warmth at sea level | Inland: trees to | white all summer from | white in winter from | On a coast: trees to | white all summer from | white in winter from |
|--:|--:|--:|--:|--:|--:|--:|
| -5 °C | 230 | 920 | the sea | no trees | 20 | the sea |
| 0 °C | 580 | 1,260 | the sea | no trees | 460 | the sea |
| 5 °C | 920 | 1,600 | the sea | 20 | 900 | the sea |
| 10 °C | 1,260 | 1,950 | the sea | 460 | 1,350 | 550 |
| 14.5 °C | 1,570 | 2,250 | the sea | 860 | 1,740 | 1,070 |
| 20 °C | 1,870 | 2,580 | 640 | 1,310 | 2,210 | 1,740 |
| 27 °C | 2,060 | 2,900 | 2,410 | 1,810 | 2,760 | 2,630 |

Blocks above the sea [C]; tops reach 2,000 to 3,300 (`PHASE3` §12.14). So a mild range shows forest, a band of meadow some 700 blocks high,
and white. Snow itself is the seasons' (#371): this table is where its rule puts it.

### 4.4 The dry side of a range

As built, and it stays: the wind comes from `-x`, a place looks 32 km upwind on map level 0, and every four blocks that the highest ground there
stands above it take three per-mille of humidity, at most 600.

#361 asks that 80% of the crossings are drier behind than in front; measured is 67% [M]. That test measures the noise: with no shadow at all it
gives 26%, since the humidity changes by itself over 40 km. **It is replaced by one that asks the rule**: the same place with and without the
shadow term, 20 km behind a crest that stands 400 blocks over it, is at least 150 drier (or already under 150) in 95 of 100 crossings.
The strength of the shadow (`SHADOW_QUARTERS` 3) stays PROVISIONAL.

## 5. Wet ground

A desert river has a green strip, an oasis a green ring, a wet lowland a swamp. That is one rule:

```
wetness = wet + soak
soak    = the most any water near gives:  600 - 600 * d / reach - 60 * up      (never under 0)
```

- `d` is the distance to the water's edge, `up` how many blocks the ground stands over that water, both of the same river, lake or spring.
- `reach` is 32 + 8 blocks for every block of half width, at most 240. A brook wets 40 blocks, a river of 50 wide wets 240.
  The lines within 256 blocks are known already (`river_ground::PAD`). For a lake (`Lake::sdf`, #353) it is 96.
- Only water that is there counts: a wet line, a lake that is not dry. A dry bed wets nothing. The sea is salt and wets nothing.
- Under water `soak` is 600.
- **It is the land as it was made.** Water a player leads somewhere, or takes away, changes no biome.

`PHASE3` §12.6 says "the larger of the humidity and the nearness of water". That gives the strip, but never a swamp: wet land is as wet already.
**The sum gives both.** What comes out, at the water's edge and going away from it [C]:

| Land | Beside the water | Further off |
|---|---|---|
| Desert (22 °C, 60) | jungle trees in the first steps, then dry grass with acacias | sand, from 70 to 110 blocks off along a wide river |
| Steppe and grassland (12 °C, 380) | woods along the river | grass |
| Giant forest (13 °C, 700) | mud and grass, where the ground is within three blocks of the water | forest |
| Mountain brook | nothing: the ground rises faster than the water reaches | |

**Worked out** per square of 8 x 8 blocks (which water wins), then once per column for that one (`Rivers` keeps its winners that way).
Quads wider than 16 have no river yet (#355), so they have no strip either: the two appear together at the same distance.

## 6. From climate to biome

### 6.1 The nearest of eight

A biome file gives a point: a temperature and a wetness. A column takes the point nearest to its own, by

```
D = (t - point.t)^2 + 16 * (wetness - point.wet)^2          integers; equal: the first by name
```

One degree weighs as much as 25 per-mille of wetness. #362 has 100: then the temperature decides nearly alone and a desert reaches far into
the steppe. The points are in §7.1. No range, no table of cases, no order between biomes: a new biome is a new point.

### 6.2 Two rules where trees end

Trees need ten degrees in the warmest time of the year. Where `t_at(y) + amp_at(y) < 1,000` there are none, and the column is

- **alpine meadow**, if trees would grow at this place at sea level: `t_sl + amp >= 1,000`;
- **tundra**, if they would not even there.

One rule for the far cold plain and for the mountain, and no height is written down anywhere.

### 6.3 Where two biomes meet

**The ground changes at one line, and the line is bent.** Before the nearest point is taken, two slow noises are added: up to 40 centi-°C to
the temperature and up to 10 per-mille to the wetness. Each has three octaves, of 1,024, 256 and 64 blocks, every one a quarter as strong as
the one before, so all are equally steep. PROVISIONAL.

- The border moves by 100 blocks in the middle, 390 in one place of ten, 1,000 in one of a hundred [C]. It gets tongues and bays, and now and
  then a loose patch. On a mountain it moves the tree line some 25 blocks up and down.
- **No noise per column.** #362 asks for ±40 centi-°C by a column's own hash, and for a band of at most 6 blocks. Both cannot be: the warmth
  changes by about 5 centi-°C in 100 blocks, so that hash would speckle a belt of some 1,500 blocks, and the far terrain could not join its
  faces there.
- The bend is made at the points of an 8-block lattice, rounded once to 1/16 centi-°C, and mixed in integers, as the climate is.

**The trees mix over a belt.** How far a column is from the border, in centi-°C: `margin = (D2 - D1) / (2 * L)`, with `D1` and `D2` of the two
nearest points and `L` the distance between them. A square that could hold a tree (§8.1) follows the *second* biome with a chance that falls
from one half at the border to nothing at `margin = 240`. So its density and its kinds change together, over about 3 km on either side: twenty
minutes of walking from the last spruce to the first oak without one. Below a tree line the squares thin out over the last 165 blocks.

**A chunk asks once.** The cells round the points are convex. So if the four extremes of a chunk (coldest and warmest, driest and wettest, with
the bend's bounds added) have one nearest point, every column in it has. One chunk column in 700 holds a border of the lowland [C], and only
that one asks per column.

### 6.4 How much there is of each

| [C] | Of the land | The least in one of eight worlds | | Of the land | The least |
|---|--:|--:|---|--:|--:|
| Giant forest | 20% | 14% | Savanna | 9% | 6% |
| Grassland | 16% | 12% | Desert | 9% | 7% |
| Steppe | 12% | 8% | Rainforest | 7% | 5% |
| Taiga | 10% | 7% | Alpine meadow | 6% | 2% |
| Tundra | 10% | 6% | Swamp | 1% | 1% |

4% of the land is white all summer. The swamp's share hangs on the rivers and is a guess until step 6.

