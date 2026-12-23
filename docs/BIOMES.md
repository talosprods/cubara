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
   kind of land, and within two and a half hours of the start you can have met eight of the ten [C].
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
| Summer and winter high up? | The swing shrinks with height and is gone at 4,000 blocks: `Climate::amp_at(y)` | As built it *grows* with height. Then no tree line lies under 3,000 blocks in a mild land, and no snow stays through a summer [C] |
| Which biome? | The nearest of eight points in (temperature, wetness), and two rules at the tree line (§6) | A new biome is one file, as #362 asks |
| What makes ground wet? | The humidity **plus** what the water beside it gives (§5) | One sum gives the desert river's green strip, the oasis' ring, woods along a steppe river, and swamps |
| How do two biomes meet? | One line, bent by a slow noise. Only the trees mix (§6.3) | #362's jitter per column would speckle a belt of 1.5 km, not of 6 blocks [C] |
| What may a column wear? | One id, `SurfaceId`: a rule (bed, beach, steep rock, volcano) or a biome (§7) | One answer for blocks, coarse cells, far quads and trees (Rule 5) |
| How does the far terrain know? | The same id, 5 bits, in bits the face has left over (§10) | The face stays three words |
| How dense is a wood? | Up to four trees a chunk column, one a square of 8 x 8. Large crowns, not many (§8) | Today's one small oak a chunk column covers 8% of the ground at most [C] |
| How is a wood paid for? | From 288 blocks outward a square with a tree stands up as one block of leaves (§8.4) | Drawn as now a forest all round is 2 million triangles; a whole frame at the gate's eyes is 175,000 to 240,000 [C, M] |
| Oasis? | A dry lake that has a spring (§9.1) | The lakes already have a place, a shape and an id. Nothing new to draw |

