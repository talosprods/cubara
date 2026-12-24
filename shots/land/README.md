The division of land and sea (issue 569, `docs/LAND.md`): maps of the same three worlds before and after. No text in the pictures. Made with `cargo run --release -p cubara-world --example land_map -- map <rules> <seed> <x km> <z km> <km> 1024 <file>` on branch `feat/569-land`.

North is up. The sea is blue, darker where it is deeper; the land is coloured by its height (green low, brown high, white the highest) with the light from the north-west. "Before" is the land the game has today (rules `as-built`). "After" is the land behind the switch (`decided`): nothing in the game uses it yet.

**Version 3 (the sea's share, its arms, the islands in groups, the plateaus reshaped), commit e3ed13e1 of `feat/569-land`:**

| File | What |
|---|---|
| `land-512km-1000-before.png`, `land-512km-1000-after.png` | Seed 1000, the 512 km round the origin, 500 blocks a pixel. Islands are drawn pale here so that they show at this size |
| `land-512km-2000-before.png`, `land-512km-2000-after.png` | Seed 2000, the same |
| `land-512km-3000-before.png`, `land-512km-3000-after.png` | Seed 3000, the same |
| `land-64km-1000-before.png`, `land-64km-1000-after.png` | Seed 1000, a cut-out of 64 km round (16, 16) km, 62 blocks a pixel, from the finest map level |
| `land-64km-2000-before.png`, `land-64km-2000-after.png` | Seed 2000, 64 km round (32, -24) km: open sea with its islands |
| `land-64km-3000-before.png`, `land-64km-3000-after.png` | Seed 3000, 64 km round (8, 16) km |
| `land-128km-5000-islands-before.png`, `land-128km-5000-islands-after.png` | Seed 5000, 128 km round (-111, -133) km, 125 blocks a pixel: a group of islands in open sea. The pale dots are the lone islands, which only the finest map level draws as land |
| `land-128km-6000-plateau-before.png`, `land-128km-6000-plateau-after.png` | Seed 6000, 128 km round (-111, -133) km: a plateau inside its ring of mountains, as it is shaped now. (Before, this place was another land: the picture is there for the place, not as the same plateau) |

What to look for: before, the sea is about 45% of the world and lies round closed continents. After, it is 27% and winds into the land in arms of uneven width with ragged shores.

What changed from version 2:

- **The islands** no longer stand one to a cell. Most are in groups and chains near the land and in the arms, from rocks of some tens of blocks to islands of some km, with outlines from the same kind of noise as the coast, and with wide empty water between the groups. Far out, and wherever no group is near, a lone island of about 1 km stands in one cell of four (16 km), and a hash says which of the four, so they stand in no rows. That lone island is what keeps land in sight.
- **A plateau** is stretched (1.3 to 2.1 times as long as wide) and turned, its ring is pulled at by three noises, and low rises cross its floor. The round olive disc of seed 1000 at (-178, 75) km is gone: with the new shape that cell holds no plateau.
- **An arm ends** over a short stretch where the land rises to its depth. Before, it ended in a row of pools, one in each hollow, in a line across the plain (seed 1000, west of the middle).
- **Islands by size**, counted on the finest map level every 32 blocks (what hangs together is one island), in squares of 96 km:

| Where | Sea | Under 100 blocks across | 100 to 300 | 300 to 1,000 | 1 to 3 km | Over 3 km |
|---|---|---|---|---|---|---|
| Seed 5000 round (-111, -133) km, a group in open sea | 8,325 km2 | 189 | 171 | 90 | 19 | 4 |
| Seed 1000 round (60, -160) km, the northern sea | 8,568 km2 | 57 | 49 | 53 | 3 | 0 |
| Seed 2000 round (32, -24) km | 5,788 km2 | 28 | 21 | 33 | 0 | 0 |
| Seed 3000 round the origin, mostly land | 1,597 km2 | 2 | 3 | 3 | 1 | 0 |

No island stands within 2 km of a river's mouth: 0 of 1,458 mouths on eight seeds.

A lake or a salt pan in a plateau's lowest part is not in these pictures: the maps are drawn without the lakes, and the pans are step 4 of the design.

Measured on eight seeds (2,048 km each):

| | Before | After |
|---|---|---|
| Sea | 45.5% (43.8 to 48.7) | 27.3% (25.4 to 29.3) |
| Coast for every 1,000 km2 | 20.0 km | 24.0 km |
| Half the land lies within this of a sea | 32 km | 35 km |
| Half the sea lies within this of land (islands count) | 29 km | 11 km |
| The sea within 10 km of land | 19% | 49% |
| Sea with land in sight within three minutes of sailing | 51 to 69% | 99.6% (325 places short in 79,057; with the even lattice of version 2 it was 99.9%) |
