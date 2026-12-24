The division of land and sea (issue 569, `docs/LAND.md`): maps of the same three worlds before and after. No text in the pictures. Made with `cargo run --release -p cubara-world --example land_map -- map <rules> <seed> <x km> <z km> <km> 1024 <file>` on branch `feat/569-land`.

North is up. The sea is blue, darker where it is deeper; the land is coloured by its height (green low, brown high, white the highest) with the light from the north-west. "Before" is the land the game has today (rules `as-built`). "After" is the land behind the switch (`decided`): nothing in the game uses it yet.

**After step 2 (the sea's share, its arms as reshaped, and the islands), commit 2b78d9c6 of `feat/569-land`:**

| File | What |
|---|---|
| `land-512km-1000-before.png`, `land-512km-1000-after.png` | Seed 1000, the 512 km round the origin, 500 blocks a pixel. An island is a pale dot of a pixel here |
| `land-512km-2000-before.png`, `land-512km-2000-after.png` | Seed 2000, the same |
| `land-512km-3000-before.png`, `land-512km-3000-after.png` | Seed 3000, the same |
| `land-64km-1000-before.png`, `land-64km-1000-after.png` | Seed 1000, a cut-out of 64 km round (16, 16) km, 62 blocks a pixel, from the finest map level |
| `land-64km-2000-before.png`, `land-64km-2000-after.png` | Seed 2000, 64 km round (32, -24) km: open sea with its islands |
| `land-64km-3000-before.png`, `land-64km-3000-after.png` | Seed 3000, 64 km round (8, 16) km |

What to look for: before, the sea is about 45% of the world and lies round closed continents. After, it is 27% and winds into the land in arms of uneven width with ragged shores, and the open sea has an island about every 8 km. In seed 1000 the pear-shaped water south-west of the middle is an inland sea (27 km), and the flat olive land in a ring of mountains west of it is a plateau 269 blocks above the sea, not a pit.

Known and not yet mended: the islands stand one to a cell of 8 km, so on the 64 km picture they read as an even scatter of round dots.

Measured on eight seeds (2,048 km each):

| | Before | After |
|---|---|---|
| Sea | 45.5% (43.8 to 48.7) | 27.4% (25.2 to 29.5) |
| Coast for every 1,000 km2 | 20.0 km | 26.4 km |
| Half the land lies within this of a sea | 32 km | 31 km |
| Half the sea lies within this of land (islands count) | 29 km | 10 km |
| The sea within 10 km of land | 19% | 52% |
| Sea with land in sight within three minutes of sailing | 51 to 69% | 99.9% (59 places short in 78,408) |
