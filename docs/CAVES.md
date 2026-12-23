# Caves from cracks

**Status: the design to build from.** The owner gave the direction on 22 December 2026 and asked that open gaps are filled logically, not asked
(`PHASE3_ARCHITECTURE.md` §12.22.7 and §12.22.9). So nothing here waits for an answer. A value he did not give is marked **PROVISIONAL**,
stands in one place in the code, and is in the table of §12. He sees the result, and his word replaces ours.

It replaces the caves of 3D noise (`crates/world/src/worldgen/caves.rs`). It keeps decision 1 of #535, the roof, and adds the few
openings §12.22.9 allows. Decisions 2 to 5 of #535 were replaced by the giant canyons (§12.21) and stay replaced.

**Labels on numbers.** [M] measured for this design with a small stand-alone sum (not the engine). [R] from this repository, with the place.
[S] from a source, through the research report on the geology of caves. [C] calculated from the others. [E] estimated: nobody has measured it.

## 1. What the owner said

- 2026-12-16, on the round pits of today's caves: those random holes do not need to be there (#535).
- 2026-12-22: *"ik denk dat het beste is om een soort scheuren in het landschap te genereren en de grotten enzo op basis daarvan te maken.
  [...] denk dat het laten afhangen van het gesteente wel gedoe wordt. Je wilt namelijk wel dat grotten ook door het gesteente heen gaan en
  juist door lagen gesteente heen werken"*. So: a network of cracks first, caves grown on it, and a cave runs on through every layer.
- 2026-12-22, after the research: *"voor grotten klinkt het alsof je dus eigenlijk soort watersimulatie moet gaan doen. opzich ben ik niet
  tegen ondergrondse rivieren"*. So: underground rivers are welcome, and no water is simulated to make a cave (§4.7).
- On mining (§12.22.5): *"het idee is dat de speler de grond in verdwijnt en daar de steenlagen kan volgen naar het specifieke erts"*, and
  *"je graaft gewoon en komt het tegen"*. A cave is a free cut through the layers. It is not the only way to ore, and nothing is guaranteed.
- On mountains (§12.22.3): a player finds or makes a way *"door af en toe wat blokken weg te halen"*. The same holds under the ground.
- On canyons (§12.21): an obstacle with few ways down. A cave mouth in a wall is something to see and to reach, not a stair.
- §12.22.9, filled in by us: one number per rock layer for how wide a crack becomes; a middle amount of caves; levels at the height of the
  river nearby if the cost allows; openings in walls and a few sinkholes; no special caves yet; a few hundred blocks deep.
- Where he said "as in the classic voxel game", that game's caves are the starting point: common, dark, and the natural way to the ores.

## 2. What the player gets

1. **Whole land.** No round pits. The ground is closed, but for a sloping hole now and then that he can walk into (about one a square kilometre
   of low land), and the mouths in cliffs.
2. **Mouths in walls.** In a canyon wall and in a cliff: dark openings in rows at the same height, 32 blocks above each other.
3. **Galleries he can walk.** Three to six blocks wide, three to five high, with a level floor. They wind, fork and meet. Where three
   cracks meet there is a room. Now and then a great hall.
4. **Levels.** Four main levels near the height of the valley floor nearby, joined by sloping passages and by shafts. Under them the caves
   thin out, and some 340 blocks under the valley there are none. Deeper is solid rock for ever.
5. **Layers in the walls.** A gallery cuts through every rock layer it meets. It is wide in one rock and a narrow slot in the next, never
   closed. The bands of colour in the wall show which ore lies where (#570).
6. **Water.** Pools and lakes in rooms low down, and on one level under the valley floor a stream in the floor that runs from pool to pool.
   No cave lets a sea, a lake or a river run empty.
7. **Dark**, once the light engine's step 7 is in (`LIGHT.md`): daylight reaches 14 blocks in from a mouth.

Most caves take a few minutes to walk through. One in ten goes on for half an hour. Between two caves there is rock: he digs.

## 3. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| What is a crack? | An edge of a jittered grid of 64 blocks, a pure function of the seed and the place. It is a line on the map and stands upright through every layer (§4.1) | His words; a chunk reads 9 nodes and nothing farther away |
| Where does a crack become a cave? | On storeys 32 blocks apart, at fixed heights. One draw per crack and storey: a gallery, a sloping passage, or nothing (§4.3, §4.4) | No water is simulated; a level floor; every piece is a distance to a line, so every level of detail can ask it |
| Which storeys? | The valley's level nearby decides: full chance from 80 above it to 48 under it, thinning to nothing 336 under it (§4.3) | §12.22.9: the river nearby, if the cost allows. It costs one read of the maps per square of 512 blocks |
| How much? | Chance 0.30. Under that, systems stay apart; from about 0.37 they join into one (§5) | The sum [M] |
| What does the rock do? | One number per kind of rock, 0 to 4: the share of a gallery's width and height it keeps. Never closed (§4.5) | His words: through every layer, and no rules per rock |
| Where does it open? | Where a gallery meets a cliff; and at sinkholes, the one piece with no roof (§4.6) | #535 decision 1 and §12.22.9 |
| Water? | Only what the cave rule places: lakes in bowls, a stream in a closed channel. The sea's water stands above its bed and nowhere else (§4.7) | A piece that is closed by its shape needs no look at its neighbours and no simulation |
| The coarse levels and the far land? | They draw sinkholes, as the pits they are. Nothing else of a cave (§8.6) | The roof: a closed cave is never seen from outside |
| Today's caves? | Leave the game. They stay, frozen, as the caves of the picture tests' land (§9) | 77 tests and 40 pictures guard the drawing on that land [R]; they do not have to move |
