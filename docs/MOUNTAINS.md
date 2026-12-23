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
