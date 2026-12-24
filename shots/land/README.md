The division of land and sea (issue 569, `docs/LAND.md`): maps of the same three worlds before and after. No text in the pictures. Made with `cargo run --release -p cubara-world --example land_map -- map <rules> <seed> <x km> <z km> <km> 1024 <file>` on branch `feat/569-land`.

North is up. The sea is blue, darker where it is deeper; the land is coloured by its height (green low, brown high, white the highest) with the light from the north-west. "Before" is the land the game has today (rules `as-built`). "After" is the land behind the switch (`decided`): nothing in the game uses it yet.

**After step 1 (the sea's share and its arms), commit 7983ad9c and the one after it:**

| File | What |
|---|---|
| `land-512km-1000-before.png`, `land-512km-1000-after.png` | Seed 1000, the 512 km round the origin, 500 blocks a pixel |
| `land-512km-2000-before.png`, `land-512km-2000-after.png` | Seed 2000, the same |
| `land-512km-3000-before.png`, `land-512km-3000-after.png` | Seed 3000, the same |
| `land-64km-1000-before.png`, `land-64km-1000-after.png` | Seed 1000, a cut-out of 64 km round (16, 16) km: the head of an arm. 62 blocks a pixel |
| `land-64km-2000-before.png`, `land-64km-2000-after.png` | Seed 2000, 64 km round (32, -24) km: a strait between two basins of an arm |
| `land-64km-3000-before.png`, `land-64km-3000-after.png` | Seed 3000, 64 km round (8, 16) km: an arm with a side arm |

What to look for: before, the sea is about 45% of the world and lies round closed continents. After, it is 27% and winds into the land in arms. Islands are step 2 and are not in these pictures yet.

Measured on eight seeds (2,048 km each):

| | Before | After |
|---|---|---|
| Sea | 45.5% (43.8 to 48.7) | 27.3% (25.0 to 30.1) |
| Half the land lies within this of a sea | 32 km | 34 km |
| Half the sea lies within this of land | 29 km | 14 km |
| The sea within 10 km of land | 19% | 40% |
