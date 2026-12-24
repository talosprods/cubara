Pictures for issue 602 (a): does a player see a river step up beside a lake on the far terrain? Made with the real renderer at 1600x900, noon (`--time 12:00`), from the build of 8b5e2477 (the game's seed, world version 8), each from a player's eye standing on the ground (`--stand`). No text in the pictures.

The screenshot draws the game's seed only, so the two places are of that seed: its worst step on map level 2 and one from the middle of its list (the finder `the_held_lines_out_found` on `feat/602-far-lake-rivers`). The 59 blocks of the issue are on seed 5000.

- `worst-far-1500`: the lake at (-56926, -7372), water 285, radius 243; map level 2 starts a line 20.8 blocks over the lake's level at (-56836, -7236). From `--stand -55589,-8070`, 1,500 blocks away, looking at that point: it lies in the far terrain. No stand on the ground between 1,500 and 2,500 blocks has it in sight (the best is this one, with the ground 13 blocks in the way).
- `worst-near-800`: the same point from `--stand -56836,-8036`, 800 blocks south of it: inside the blocks.
- `ordinary-far-1500`: the lake at (117931, 47781), water 24, radius 248; map level 2 starts a line 2.7 blocks over the lake's level at (118133, 47952). From `--stand 116661,47659`, 1,500 blocks away.
- `ordinary-near-500`: the same point from `--stand 118133,47452`, 500 blocks south of it.

What they show: no step, in any of the four. It cannot be seen at these distances because nothing draws it. From 1 to 3 km the far terrain's quads are under 512 blocks wide and read map level 3, the level the blocks are made from; and a quad wider than 16 blocks draws no river line at all, only the lake. Map level 2 answers quads from 512 blocks, which at this size and the game's quad scale begin about 10 km from the eye; map level 1 from 2,048 blocks, about 40 km.
