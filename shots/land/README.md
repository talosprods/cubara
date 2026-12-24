The division of land and sea (issue 569, `docs/LAND.md`): maps of the same three worlds before and after. No text in the pictures. Made with `cargo run --release -p cubara-world --example land_map -- map <rules> <seed> <x km> <z km> <km> 1024 <file>` on branch `feat/569-land`.

North is up. The sea is blue, darker where it is deeper; the land is coloured by its height (green low, brown high, white the highest) with the light from the north-west. "Before" is the land the game has today (rules `as-built`). "After" is the land behind the switch (`decided`): nothing in the game uses it yet.

**Version 4 (the sea's share, its arms, the islands in groups, the plateaus reshaped; on main with the lakes), `feat/569-land` after the merge of main aeb15090, pull request 605:**

| File | What |
|---|---|
| `land-512km-1000-before.png`, `land-512km-1000-after.png` | Seed 1000, the 512 km round the origin, 500 blocks a pixel. Islands are drawn pale here so that they show at this size |
| `land-512km-2000-before.png`, `land-512km-2000-after.png` | Seed 2000, the same |
| `land-512km-3000-before.png`, `land-512km-3000-after.png` | Seed 3000, the same |
| `land-64km-1000-before.png`, `land-64km-1000-after.png` | Seed 1000, a cut-out of 64 km round (16, 16) km, 62 blocks a pixel, from the finest map level |
| `land-64km-2000-before.png`, `land-64km-2000-after.png` | Seed 2000, 64 km round (32, -24) km: open sea with its islands |
| `land-64km-3000-before.png`, `land-64km-3000-after.png` | Seed 3000, 64 km round (8, 16) km |
| `land-128km-5000-islands-before.png`, `land-128km-5000-islands-after.png` | Seed 5000, 128 km round (-111, -133) km, 125 blocks a pixel: a group of islands in open sea. The pale dots are the lone islands, which only the finest map level draws as land |
| `land-64km-1000-shore-after.png` | Seed 1000, 64 km round (222, -32) km: the shore that was one smooth arc of 70 km in version 3, now as ragged as the others |
| `land-96km-3000-chains-after.png` | Seed 3000, 96 km round (208, -113) km: groups and chains of islands, where version 3 had a row running exactly west to east |
| `land-128km-6000-plateau-before.png`, `land-128km-6000-plateau-after.png` | Seed 6000, 128 km round (-111, -133) km: a plateau inside its ring of mountains, as it is shaped now. (Before, this place was another land: the picture is there for the place, not as the same plateau) |

**From a boat's height** (the game's own world, seed of the default world, at noon, the eye 3.5 blocks over the water, 1600 x 900; made with `--screenshot --eye X,Y,Z --look ... --time 12:00` on the branch with the game on the decided land):

| File | What |
|---|---|
| `boat-chain-of-islands-noon.png` | A chain of islands ahead: from (-37250, -83940), looking north. The nearest shore is about 1 km off |
| `boat-in-an-arm-noon.png` | In an arm of the sea: from (-2300, 41750), looking south along it. Land on the left about 1 km off, and the far shore as a line on the right |

Said plainly: from a boat the land is low. An island of a group stands some 15 to 40 blocks high, and an arm's shore is a flat strip, so both read as a thin dark band on the horizon and not as hills. The lone islands far out are the steep ones (110 to 150 blocks). Hills and ranges at the shore are step 5 of the design.

What to look for: before, the sea is about 45% of the world and lies round closed continents. After, it is 27% and winds into the land in arms of uneven width with ragged shores.

What changed from version 3:

- **The lone islands** far out are no longer alike. Each is 380 to 520 blocks in half width and up to 1.6 times as long, turned its own way, with an outline pulled at by three noises; two in five have a smaller one beside them and one in five has two. A cell is left out where high land is in sight anyway, and where a group's island lies.
- **The coast cut with a knife** (seed 1000, the peninsula near the right edge) came from the way an arm ended: by the land's broad shape alone, without the small shapes of a coast. It ends by the whole field now. A new test measures how a shore moves from line to line and was seen red on that coast (5.9 blocks of change, where every other coast has 10 or more).
- **The chain along the grid** (seed 3000): the noise the chains follow is read in a turned and bent frame now, and so are the blobs, so that no row runs along an axis.
- A group's island that stood too near the land to be allowed was left as land by a slip of a sign; it is a shoal now. That is why some arms show a paler streak of shallow water.

What changed from version 2 to 3:

- **The islands** no longer stand one to a cell. Most are in groups and chains near the land and in the arms, from rocks of some tens of blocks to islands of some km, with wide empty water between the groups. Far out a lone island stands in one cell of four (16 km), and a hash says which of the four.
- **A plateau** is stretched (1.3 to 2.1 times as long as wide) and turned, its ring is pulled at by three noises, and low rises cross its floor.
- **An arm ends** over a short stretch where the land rises to its depth. Before, it ended in a row of pools in a line across the plain.

**Islands by size**, counted on the finest map level every 32 blocks (what hangs together is one island), in squares of 96 km:

| Where | Sea | Under 100 blocks across | 100 to 300 | 300 to 1,000 | 1 to 3 km | Over 3 km |
|---|---|---|---|---|---|---|
| Seed 5000 round (-111, -133) km, a group in open sea | 8,429 km2 | 235 | 213 | 100 | 21 | 4 |
| Seed 3000 round (208, -113) km, groups and chains | 7,677 km2 | 175 | 150 | 70 | 21 | 5 |
| Seed 1000 round (60, -160) km, the northern sea | 8,636 km2 | 48 | 55 | 44 | 11 | 0 |
| Seed 2000 round (32, -24) km | 5,838 km2 | 55 | 47 | 34 | 6 | 1 |

No island stands within 2 km of a river's mouth: 0 of 1,475 mouths on eight seeds.

A lake or a salt pan in a plateau's lowest part is not in these pictures: the maps are drawn without the lakes, and the pans are step 4 of the design.

Measured on eight seeds (2,048 km each):

| | Before | After |
|---|---|---|
| Sea | 45.5% (43.8 to 48.7) | 27.6% (25.7 to 29.5) |
| Coast for every 1,000 km2 | 20.0 km | 24.1 km |
| Half the land lies within this of a sea | 32 km | 34 km |
| Half the sea lies within this of land (islands count) | 29 km | 11 km |
| The sea within 10 km of land | 19% | 49% |
| Sea with land in sight within three minutes of sailing | 51 to 69% | 99.4% (449 places short in 79,818; version 3 had 99.6%, the even lattice of version 2 99.9%) |
