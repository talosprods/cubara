# The islands of the new land: before and after

Issue 614, pull request 620. Made with the real renderer at 1600x900, noon, the default world, no text in the pictures. **Before** is main (198bd67a), **after** is the branch `fix/605-islands` with that main merged in (60056ece, world version 12), so a pair differs in the islands only. Both eyes of a pair stand at the same place and look the same way.

**What is not good yet, seen first:**

- The beach is grass down to the water. There is no sand, here or on the mainland.
- The bed shows through the shallows in bands of colour, one for each block of depth, with hard edges.
- The shore runs in straight, blocky stretches.
- There are holes with straight edges in the bed off the shore (`group-above-after`, left). Caves open there: the bed is at 18, the floor of the pit at -8 (issue 626).
- Before only: small dark triangles stand in the grass.

One of a group of islands, a beach that faces east at (-4687, 28800):

- `group-beach`: standing on the beach at a player's eye height, looking out to sea (`--stand -4696,28800 --look 1,-0.16,0.35`). Before, the ground stops at a wall: within 8 blocks of the edge the water is 76 blocks deep. After, the bed goes down about one block in fourteen and shines through.
- `group-water`: a swimmer's eye some 20 blocks off, looking back at the shore (`--eye -4665,21.9,28800 --look -1,0.03,0.12`). Before, the water is deep up to the very edge. After, the bed is in sight all the way in.
- `group-above`: from 44 blocks over the water, looking down on the same beach (`--eye -4650,64,28775 --look -0.55,-0.72,0.3`). Before, the island is a pillar in deep water, with a tree over the edge. After, it stands on a shelf that goes down in steps of one block.

A lone island, a beach that faces east at (62235, -61190), the same three views:

- `lone-beach`: standing on the beach (`--stand 62226,-61190 --look 1,-0.16,0.35`). Before, the water is deep from the edge on. After, the shelf shines through, and its end is a hard line where the floor falls away.
- `lone-water`: a swimmer's eye some 20 blocks off, looking back at the shore (`--eye 62257,21.9,-61190 --look -1,0.03,0.12`). Before, walls of earth of up to four blocks stand in deep water. After, the bed is in sight and most of the shore goes up a block at a time; a bank of two or three blocks is left on the right.
- `lone-above`: from 48 blocks over the water, looking down on the same beach (`--eye 62275,68,-61215 --look -0.55,-0.72,0.3`). Before, the island goes straight down into deep water. After, the shelf runs round it. Both show a cave's mouth right at the shore, a dry black hole with one row of earth between it and the sea; after, a pit in the bed lies just off it (issue 626).
