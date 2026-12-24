# A chest in a room and three in a yard: three variants

The same scene, spot, eye and size (960x540) in every picture, at noon (the
light of `--time 12:00`), rendered by the engine's own golden harness
(`a_chest_is_found_beside_planks`). No text in them. Every chest stands next to
plank blocks, so that it can be judged against the wood it is made of. Only the
chest's art changes between variants; the room (planks on three sides and a
roof, a stone floor) and the yard (a low wall of planks, a plank block beside
each chest) are the same.

- `chest_a_plain_*`: plain planks, the wall's own wood, in a dark frame with a lid seam and an iron latch.
- `chest_b_copper_*`: the same planks with a band of copper over the lid seam and a copper plate under the latch.
- `chest_c_dark_*`: darker wood than the wall behind it, in a still darker frame, with the same latch. This is the default in the pull request.

`*_room.png` is one chest against the back wall of a room; `*_yard.png` is three
in a row on grass.
