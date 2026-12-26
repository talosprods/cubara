# Flowing water

Status: design, 2026-12-23, on main `09861ae`. Steps S1 to S5, L1 and L2 of section 10
are built (2026-12-24); where the code came out differently, the text below says what is
built.
The rest is not. It is the design of block 3.2 (#344 to #347) and of what the generated
rivers, lakes and falls need so that they take part. It was merged from three designs written apart from each
other (the classic rules; whether a better fluid is worth it; what the player sees), each
with a prototype, and then read by two critics who ran the prototypes again and counted
the real world's rivers. Section 14 lists where the three designs disagreed and how each
point was settled; section 15 lists what the critics found that can wait.

Every number carries a label: **measured** (how), **repository** (file and line),
**source** (which), or **estimated**. Measurements were taken on the Linux laptop
(i7-8750H, GTX 1060), release builds, with other jobs possibly running: read them as
upper bounds. Nothing was run on the M3.

Section numbers of other documents are written `P3 §12.20` (`docs/PHASE3_ARCHITECTURE.md`),
`P2 §11.3` (`docs/PHASE2_ARCHITECTURE.md`), `MP §7.4` (`docs/PHASE2_MULTIPLAYER.md`).

## 1. The owner's words

- On the roadmap (2026-11-09): *"Water flows, as in the classic voxel game: sources and
  flowing water."* Caves may sit under water and open under water.
- 2026-12-21, on the world: *"denk vooral ook aan watervallen."*
- 2026-12-22, on caves: *"opzich ben ik niet tegen ondergrondse rivieren."*
- 2026-12-23: *"ook het grootste ding, maar een light engine en goede fluid simulation
  voor het water zouden nice zijn. daar kan je denk veel agent kracht voor gebruiken om
  dat lekker door te werken."* And: *"denk lekker alles diep uit met dure agents."*
- 2026-12-23, on gaps: *"heb genoeg dingen omschreven om helemaal uit te werken. alle
  gaten die nog open zijn lijken me logisch te vullen."* So no question in this document
  goes to him. Section 12 lists every choice a player would notice, with where its value
  stands in the code, so that his word can replace ours.

How we read them. He named the classic voxel game twice and "a good fluid simulation"
once. The good fluid here is the classic one made exact: the same on every machine, at
rest after every disturbance, with the generated seas, lakes, rivers and waterfalls
taking part, and drawn so that a river runs and a fall is white from a kilometre.
A fluid that keeps volume was specified, prototyped and measured, and is rejected
(decision D1).

## 2. What the player gets

- A bucket, made of three copper, takes a block of water from the sea, a lake or any
  river cell, however shallow, and places it as a source. Before the bucket is built (step B1), every flow
  starts by digging next to water the generator made.
- Dig a bank and the river runs into the trench, up to 7 blocks on the flat, without
  limit downhill. Dig a pit beside a stream and the stream turns to it.
- Lead water over an edge and it falls as a column, lands, and spreads 7 from where it
  lands. Close the breach, or take the source back, and all of it drains.
- A hole in the sea closes, and so does a bay dug into a corner of the shore. A
  straight trench from the sea or a lake is a stream 7 long, as in the classic voxel
  game, where the player places the sources himself: with the bucket he can.
- A dam across a river holds: the river stands against it and runs on below it. Take
  the dam out and the river is exactly as it was.
- A cave opened under the sea gets a falling column and streams on its floor.
- Generated rivers slope in one surface and run downstream. Where a river is steep it
  shows white; today's rivers seldom are (section 7.6).
- Generated waterfalls are sheets of falling water with a white foot, and a pale band on
  the cliff from far. The generator makes no waterfall yet: step G0 makes them, and
  everything about falls in this design is built after it.
- Still water away from moving water does not change by one pixel.
- The same flood on every machine, saved mid-way or not. Much water at once spreads
  more slowly; it never costs the frame more than a fixed small share.

## 3. Decisions

Each with its reason and what was rejected. D1 to D13, D20 and D21 are the simulation, D14 to D19
the picture.

**D1. Water is a level, not an amount: the classic rule set in full.** A source, flowing
levels 1 to 7, falling water; flowing water goes to the nearest drop; two sources make a
source. *Reason:* he asked for it, and in these rules a flow is a state: a waterfall
that runs for ever is cells that never change again. In every fluid that keeps volume a
flow is a process, paid for as long as it runs.
*Rejected, on measurements* (the fluid prototype, small boxes of at most 100 x 20 x 100
cells, the classic rules against a hybrid in which generated water is an endless
reservoir and moved water is finite, 8 or 64 units to the block):

| scene | classic: steps / cells asked / cells changed | hybrid, 8 units | hybrid, 64 units |
|---|---|---|---|
| dry cave 16 x 16 x 6 under the sea, one hole | 16 / 749 / 120 | 1,783 / 3.4 million / 85,630 | 2,725 / 8.2 million / 318,531 |
| pool of 768 blocks breached into a basin | 24 / 1,160 / 187 | 2,972 / 4.0 million / 101,232; 60% stays in the pool | 6,848 / 33 million / 1.45 million |
| a reservoir on a tower, falling 11 onto a plain | 22 / 574 / 86, at rest | never at rest: 58,399 changes by step 4,000 | never at rest: 966,917 changes by step 4,000 |
| sealed U-bend under a tank | not run | the far shaft stays dry | the same |

(measured; a "step" is 0.25 s.) The hybrid never rests where a reservoir meets open
land, so roadmap gate item 4 fails by construction; its result depends on the budget
(30 cells differ in the pool scene with a budget of 64); with 8 units a pool's surface
tilts one block in eight, and with 64 it costs 7 to 14 times more; it fills neither a
sealed tunnel nor a U-bend without a pressure search; and one small cave costs 1.3 to
4.8 MB of edits against 1.8 kB. Pressure and particles add a body-wide search or floats
on top of that. If draining is ever wanted, the form that fits this engine is one number
per generated lake, read by every level of detail: a project of its own, not blocked by
anything here. Nothing in this design stores an amount.

**D2. Pull form: creating a cell and keeping it are the same test.** A cell's next state
is a pure function `next(p)` of the cells round it; nothing writes into a neighbour.
The classic game creates a cell by a push that looks for drops and keeps it by a pull
that does not, which is why its settled state depends on history. Here water that is no
longer sent somewhere withdraws. *Reason:* it gives one settled state (section 5), and
that one property makes budgets, sleeping chunks, threads and shards harmless.
*Rejected:* push-and-keep (order-dependent: Rule 1).

**D3. Standing water first, moving water second.** The rule has two strata. Which cells
are standing water (sources and untouched generated water) is worked out from solid
cells and standing water alone. Moving cells are worked out from solid cells, standing
water and other moving cells. *Reason:* stratum one only grows and stratum two is a
shortest distance over it; that is the proof of section 5. A rule that makes lasting
water from passing states is refused by this decision: "a pit under falling water
becomes sources" reads falling cells and is out.

**D4. Generated water is pinned, in three classes.** A water cell whose block is
the one the generator has there (with or without an overlay entry saying so, D13) is never changed by the rule and never
scheduled for its own sake; it only feeds its neighbours. Its class is read, not
stored, from the one function that says what generated water stands in a cell,
`WorldGen::generated_water(x, y, z)` (7.1): above the column's bed that is the column
record's water, below it the cave's. `Still` where its `flow` is 0 (the sea, a lake, a
pool or a drowned cave under the ground), `Pool` where that is a giant canyon's own water
(`PHASE3_ARCHITECTURE.md` §12.21.13: its river stands in pools a block apart), or
`River(f)` where it is not 0 (a river, and a stream in a cave, which has its own direction
there), where `f` says how far its water reaches (D6).
*Rejected:* every generated water cell a plain source (#344 decision 4). Measured on a
river with one-block steps and a fall of 5: one touch, and 948 water cells become 1,109
under rule (b) and 1,139 under rule (c), with 21 new sources (the classic prototype,
`issue_rules_on_a_river`, rerun for this document). *Rejected:* block ids for river
fills (16 more ids in every river chunk's palette for a value the column already has).
*Rejected:* a canyon's pool that is `Still`, as it was at first. Over the lower pool an
open cell in a corner of the higher one has two of its cells beside it and still water
under it, which is a source by rule (c), and then the next: one block of the bed dug at a
ford, and 9,333 blocks of water had come over the pool below when it stopped, for good.

**D5. The generated world is at rest, and a test says so.** For every cell of the
untouched world, `next(cell) == cell`. Three things make it so:

- *No film on standing water.* An open cell directly over standing water takes no water
  from its sides. This keeps a river's upper stretch from spreading a sheet over the
  stretch one block lower, and ends a fall at the surface of the pool it lands in.
- *River cells never count for the two-source rule,* nor do the cells of a canyon's
  pools, and no source is ever made in a cell the generator filled with water (such a
  cell heals instead, D7).
- *At a waterfall the generator emits the cells the rule would make* (D8).

*Rejected:* "generated water reads as solid to a cell the generator left open". It
makes the untouched world a fixed point whatever the generator does, and it was
measured to do so (4 stale cells at a bare generated fall without it, 0 with it). But a
generated fall then has no falling cells at all, and the picture needs them (D17); and a
lake left facing a cave would stand as a silent wall of water where the at-rest test
would have named the place.

**D6. A river's top block reaches by how full it is.** A river cell under its column's
water top is full: reach 0, like a source. The top cell has

| `fill16` | 14 to 16 | 12, 13 | 10, 11 | 9 | 7, 8 | 5, 6 | 1 to 4 |
|---|---|---|---|---|---|---|---|
| reach `f` | 0 | 1 | 2 | 3 | 4 | 5 | 6 |

and a neighbour it feeds becomes `Flowing(f + 1)`. The table is the first flowing level
whose drawn height (12, 10, 9, 7, 5, 4, 2 sixteenths) is not above the cell's own
surface, capped at 6. *Reason:* water never stands higher beside a brook than in it, and
a top block of 14 behaves as a source does (a source is drawn at 14 and feeds level 1 at
12). The cap is there so that every river cell feeds at least the thinnest flow: a river
may be one block deep (repository: `river_ground.rs`, `blocks`: "the bed is at least one
block under that top"), and without the cap such a river with a nearly empty top block
would have no curtain at its fall. The price is one case: at `fill16` 1 the fed cell is
drawn at 2, a sixteenth above. *Rejected:* `min(6, (16 - fill16) / 2)` (a top block of 14
would feed like level 1 and its trench stand 4 sixteenths under it); always reach 0 (a
trench standing 11 sixteenths above a nearly empty brook).

**D7. Generated water heals.** An open or moving cell whose generated block is pinned
water becomes that water again when the cell below is solid or standing water and
enough of its neighbours stand: 2 of its four horizontal neighbours for still water
(pinned or source), 1 for a river (pinned). For a river cell a column round it also
counts whose river runs one step up, over its solid bed, or one step down, under an
open cell; and so does a column over a corner, where the generator's river has no way
round that corner. *Reason:* two is the classic two-source rule applied to the sea, so a hole in
the sea closes and a leak into an underwater room gives flowing water that goes away
when the leak is plugged. The classic game has no river with a level of its own; one
neighbour lets a river reclaim its bed from any side that still runs, so a dam taken
out leaves no scar. The steps count because 85% of river columns are
one block deep (measured: 16,030 of 18,844 river columns in three squares of 1,024
blocks, one seed, by the second critic): at a step such a cell has no river neighbour
in its own row, and without the extra count a dam taken out at a step leaves a falling
cell for good (measured by the first critic: 2 cells differ). A step down and a corner
were found by step S4, digging and damming at random in generated land: a brook one
block wide turns by running on over a corner, so four of its columns between a corner
and a step down stayed air for good once a dam over them was taken out (seed 2, at
195, 416, 171; on 30 squares of 512 blocks with rivers 28 cells would not have come back when
taken out alone). A corner that the river can go round does not count, or a pit
that a player walls off in a wide river without closing its corners would fill through
them. *Rejected:* healing from
any one of six faces for all generated water (an underwater room would turn to sea for
good at the first leak); two for rivers (a dam two thick leaves flowing cells for good);
no healing (a hole in the sea stays a hole).

**D8. A generated waterfall is cells from the start.** Where a column's water top `w`
has horizontal neighbours whose water tops are two or more rows higher, take the
highest such top, `n`. The generator gives the lower column `Flowing(f + 1)` at row `n`
(`f` the least reach among the neighbours' cells *in row `n`*; a deeper neighbour's
cell there is full, reach 0) and `Falling` in rows `w + 1` to `n - 1`. That is exactly
what `next` gives there (section 4.4), so the fall is at rest, looks the same before and
after anyone touches it, and a player's fall and a generated one are the same cells.
It moves generated blocks: one `WORLDGEN_VERSION`. **It waits for the generator to make
falls at all** (step G0; where a river falls is `MOUNTAINS.md`'s to say, in its section
"Where a river falls"): on main a river's level is a line with a slope, and no two
neighbouring river columns in 18,844 stand two rows apart (measured, as in D7).
*Rejected:* a bare wall of water at the lip, grown into a curtain by the first nearby
edit (the fall would change when someone places a torch beside it).

**D9. Snapshot per tick, results applied in position order.** All cells asked in a tick
are worked out from the same states and applied in ascending position order. D2 and D3
already make the *settled* state independent of order; the snapshot makes every
*intermediate* tick a function of the states alone, so the work could later be cut over
threads without changing a tick. It runs on one thread (D20).

**D10. The rule never reads the world; it reads cell codes through a window.** One
byte a cell per 16-block chunk, kept by the server, never saved or hashed, and unable to
change a result (section 6.4). Before a run of cells is worked out, the pointers to the
chunks round it are resolved once, so a read is an index into an array. *Reason:* a
cell read through the generator costs 0.35 to 4.4 microseconds and 35.8 cold
(repository: P3 §12.20, "A column asked alone"), and the rule reads tens of cells per
cell asked. A lookup in a map of chunks per read is no good either: measured by the
first critic, 4,327 ns a cell against 914 for an array. *Rejected:* `World` as the view
(#346 decision 9); a map lookup per read.

**D11. Water runs where level 0 can be drawn round a player, and waits beyond.** Cells
due in a chunk outside the fluid region are parked with that chunk and resume when a
player comes near. No catch-up code: moving water ends in the same state whenever it
resumes. The region is 12 chunks horizontally and 10 vertically round a player's chunk.
*Reason for a region:* the world has no bottom and caves at any depth; a breach could
otherwise run for thousands of blocks where nobody is, each new chunk at the
generator's cold price. *Reason for the numbers:* flowing water is drawn only at
level 0 (D19). Level 0's ring is 10 chunks (repository: `crates/world/src/node.rs:258`),
a coarser node that reaches inside the ring is split, so level 0 reaches 10 or 11 chunks
horizontally (`node.rs:262-275`). Vertically the rings are squashed by 2
(`crates/app/src/streaming.rs:47`): a level-1 node splits while its nearer row is 8
chunks or less from the eye's, and its farther row comes with it, so level 0 reaches 9
chunks (`node.rs:290-330`). With 12 and 10 no parked front ever stands inside what is
drawn, and 10 is also the height a client is told about (`VIEW_VERTICAL`: 9 for
level 0 and one more, `LIGHT.md` §9.1; whichever of the two designs lands first raises
it from 8, `crates/server/src/view.rs:95`). *What it costs, said
plainly:* a column poured off a cliff higher than 160 blocks parks 160 below the
player, a chunk beyond where level 0 ends; he sees it go on when he climbs down. And where standing
water is still being made when its cells park (the latch of section 5), the outcome
depends on where players stood. *Rejected:* water flows in every chunk state (#346
decision 4: unbounded); parking only at unloaded chunks (nothing enters `Unloaded` yet:
`chunk_state.rs`); the furnaces' radius of 4 chunks and 2 vertically (a 40-block fall
would hang in mid-air below the player who made it).

**D12. After a change, the cells asked are the reach of the rule.** A moving cell that
changed asks 5 cells; a change of solid or standing water, and every edit from outside,
asks 171 for moving water and 26 for standing water (section 4.5). *Rejected:* "itself
and its 6 neighbours" (#345 decision 4): measured, it leaves stale water in 210 of
1,000 random worlds under the core rule alone, and with rule (b) a pit dug beside a
source leaves 25 cells in a state the rule itself would change.

**D13. A drained cell is an ordinary changed block.** When a cell goes back to what
the generator has there, the server writes that block as it writes any edit, and the
client is told by the road every changed block takes: the live batch if he sees the
chunk, the backfill of the chunk's entries when it comes into view. So the overlay may
hold an entry equal to the generator, and such an entry means nothing: the rule reads
blocks, and a water block equal to the generator's is pinned whether an entry says so
or not. Such entries are dropped at load and at a shard's install: both go through
`load_chunk_edits`, which clears the chunk and keeps only what differs from the
generator. (A chunk whose last entry went while a shard was elsewhere is not in what
comes back; step S6 clears it.) The world hash folds chunk contents, not
entries (repository: `crates/sim/src/hash.rs:350`), so it does not see them. *Rejected:*
removing the entry at once on the server (the first draft). The server's replication is
built on an overlay that only grows: a client who saw a pool, was out of view while it
drained, and came back would be sent nothing and keep the pool for ever. A second road
that says "this entry is gone" would fix that, and a design that needs a second road is
too complicated. *The price:* a flood that drains leaves its cells in the overlay as air
until the next load: 118,328 cells for the largest flood measured, a few megabytes
(estimated).

**D14. One surface function, in absolute sixteenths, with one height per corner.** A
water top cell stands at `H = 16 * y + level16`. Round a corner the top cells are cut
into runs of heights within a block of each other; every cell of a run takes the run's
mean, and a wall stands between two runs (section 7.2). The mesher at every level, the
eye-under-water test and swimming read the same function. *Reason:* a generated river
changes row every time its level crosses a whole block; averaged by rows (#347
decision 1) it would show a step and a sliver of wall there. For the classic states the
two rules agree. *Rejected:* the mean over "the cells joined to this cell" (the first
draft): joined is not transitive, and tops at 0, 16, 16 and 32 round one corner gave
that corner the heights 10, 16 and 21, a hole in the surface.

**D15. Flow and foam are per face, in bits the water vertex has spare.** Direction,
speed and foam go in word 2; the vertex stage turns and scrolls the tile coordinate;
foam, the texture layer and whether the face is a fall's side reach the fragment stage
in the sixteen bits that a face's light, three half floats in two flat words, leaves
free. No new texture sample, no new varying, no uniform in the fragment stage, a vertex
of 16 bytes. *Rejected, measured* (section 8): foam interpolated
(+14% fragment time on the GTX 1060, and two more live values where the M3 is known to
mind them); a two-phase flow map (+34%).

**D16. Still water away from moving water does not change.** The sea and lakes keep
their 14/16 surface, their merged quads, colour and alpha. Foam is only where water
moves. Two exceptions, both beside moving water: a river's last columns before still
water (R2), and the pool's cells round a fall's foot, which rise to meet the fall and
carry foam that drifts away from it (7.3).

**D17. A fall is cells near and a water wall far, equally white at every distance.**
Level 0 draws the falling cells. Coarse voxel levels and the far terrain draw the riser
between two wet cells as water, and give it a fall's foam only where the river's record
says a fall is there (`rapid` 3 and a rise of two blocks or more); a sloping river's
risers are plain water. A fall's sides carry the same foam at level 0 as the coarse
wall does, so nothing changes colour where the levels swap. *Reason:* "denk vooral ook
aan watervallen", and at a kilometre only white reads. *Rejected:* foam on every riser
between wet coarse cells (the first draft: a river sloping 1 in 8 steps a block every
level-3 cell and would be a flight of white stairs from 160 blocks).

**D18. The translucent pass stays one pass and one shader, and draws water that
stands, then the tops of water that runs from the lowest up, then its sides; water that
runs from its outside only.** What stands is one `draw_indexed` and the sides are one; the
tops are one a node, in the order of their height. What runs has the same pipeline with
its back faces culled, so a running face's winding counts. *Reason:* a fall stands in
front of deep water by design; deep water has alpha 1, so when its node happens to be
drawn later it erases the fall, and from upstream the river's last blocks, through which
one sees the pool and the river below it. The pass cannot write depth (it reads depth as
a texture). Of two tops an eye sees from above, the higher is the nearer. From outside a
side is in front of every other face of its own water. From inside a face is always
behind another one of the same water: a fall's back is seen through the river above it,
and the top of the river past a bend in its slope is seen from below, through the slope
before it. Drawn later, the first lay over the river as a patch of falling streaks, and
the second by the order the nodes came in. (All of these were seen in step L2's
pictures.) An eye in the water sees every face. A fall's foot is water that stands,
though its foam drifts. *Rejected, measured:* one range with a gap of zeros (0.015 ms a
frame against 0.00007). *Rejected, seen:* every top before every side, still water's too
(the first draft): the lakes of the generated world do have walls, where a cave or a
cliff cuts them, one looks at those through the lake's top as often as from the cave, and
five goldens of still water changed.

**D19. Flowing water made by a player is drawn at level 0 only.** Coarse nodes and the
far terrain are made from the generator alone and do not read the edit overlay
(repository: `crates/world/src/world.rs`, `coarse_nodes_do_not_reflect_edits`), so a
player's water is seen to 160 blocks across and 144 up and down, as a player's tower
is. Generated falls are the generator's and are drawn at every distance. *Rejected for
this block:* carrying edits into coarse nodes. It is a change to the far terrain that
every kind of edit would want, and belongs in a design of its own; a column cut off 160
blocks below its maker is its first customer.

**D20. The water's work fits the frame: 256 moving cells a tick, on one thread, and
standing water outside that budget.** In single player the server's tick runs inside
the host's frame (repository: `crates/app/src/game.rs:787-835`), and the M3's CPU per
frame at the gate's eyes is 0.46 ms (`BENCHMARKS.md:334`). So the budget is what fits
well inside 1 ms: 256 cells at the measured 914 to 1,000 ns a cell on an array is about
0.25 ms. A step's cells are not all asked on the tick they fall due: the budget takes
256 a tick, 3,840 a step, which is more than the largest flood measured asks in any
step but its first (3,184; median 2,392). More water than that spreads more slowly, by
the same rule on every machine. Standing water (sources made, generated water healing)
has a queue of its own that is worked off whole every tick, because it is the one part
of the rule whose outcome depends on when a cell is asked (section 5): measured by the
first critic with one budget for everything, the same edits on the same ticks made 120,
30 or 21 sources at budgets of 2,048, 64 and 8. *Rejected:* 2,048 cells a tick on a
worker pool (the first draft: 9 ms a tick as specified, a pool the server does not have
and `crates/app/src/threads.rs` leaves no hardware thread for, and all of it on one
tick in fifteen).

**D21. One road for changed blocks, in batches.** `Effect::Edits { chunk, cells }`
carries block changes of one chunk, 4 bytes a cell. The fluid tick, the backfill of a
chunk coming into view and a join all send it, for water and for every other edit;
`Effect::Edit` stays for a single block. It carries block ids, not the rule's codes.
*Rejected:* a fluid effect of its own with the rule's code (it ties the wire to the
rule's table, and is a second road).

## 4. The rule

### 4.1 States and codes

The saved world keeps block ids, as #345 decision 1: `cubara:water` (a source, and what
the generator places for still and river water), `cubara:water_flowing_1` to `_7`,
`cubara:water_falling`. The rule works on one byte a cell, derived from the block, the
overlay and the column record:

| code | name | what it is |
|---|---|---|
| 0 | `Open` | air |
| 1 | `Solid` | any other block that is not water; and any cell a volcano's lava holds at the tick of the step (`holds`, `VOLCANOES.md` §6.4), whatever block is there |
| 2 | `Source` | `cubara:water` in the overlay where the generator has none |
| 3 | `Still` | generated sea or lake water, untouched: pinned |
| 4 | `Pool` | generated water of a giant canyon's own floor, untouched: pinned; it stands and heals as `Still` and is no source |
| 8 to 14 | `River(f)`, `f = code - 8` | generated river water, untouched: pinned; reach `f` (D6) |
| 17 to 23 | `Flowing(d)`, `d = code - 16` | moving water, `d` blocks from what feeds it |
| 24 | `Falling` | moving water with water above it |

`Flowing` and `Falling` may be the generator's own (a fall's curtain, D8) or an edit;
the rule treats both alike.

`cubara:water_open`, the hole a player hacks in the ice (`SEASONS.md` §7), has the code
of the `cubara:water` it stands for: `gen(p)` where the generator has water, `Source`
where it has none. So nothing flows when a hole is made or closes.

**Lava is rock to water.** A stream's `cubara:lava` is a block that is not water. The
lava in a volcano's pipe is no block: a level worked out from the tick, which holds the
air and the water cells under it. A cell it holds reads `Solid`, so water runs over
lava and never into it, and a water block the lava has risen over is water again when
the level has gone by. The generator puts no water where lava is (`VOLCANOES.md` §5.2
and §5.3), so D5 stands. The level moves without an edit, and that asks no cell
(section 13). Test, in whichever lands second of step S5 and that design's level:
`water_runs_over_lava_and_never_into_it` (a source beside a full pipe, and one over a
stream; seen red with `holds` left out of the code).

```
water(c)        c >= 2
standing(c)     Source, Still, Pool or River(_)
pinned(c)       Still, Pool or River(_)
source_like(c)  Source or Still            // what the two-source rule counts
feed(c)         0 for Source, Still, Pool, Falling;  f for River(f);  d for Flowing(d)
gen(p)          the code the generator alone gives at p: the class of generated_water(p) (D4), else Solid or Open
```

### 4.2 The rule, in two functions

```
fn standing_next(view, p) -> code or NONE:             // stratum 1. Reads Solid and standing cells only.
    c = view.cell(p)
    if c == Solid or standing(c):  return NONE
    below = view.cell(p - y);  g = view.gen(p)
    if pinned(g):                                       // heal (D7)
        n = the horizontal neighbours q with standing(cell(q))  if g is Still or Pool
            else river_beside(view, p)
        need = HEAL_STILL (2) if g is Still or Pool else HEAL_RIVER (1)
        if n >= need and (below == Solid or standing(below)):  return g
    else if not water(g):                               // two sources (classic)
        n = the horizontal neighbours that are source_like
        if n >= 2 and (below == Solid or source_like(below)):  return Source
    return NONE

fn river_beside(view, p) -> how many:                   // of the eight columns round p, where the river still runs
    runs(d)  =  pinned(cell(p + d))
                or cell(p + d) == Solid and cell(p + d + y) is a River                                  // a step up
                or cell(p + d) != Solid and not pinned(gen(p + d)) and cell(p + d - y) is a River       // a step down
    made(d)  =  one of gen(p + d - y), gen(p + d), gen(p + d + y) is a River
    return the sides d with runs(d)
           plus the corners d = (a, b) with runs(d) and neither made((a, 0)) nor made((0, b))

fn moving_next(view, p) -> code:                        // stratum 2
    c = view.cell(p)
    if c == Solid or standing(c):  return c            // never changed by the rule
    if water(view.cell(p + y)):    return Falling
    if standing(view.cell(p - y)): return Open         // no film on standing water
    best = 8
    for each horizontal direction k, n = p + dir[k]:
        cn = view.cell(n)
        if not water(cn):  continue
        if feed(cn) + 1 >= best:  continue
        if not (standing(cn) or view.cell(n - y) == Solid):  continue   // moving water over a drop only falls
        if not spreads(view, n, opposite(k)):  continue                 // 4.3
        best = feed(cn) + 1
    return Flowing(best) if best <= 7 else Open

next(p) = standing_next(p) if it is not NONE, else moving_next(p)      // what "at rest" means: next(p) == cell(p)
```

Integers and comparisons only. Neither function writes. A returned code is turned into
a block by the caller and written as any edit (D13). The two functions have a queue
each (6.1), because only the first can latch (section 5).

### 4.3 `spreads(n, k)`: toward the nearest drop

```
enterable(q) = cell(q) != Solid and not standing(cell(q))
drop(q)      = cell(q - y) != Solid                     // open, or any water, below
cost(n, k):
    q = n + dir[k]
    if not enterable(q):  return NONE
    if drop(q):           return 0
    breadth-first from q through enterable cells, never through n, at most 4 steps:
        the first step count (1 to 4) at which a cell r with drop(r) is reached
    else 1000
spreads(n, k) = cost(n, k) != NONE and cost(n, k) <= cost(n, j) for every j
```

It reads `Solid` and standing cells only, within 5 steps of `n` in its layer and the
layer below. So the 4-bit answer for a cell stays valid until solid or standing water
changes within that reach, and the cache may keep it (section 6.4). A cell over
standing water is a drop of cost 0 that itself stays `Open`: water runs to the shore of
a lake and ends there. (#345's text calls a drop "an open cell whose cell below is
neither solid nor a source"; in the classic game a cell over water is a drop too, and
without that water beside a lake does not run to it.)

### 4.4 What the rule gives at a generated fall

Take a lower column with water top `w` and an upstream neighbour with top `n >= w + 2`,
whose cell in row `n` is `River(f)`. The lower column's cell in row `n`: nothing above,
the cell below is not standing, the neighbour stands and its `cost` toward this cell is
0 (the cell below is not solid): `Flowing(f + 1)`. Rows `n - 1` down to `w + 1`: water
above: `Falling`. Row `w + 1` lies on pinned water and feeds nothing sideways, because
moving water feeds only from a solid floor. The lip feeds nothing either: the cell under
it is `Falling`. So the curtain is one column deep, and D8's formula is this state.

### 4.5 Who is asked after a change

`structural(old, new)`: whether the cell is solid changed, or whether it is standing
changed.

- Not structural (a moving cell appeared, changed level or went): the 4 horizontal
  neighbours and the cell below, for `moving_next`. 5 cells.
- Structural, and every edit from outside the rule:
  - for `moving_next`: the cell below, and every cell within 6 horizontal steps (the
    diamond `|dx| + |dz| <= 6`, 85 cells) in the cell's own layer and the layer above.
    171 cells. The same loop forgets the kept `spreads` answers of those cells;
  - for `standing_next`: the cell itself, the cell above, and the 8 cells round it in its
    own layer, the layer above and the layer below (they read this cell as the river
    beside them, a step up, a step down or over a corner). 26 cells. The cell itself,
    because nobody else asks a cell that a player takes out of the sea: without it the
    hole stays (T13).

Why 6: a cell reads a neighbour (1), the neighbour reads the cell it would spread into
(1), and the search goes 4 further; the floor of each is one layer down, so the readers
are in the same layer and the one above. The first critic derived the same set by hand
from every read path, and T10 derives it from the reads themselves: these cells and no
others. All six are needed: a source sees a pit five blocks away, and when one is dug
there the cells beside the source on its other side, six from the pit, are the ones that
dry up. With 5 they never hear of it (T4 digs a pit in every place within 7 blocks of a
source). The random volumes cannot tell: they pass at 3. Asking a cell with no water
near it costs about 30 ns (measured, the classic prototype) and changes nothing. The
standing rule for every later change: the set asked is derived from what the rule reads, and two tests are the
judge (T9 and T10).

## 5. Why any order gives the same water, and why it settles

**One settled state.** Fix the ground, the generator and the set of `Source` and pinned
cells. Stratum 1 is "add a cell when a condition on solid cells and already-added cells
holds": a monotone closure, so it has one least result `S` whatever the order. (What a
river's step down asks besides, that the column is not solid and that the generator has
no water in it at that height, is fixed too.) It never
shrinks: the rule never removes standing water, only an edit does. Given `S`, order the
other cells by height, highest first, and within a height by distance. `Falling` at a
height reads only whether the cell above is water. `Flowing(d)` reads feeders at the
same height with a strictly smaller `feed`, and whether cells below are solid or
standing, which is fixed. Nothing reads upward into moving water, and nothing at a
height reads a moving cell of the same or a greater distance. So the moving cells are
determined one height at a time from the top, and within a height one distance at a
time: one answer.

**Any order reaches it.** A stale cell rises by at least one level each time it is
asked and is gone at 8; a missing cell appears once its feeder is right. This is the
shortest-distance iteration, which reaches its fixed point under any fair order
(source: the 1983 paper "Distributed asynchronous computation of fixed points",
Mathematical Programming 27; from memory, not fetched). The classic prototype checks it the hard way: the same
disturbances worked off in place, one random cell at a time, end in the same bytes as
the stepped runs.

**The bound.** Let a disturbance add `S'` cells of standing water and reach `L` layers.
While standing water is being added, each step adds at least one cell: at most `S'`
steps. After that a layer is final 9 steps after the layer above it (1 for falling, 8
for the levels). So

    steps <= S' + 9 * L + 1
    ticks <= FLUID_TICK * steps + ceil(moving cells asked / FLUID_BUDGET)

Inside one fluid region `L` is at most 336 (21 chunks of 16), so a disturbance that
stays in the region settles within `S' + 3,025` steps, plus the ticks its cells wait
for the budget. Measured (the classic prototype,
rerun): worst 52 steps (13 s) for a lake let down a staircase slope, worst 36 over
1,000 random volumes; the tighter `S' + 8 * (H + 1)` was asserted on every disturbance
and never exceeded.

**A shaft without a bottom.** A column falls one block a step while its front is in the
region and parks at the region's lower edge. The work is one cell a step; the time is
unbounded only for as long as a player keeps following it down.

**What does depend on timing, said plainly.** Standing water is a latch: a source once
made stays when the sources that made it are taken away, and a healed cell stays when
the neighbours that healed it are walled off. If a player removes a source while the
closure it started is still spreading, fewer sources are made than if he had waited.
Three things could decide how far a closure gets before such an edit, and the design
treats them apart:

- *The tick of the edit.* The same inputs on the same ticks give the same result. That
  is Rule 1, and it holds.
- *The budget.* It must not decide, or another player's flood two kilometres away would
  change the outcome of your edit. So standing water is not under the moving budget: its
  queue is worked off whole every tick (D20, 6.3), and a closure advances one cell a
  fluid step whatever else is flowing. Test T40 is the first critic's case at three
  budgets: 120 sources each.
- *Parking.* A closure that reaches the region's edge waits there. An edit made while it
  waits meets fewer sources than it would have with a player nearby. This dependence is
  real and stays: the outcome can depend on where players stood. It needs standing water
  still being made 190 blocks from every player at the moment of the edit.

Moving water has no latch: for it "the budget defers without changing the answer" and
"a parked flow ends as if it had never parked" are exact always.

## 6. Running it

### 6.1 State

```rust
// crates/world/src/fluid.rs  (no GPU, no server: Rules 3 and 4)
pub const FLUID_TICK: u64 = 15;          // ticks between a change and its consequences (60 Hz: 0.25 s)
pub const FLUID_BUDGET: usize = 256;     // moving cells asked per tick, at most
pub const STANDING_CAP: usize = 4096;    // standing cells asked per tick; a guard, not a budget
pub const PARK_CAP: usize = 4096;        // entries moved to or from `parked` per tick
pub const FLUID_RADIUS_H: i32 = 12;      // chunks round a player, x and z
pub const FLUID_RADIUS_V: i32 = 10;      // chunks round a player, y
pub const HEAL_STILL: usize = 2;
pub const HEAL_RIVER: usize = 1;
pub const REACH: [u8; 17] = [6, 6, 6, 6, 6, 5, 5, 4, 4, 3, 2, 2, 1, 1, 0, 0, 0];  // by fill16; [0] unused

pub trait FluidView {
    fn cell(&self, p: [i32; 3]) -> u8;   // 4.1
    fn gen(&self, p: [i32; 3]) -> u8;
    fn spread(&self, n: [i32; 3]) -> u8 { spread_mask(self, n) }   // a view may keep the answers (6.4)
    fn rules(&self) -> Rules { Rules::GAME }                       // rules (b) and (c), each a flag
}
pub fn standing_next(view: &impl FluidView, p: [i32; 3]) -> Option<u8>;
pub fn moving_next(view: &impl FluidView, p: [i32; 3]) -> u8;
pub fn spread_mask(view: &impl FluidView, n: [i32; 3]) -> u8;          // 4 bits
pub fn dependents(p: [i32; 3], structural: bool, moving: impl FnMut([i32; 3]), standing: impl FnMut([i32; 3]));

pub enum Stratum { Standing, Moving }

pub struct FluidQueue {
    /// Cells to ask `moving_next`, by the tick they are due.
    ready: BTreeSet<(u64, [i32; 3])>,
    /// Cells to ask `standing_next`, by the tick they are due.
    standing: BTreeSet<(u64, [i32; 3])>,
    /// Cells of either kind due in chunks outside the fluid region.
    parked: BTreeSet<(ChunkCoord, Stratum, [i32; 3])>,
}

/// What a step works on: the server's world behind its cache (6.4), or a test's box.
pub trait FluidWorld {
    fn work_out(&mut self, stratum: Stratum, cells: &[(ChunkCoord, [i32; 3])]) -> Vec<Change>;
    fn set(&mut self, p: [i32; 3], code: u8);
}
/// 6.3 steps 2 to 5, the one implementation of them.
pub fn step(world: &mut impl FluidWorld, queue: &mut FluidQueue, now: u64, budget: usize,
            awake: impl Fn(ChunkCoord) -> bool) -> Stepped;
```

`spread_mask` is the rule of 4.3 worked out in one search from `n` instead of four: each
cell it reaches carries the directions its shortest ways begin with, so the nearest
drops name theirs. A test holds it to the four searches as 4.3 writes them.

`World` holds one `FluidQueue` behind its own `Arc`, as it holds the overlay
(repository: `world.rs:190-199`: a clone of `World` copies everything else in full, and
the server writes through `Arc::make_mut`). It is world state: saved, hashed, carried
by shards. There is no other fluid state; everything else is derived. Only the server
puts cells in it: a client's replica applies batches through `set_block`, which never
schedules, and its queue stays empty (test T41). For the save and the hash the three sets
read as one list in a fixed order (`FluidQueue::waiting`, each `Waiting` its stratum, its
place and the tick it is due, or none where it is parked).

### 6.2 The fluid region and parking

A chunk is *awake for water* when it is within `FLUID_RADIUS_H` chunks in x and z and
`FLUID_RADIUS_V` in y of a player's chunk. That is a pure function of player positions;
no table. On a shard a chunk is awake when it is assigned to the shard and near a
player whose position the shard was handed (6.6). A headless server with no player has
nothing awake: every cell parks at once, and the gate's script therefore keeps a
scripted player in place (T24).

- A cell popped from `ready` or `standing` whose chunk is not awake goes to `parked`.
- When the awake set changes (a player crosses a chunk border), the parked cells of
  every newly awake chunk go back to their queue at `now + FLUID_TICK`, chunks in
  ascending order of distance to the nearest player, ties by coordinate; at most
  `PARK_CAP` entries a tick move either way, the rest on the following ticks.
- A cell that is asked may *read* cells in a chunk that is not awake: the world is
  defined everywhere. It never writes there, because the cells it would change are in
  that chunk and are parked.

So water stops at the region's edge and goes on when someone comes. Moving water ends
where it would have; standing water does but for the latch (section 5). The dormancy
invariant of P2 §11.3 ("ends in the same state as one simulated continuously") holds
for moving water in its own words, with no catch-up.

A camera that is not the player (spectating) can look at parked water: the region
follows bodies, the view follows the camera.

### 6.3 One tick (`Server::tick_fluids`, after `tick_furnaces`)

1. If a player changed chunk, update the awake set and unpark (6.2).
2. **Standing water.** Pop from `standing` every entry due at or before `now`, up to
   `STANDING_CAP`. Work out `standing_next` for each from the same states; apply in
   ascending position order (step 5).
3. **Moving water.** Pop from `ready`, in order, entries due at or before `now` until
   `FLUID_BUDGET` distinct awake cells are collected. Sort by position, drop
   duplicates. Entries beyond the budget stay due and are taken on the next ticks: a
   step's cells are spread over its 15 ticks, and beyond 3,840 a step the water runs
   slower.
4. Resolve the window (6.4) for the collected cells, and work out `moving_next` for
   each from the same states, on the calling thread.
5. Apply in ascending position order. For each cell whose code changed: write the block
   (`World::set_block`, which schedules nothing), put it in the cache, which forgets the
   kept `spread` answers that read it when the change is structural, and schedule the
   dependents (4.5) at `now + FLUID_TICK` into the two queues. The cell goes into its
   chunk's batch.
6. Publish one `Effect::Edits { chunk, cells: Vec<(u16 /* local index */, BlockId)> }`
   per chunk touched, through `publish_at`.

`STANDING_CAP` is a guard against a runaway, not a budget: standing changes are few (a
closure adds one ring of cells a step), and the bench row of step S5 records the most
ever due on one tick; if play ever reaches the cap, the latch depends on the budget
again and the cap is raised.

Edits from outside (break, place, a leaf that falls, a sapling that grows or comes off)
go through one path, `Server::set_block`, and it through `World::edit(pos, block, now)`,
which writes the block and schedules the dependents of 4.5 -- unless the block it
replaces and the new one are no water and nothing the rule reads there can be wet
(`water_may_be_near`): no water among the edits within 6 blocks in the three rows the rule
reads (`EditMap::in_box`, which looks for *water*: a house is edits too), and no
generated column there with water that reaches those rows. In a desert nothing is built or
scheduled. The water's own writes, a load and a shard's install go through `set_block`
and schedule nothing; the last two bring their queue entries with them (a shard from S6
on), and the server drops its cached codes for the chunks they write and their 26
neighbours.

**Clients do not simulate water** (#346 decision 8 stands). A client applies a batch
through `set_block` and marks for re-meshing every chunk whose cells, or whose border
of one cell beyond (diagonals included, 7.1), hold a changed cell: up to 8 chunks for a
cell on a chunk's corner, each once a batch. The streamer (`NodeStreaming::invalidate`)
takes a frame's chunks together, with one snapshot, and skips those whose level-0 node is
neither selected nor drawn. A drawn chunk's new mesh is never given up: a search that does
not see the chunk (the water runs behind the player too) cancelled the job, and the old
mesh stood there until the next change.

### 6.4 The cache and the window

```rust
// crates/world/src/fluid/cells.rs: the world as the rule reads it
pub struct FluidCells { cell: [u8; 4096], gen: [u8; 4096], spread: [AtomicU8; 4096] }
/// The chunks round a run of cells, resolved once: a read is an index, not a lookup.
pub struct Window<'a> { lowest: ChunkCoord, chunks: [Option<&'a FluidCells>; 27] }

// crates/server/src/fluid.rs  (not world state: not saved, hashed, cloned or compared)
struct Cache { chunks: BTreeMap<ChunkCoord, Kept>, cap: usize, .. }
struct Kept { cells: Box<FluidCells>, used: u64 }
```

What a block is to the rule (`code_of`, `block_of`), a chunk's codes and the window are
the world's, so its own tests read the generated world through the game's window (T1).
The server has the cache alone. There is no slow road beside it: a `FluidView` straight on
`World` had no reader.

- A chunk's codes are built once (`World::fluid_cells`): one walk over its cells, by the
  one function that says what the generator has in a cell
  (`crates/world/src/worldgen/mod.rs`, `level0`) with the class of its water
  (`generated_water`: the 256 column records above the beds, a drowned cave below them),
  and the chunk's edits over it.
- The byte is the code without the lava. A window over a chunk within reach of a
  volcano's pipe asks `holds` first, once the tick's level is known
  (`World::lava_near`); a chunk more than 500 blocks from every pipe's axis asks
  nothing. So the cache needs no entry dropped when the level moves.
- **One owner.** The cache is the server's, and the server alone keeps it right: a single
  block, the water's or anybody's, is written into it with the world; a chunk written
  whole (a shard's install) is dropped with its 26 neighbours; a load begins with an empty
  one. `crates/world` cannot see it (Rule 3) and does not try. A block written into a
  chunk that is not kept counts as a structural change: nothing says what was there, and a
  neighbour that is kept may have read it.
- `spread` (the answer of `spread_mask`) is filled when first read.
- Collected cells are grouped by chunk; each group gets a `Window` of its 3 x 3 x 3
  chunks (a cell reads at most 6 blocks away), and a read is two shifts and an index.
- The cap is the awake region's own size for one player's front, not a guess: chunks
  dropped by age over the cap, oldest `last_used` first, ties by coordinate. Step S5
  sizes it from the measured "chunks touched a step" of the flood scenario, and the
  bench row holds "cache builds a tick, worst" with a limit.
- **One ahead.** Every tick the server works out one chunk that the first 256 waiting cells
  will read and that is not kept. A hole dug beside water is asked about 15 ticks later and
  may need eight chunks; so those are spread over the quarter second before anything moves,
  one a tick, and no frame pays for all of them.
- **It can never change a result.** Step 4 builds what is missing; nothing is put off
  because a chunk is not cached. A run after a load and an uninterrupted run are the
  same tick for tick (test T18, which installs a shard and loads mid-flow).

### 6.5 The overlay

- `EditMap` gains `remove` and `clear_chunk`, for load, for a shard's install (which
  must replace, not merge) and nothing else (D13). Both go through
  `World::load_chunk_edits`, which clears the chunk before it writes.
- **Backfill fetches, it does not walk the world.** Before S3 `refresh_view` walked
  every edit in the world on every chunk a player crossed, on the ground that "the world
  holds a handful of edits". One large flood is 118,328 entries. Now the slab that comes
  into view is a few boxes of chunks (`ClientView::newly_visible_boxes`), the overlay
  finds the edited chunks in a box from the regions the box overlaps
  (`EditMap::chunks_in`), and each goes as one `Effect::Edits` batch, as in a join's
  snapshot.
- **The copy, measured before anything was built on it.** The overlay shared each
  512-block region's edits as one map behind one `Arc`, and `insert` copied the whole
  region when a snapshot held it. The server holds few snapshots; the *client* holds one
  per mesh job and writes each batch on the frame thread. Measured in S3 (release build,
  GitHub's Linux machine, 100,000 water cells in one region, a snapshot held, the 256
  cells of one tick written): 0.48 ms, worst 2.8, where the limit was 0.25. With each
  chunk's edits a sorted list behind an `Arc` of its own: 0.04 ms, worst 0.06. So the
  share moved from the region to the chunk. What a client's frame pays while a flood
  runs is a bench row of S5, when there are floods.

### 6.6 Saved, hashed, sent, shared

- **Saved.** Moving cells are blocks in the overlay, written with their chunks.
  `level.ron` gains `fluid_ready`, `fluid_standing: Vec<(u64, [i32; 3])>` and
  `fluid_parked: Vec<(bool, [i32; 3])>` (true: it stands), sorted, each left out while it
  is empty. `FORMAT_VERSION` is 10 with them (`PHASE3_ARCHITECTURE.md` §12.27.4); older
  saves load with all three empty.
- **Hashed.** `WorldHash` folds the three sets, whole, in order, and nothing at all while
  no water waits: a world at rest hashes as it did. Not "the entries
  inside the hash region" (#346 decision 6): that region is the furnaces' radius and
  the fluid region is larger. The gate's replay also compares chunk contents over the
  fluid region, or water outside the furnaces' radius is not checked at all.
- **Sent.** `Effect::Edits` batches, 15 bytes a chunk and 4 a cell (D21), to every
  client that perceives the chunk, as any edit. The fluid region's height is the
  view's (`FLUID_RADIUS_V == VIEW_VERTICAL`, 10 chunks, asserted at compile time beside the two
  assertions `view.rs:108-115` already holds), so no water moves where a client near
  it is not told.
- **Shards (Rule 8).** A shard carries the queue entries of its chunks, and its install
  clears each chunk's overlay entries before writing them (D13). Water must cross a
  shard's edge, and that takes two things a sleeping chunk does not need, because the
  neighbour is in another host's world:
  - *asks routed.* A cell scheduled in a chunk the shard does not hold is reported and
    handed to that chunk's owner, which puts it in its own queue: the pattern the
    repository has for items that leave a shard (`escaped_entities`, `accept_entities`,
    `crates/server/src/shard.rs`);
  - *a margin to read.* A cell within 6 blocks of the seam reads the neighbour's cells.
    A shard is handed a read-only margin of 6 blocks of the neighbours' codes (a byte a
    cell) and the positions of the players near it, refreshed at each hand-off; a cell
    within 6 of the seam is asked only while the margin is fresh, and parked otherwise.

  That is step S7. From S6 until S7 lands, cells within 6 blocks of a seam are parked on
  a shard and water stops there; the test
  `water_crosses_a_shard_seam_in_both_directions` is written in S6, fails, is marked
  ignored with S7's name, and S7 is not done until the mark is gone.

### 6.7 Generated water in play

All run in the classic prototype unless marked.

- **A bank dug.** The opened cell is beside a pinned river cell. In the top layer it
  becomes `Flowing(f + 1)` and the trench runs `7 - f` blocks; one layer down it is
  beside a full cell and runs 7. Downhill it falls, and each landing starts a new 7.
  The river loses nothing. The trench never turns into sources, so a canal from a river
  is 7 long unless it goes downhill. From a lake or the sea it is the same for a
  straight trench of any width (measured by the first critic: trenches 1, 2 and 3 wide
  from a straight shore, levels 1 to 7, no source): each cell at the shore has one
  standing neighbour and the rule asks two. A dug cell in a corner of the shore has two
  and becomes a source, and a bay grows from there. In 85% of river columns there is no
  layer under the top to dig beside (D7's count); the trench then runs by the top
  block alone. **Right beside a step of the river nothing comes into the trench**: water
  runs to the nearest drop (4.3), and for that column it is the river's own step. (On
  the land of world version 9: [12, -492] and [364, -219] of seed 26719232079233006.
  The other eleven banks that the test digs fill, one to seven blocks.)
- **A river dammed.** The dam's blocks replace pinned cells and nothing else moves
  (measured: after 15 dam blocks, 15 cells differ from the generator). Taken out, every
  cell heals (measured: 0 differ, on a level stretch; at a step and at a corner of a
  brook by D7's extra counts, test T12).
- **A lake breached.** Water runs 7 out and on down the slope (measured: 47 flowing and
  10 falling cells on a staircase slope, all 1,575 lake cells standing). A lake is
  emptied only by filling it in.
- **A cave opened under the sea.** The opened cell has water above: `Falling`. The
  column lands, spreads up to 7 toward the nearest drop, falls again (measured: six
  breaches, 52 flowing and 63 falling cells, each settled within 23 steps). The sea
  loses nothing. Every cave under a river, a lake or the
  sea is dry (`CAVES.md` §4.7), with eight blocks of rock over it: the water stands on
  its bed until somebody digs through (T13).
- **Waterfalls.** Generated: D8, after step G0, where `MOUNTAINS.md` ("Where a river
  falls") puts them. A player's: any water led over an edge. The same cells.
- **Lakes** are in the blocks since world version 8 (#353), each at its own level, a
  closed basin's under the sea's too. To the rule they are the sea: `Still`, whatever
  their level. T1 walks land with lakes, T42 digs a trench from two.
- **Underground rivers and flooded caves** are generated water like any other: pinned,
  at rest if the generator seals or floods what faces them (test T1 names the place if
  it does not). Their class and their direction come from `WorldGen::generated_water`,
  which below a column's bed answers with the cave's water (`CAVES.md` §4.7): a pool
  and a drowned cave are `Still`, a stream is a `River` with its own direction. Nothing
  here assumes one body of water in a column, or that water sees the sky.

### 6.8 What the light can count on

The light design (`docs/LIGHT.md` §9.3, #574) counts on two things from this one. Both
are answered here, with the places where the second does not hold.

**1. Every water id carries the same `light` class.** It holds, by construction: the
nine ids are one material in `water.ron`, expanded by the registry, and `light` is a
field of the material, not of a state (step S1, test T38). A cell that changes level
(`Flowing(3)` to `Flowing(4)`, flowing to falling) changes no light at all. So a
draining sheet, which changes each of its cells up to 8 times, changes light once per
column: when the cell goes.

**2. Flow seldom moves the top of its column.** It holds for a flow that has settled,
always: a flow is a state, and a waterfall that runs for ever changes no cell (T39).
While water is on the move it holds in some places and not in others:

| case | the column's top | what it costs the light |
|---|---|---|
| any water under a roof, in a cave, under the sea's surface | does not move | nothing; exact |
| a sheet spreading in the open | rises one block, once per column, when the front arrives | one change per column of the front per step; the chunk is re-meshed by the flow anyway |
| a sheet draining in the open | falls one block, once per column, when the cell goes (not at each of its level changes) | the same |
| a column falling in the open | moves once, when the lip appears; the cells that follow are under it | one change for the whole fall, whatever its height |
| **a falling column draining in the open** | **falls one block every step, for as many steps as the fall is high** | the one chunk holding the front and its neighbours are asked 4 times a second while it drains: at the light's own 0.25 ms a chunk, at most 27 x 0.25 ms x 4 = 27 ms a second per fall, for `H / 4` seconds (estimated from the light design's number) |
| a hole in the sea healing, a dam's cells healing | moves once per column | as a sheet |
| a river's sloping top, a tapering edge | never: sixteenths are drawn, the row does not change | nothing |
| a generated fall | part of the generated world: the lower column's water top is the lip's row (`fall_top`, R3; where falls lie: `MOUNTAINS.md`, "Where a river falls"), not the pool's | the light's `land_top` must read `fall_top` where it is set; no cost per frame |
| water parked outside the fluid region | does not move | nothing |

What the rule does not do: no cell dries up and comes back again and again. A cell
changes a bounded number of times per disturbance (section 5), and nothing repeats
without a new edit. The light design's bad case, "a flow that dries up again and again
at a column's top", needs a player (or, later, a machine) editing again and again; the
fluid budget bounds it at 256 moving cells asked a tick (the light design assumed
4,096).

Two numbers for the light's own budget: a large flood changed 773 cells a step
(measured, the 792-block lake over open terraces, nearly all of them column tops), and
all of it lies within 192 blocks across and 160 up and down of a player.

One thing the light must not assume: that a chunk is touched once per fluid step. A
step's cells are spread over its 15 ticks (D20), so a chunk under a wide front gets a
batch on many of them. The light gathers by its own clock: it relights a chunk at most
once per `FLUID_TICK`. `docs/LIGHT.md` §9.3 says "4,096 cells a tick" and "a chunk is
lit at most once a step"; this document's numbers are the ones to carry, and the
light's pull request takes them over.

**3. Both designs rewrite the water vertex and its shader.** The light gives water one
light value a face and works tile coordinates out from the position; this design puts
flow, speed and foam in word 2 and a flat word in the fragment stage (7.3). They fit
together: the light a face gets is worked out in the vertex stage, and its flat words
have room for foam and layer (D15), so the count of interpolants does not rise; foam is
mixed into the colour *before* the light multiplies it, at every level and in the far terrain's per-vertex colour, so an
underground river's foam is as dark as its water. Step L2 and the light's "free the
bits" step both edit `crates/voxel/src/mesh.rs`, `vertex_decode.wgsl`, `water.wgsl` and
P3 §5's table: they are not built at the same time, and whichever lands second rebases.

## 7. The picture

### 7.1 What the simulation and the generator hand over

Three numbers for every water cell, from one function in `crates/voxel` (the mesher is
there, and `crates/world` depends on it, not the other way round):

```rust
// crates/voxel/src/water.rs
pub struct WaterCell { pub level16: u8 /* 1..=16 */, pub flow: u8 /* 0..=9 */, pub speed: u8 /* 0..=3 */ }
pub struct GenWater { pub top: i32, pub fill16: u8, pub flow: u8 /* 0..=8 */ }   // and `rapid`, 0..=3, from R4 on
pub trait WaterView {
    fn block(&self, p: [i32; 3]) -> BlockId;
    /// What the generator has in the cell, where it is untouched generated water:
    /// `WorldGen::generated_water`.
    fn generated(&self, p: [i32; 3]) -> Option<GenWater>;
}
pub fn cell(view: &impl WaterView, p: [i32; 3]) -> Option<WaterCell>;
pub fn surface_at(view: &impl WaterView, p: [i32; 3], fx: u8, fz: u8) -> Option<i32>;  // absolute sixteenths
```

**One function says what generated water stands in a cell**:
`WorldGen::generated_water(x, y, z) -> Option<GenWater>`, in `crates/world`. Above the
column's bed it answers from the column record (`water_top`, `fill16`, `flow`, and
`rapid` of R4), for every cell from the bed up to the water's top. Below the bed it
answers from the cave there (`CAVES.md` §4.7 and §8.2): a pool in a bowl and a drowned
cave with their own `top` and `flow` 0, a stream on the river storey with its own
`top`, `fill16` and direction, `rapid` 0. The rule's class of a cell (D4, `gen`), the
mesher's level and flow, and the eye, the breath and the walk (step L5) all read this
one answer, so a lake under dry ground, or a stream under a river, is no special case
anywhere. The column record's `water_top`, `fill16` and `flow` stay the surface
water's. A chunk's job has both halves at hand: its 256 column records, and the cave's
pieces in its scratch.

| water | `level16` | `flow` | `speed` |
|---|---|---|---|
| any cell with water above it | 16 | as below | as below |
| generated still water, top cell | 14 | 0 | 0 |
| generated river or cave stream, top cell | `fill16` | its `flow`, 1 to 8: the column's above the bed, the stream's own below it | by `rapid`: 0, 1, 2, 2 |
| a source (an edit) | 14 | 0 | 0 |
| `Flowing(1..=7)` | 12, 10, 9, 7, 5, 4, 2 | the compass direction of the sum below; 0 if it is zero | 0 |
| `Falling` | 16 | 9 | 3 |

For `Flowing`, the sum over the four horizontal neighbours `n` in the same row of
`(level16(self) - level16(n)) * direction(n)` for a water neighbour, plus
`level16(self) * direction(n)` for an open neighbour with nothing solid under it (the
edge the water pours off). Integers only; the compass order is `river_ground::compass`'s
(1 = +x, counting toward +z). Speeds are 1, 2, 3 and 4 blocks a second.

*As built in step L8*, for water that flows by the rule: `water::cell` is not there yet.
The mesher is the only one that asks which way water runs, so its own `way`
(`crates/voxel/src/stream.rs`) is the one function. It differs from the sum above in two
things (7.3): where rock or dry ground is on one side, the side across from it counts for
both, and a block runs as it and the eight round it are pulled together. When a second reader comes (the eye and the walk of
L5, a current), `way` moves to `water::cell` and both ask that (T36).

**Swimming reads the drawn surface, in the same step that draws it** (L5). Today a
player is in water when his box overlaps a water cell and under water when his eye's
cell is water (P3 §9.32), and both agree with the picture because everything stands at
14/16. Once a river is drawn at its `fill16` they would not: wading where the top block
is 5 sixteenths full, the eye is in a water cell and 5 sixteenths above the surface, and
the breath would run with the head in the air. So the simulation's two questions read
`surface_at` (integers, so Rule 1 holds):

- *under water:* the eye is below the surface of its column;
- *in water* (slowed, can swim, no jump off the bed): the surface of the column the
  feet stand in is at least `WADE_DEPTH_16THS = 8` above the feet. A film of flowing
  water 2 to 7 sixteenths deep is walked through like wet ground;
- *a fall is broken* by water at least a block deep at the landing column, standing or
  moving, as today.

Floating items and boats read the same function later: `flow` is the way a current
would push, 9 is down. Whether there is a push, and how strong, is not in this block.

The mesher needs these for a node's cells and one cell beyond the lattice on every
side, diagonals included (today a cell outside is only open, water or solid:
`crates/voxel/src/voxel.rs:89`).

What the generator must change in the column record, each with a test:

- **R1. `fill16` is what is drawn.** Still water reports 14, not 16 (today 16 is read by
  nothing but the record's own tests, and the sea is drawn at 14 by a constant).
- **R2. A river meets still water within a sixteenth.** In a river's last columns the
  water is the higher of its own level and the still water's drawn one; today a line
  ending at the sea's level gives `fill16 = 1` in the sea's own block, 13 sixteenths
  under the sea it runs into.
- **R3. A fall is cells:** D8, after step G0 gives the river line its falls (which record holds one, on which map level, and how
  often: `MOUNTAINS.md`, "Where a river falls"). The column record gains the lip's row and level
  (`fall_top: Option<i32>`, `fall_lip: u8`), and
  `no_generated_water_faces_air_below_its_top` is told that a curtain's cells face the
  air.
- **R4. `rapid`,** 0 to 3, for a column's step to the next column downstream and for a
  coarse cell or far quad (the steepest stretch of the line inside it): 0 under 3/16 of
  a block a block, 1 from 3/16, 2 from 8/16, 3 a fall.

R1 does not touch the rule (a still cell's class comes from `flow`, not `fill16`). R2
gives mouth columns a top of 14: reach 0, and still never counted for the two-source
rule. R3 is the one place the picture's first wish and the rule disagreed: the picture
asked for falling water up to the upper column's top, full height; the rule gives a
flowing lip there (4.4). The rule decides, and the surface function draws the lip as a
slope from the river into the fall.

### 7.2 The surface

A **top cell** is a water cell with no water above it, standing at
`H = 16 * y + level16`.

**The height of a corner is a function of the corner, not of the cell.** Round a corner
stand four columns. Take the top cells of those columns that lie in the rows a surface
could share (each column's top cell, where it has one), and add a member at `16 * y` for
each column whose cell in a top cell's row `y` is open with a solid cell under it (the
ground a sheet tapers to). Sort the members by height and cut the list wherever two
neighbours in it differ by more than 16. Each piece is a **run**.

1. Every top cell of a run takes one height at this corner: the mean of the run's
   members, rounded down.
2. If a column round the corner holds water with water above it in the row of the
   run's highest top cell, and that column's own top cell is not in the run (a column
   falling past), the run's height at this corner is the top of that row,
   `16 * (y + 1)`: the surface rises to meet the fall.
3. Between two runs at a corner stands a wall: the higher run's cells draw their side
   faces down to the lower run. Within a run no side face is drawn.

*As built in step L8*, two things more. Where water that stands is in the run, the run takes
*its* height and not the mean: the greedy pass lays a lake at one level, and a brook that
leaves it must not leave a slit. And where water goes over an edge, the run is 5 sixteenths
lower there: it bends before it falls (7.3).

So every cell round a corner agrees on its height or has a wall between (test T29b).
Solid cells take no part, so water does not climb a bank. An open cell over water or
over a drop is no member, so a lip is not pulled down. The generated world has no open
cell on a solid floor beside still water (the seal test,
`crates/world/src/worldgen/mod.rs:6693-6790`), so the taper never touches the sea.

A top cell's face is one quad through its four corners, split along the diagonal whose
two corners differ least (the first diagonal when alike). A top cell is **flat** when
its four corners are at its own height; flat cells merge greedily when they have the
same height, flow, speed and foam; any other top is one quad a cell. So the open sea is
today's mesh, byte for byte.

A corner at absolute height `H` is written with lattice `y = ceil(H / 16)` and
`drop_16ths = 16 * y - H`: no new bits.

**Every level uses this function.** #347 decision 4 drew coarse water flat. With a
`fill16` per coarse cell, two wet cells in one row would stand at different heights
with no face between them: a slit half a block high where a river slopes 1 in 8 at
level 2. So a coarse river cell's corners are the same run means over coarse cells (a
quad a river cell; the sea stays merged). Across a border to a coarser node, the finer
node's border corners take the coarse cell's level, as the ground's morph ends on its
parent (test T29c).

Water does not morph, and ground does, over 96 to 160 blocks
(`crates/world/src/morph.rs:7-15`). A fall's sheet stands one column out from the
cliff; a parent cell taking the upper level would lift the ground through it. So a
column with `fall_top` set, the lip column upstream of it and the eight round each do
not morph: they swap, as a column with a tree does (`morph.rs:23-27`'s list gains them
in step L6).

### 7.3 The vertex, flow and foam

*As built in steps L2 and L8 (`crates/voxel/src/stream.rs`, `water.rs`, `water.wgsl`).
The first draft had one foam a face and a texture for each foam; in the pictures of
2026-12-24 every change then showed as a straight edge on a block's border.*

A water vertex (16 bytes, unchanged) has where an opaque one has its morph and its
parent:

| word | field |
|---|---|
| 2 | `speed` 2 bits, `drop_16ths` 4, `flow_dir` 4 (0 stands, 1 to 8 the compass, 9 falls, 10 to 13 spreads from a fall's foot) |
| 3 | `foam` 4, `shift_x` and `shift_z` 5 each, `sheet` 2, `run` or a fall's `lane` 4, `beside` 8, `thin` 4 |

The light it is in lies where a block's vertex has it, in words 0 and 1, and belongs to
the corner too (`LIGHT.md` section 9.2).

`speed`, `sheet`, `lane` and `beside` are one for a face; **`foam`, `run`, `thin` and, over
the ground, `flow_dir` belong to the corner** and go evenly from corner to corner, as its
height does (7.2).
So a sheet has no line on it where a lake becomes a stream (`run` 0 is a lake), where
foam begins, or where it ends on open ground (`thin`: the thinner the clearer).

The pattern is one tile of 8 x 8 blocks made at start (`flow_tile.rs`), read twice at two
speeds. Foam is not a texture but a threshold: where the pattern and the corner's foam
together pass one, so more foam covers more and is not whiter. From where a texel is
under a pixel it is the mean of that, worked out: a sample there is a mean of texels
already, a mean seldom passes anything, and foam was a tenth too dim halfway. Where a
point lies on the tile follows from its place alone:

```
f     = FLOW[flow_dir]
along = dot(p.xz, f) - p.y / 2            // tops and walls alike
aside = dot(p.xz, perp(f))
```

A wall takes the ways of the corners it hangs from, or the way it looks where the water
passes along it. So the streaks of a top run on over its edge, down the wall and over the
next top, without a tear, and what falls shows them twice as long and twice as fast. For
that a sheet has **one** speed (2 blocks a second, 4 where it falls). Its walls have most
of their light from above, or each step would show a dark side.

A block runs from its higher neighbours to its lower ones, and over an edge. Where rock
or dry ground is on one side, the side across from it counts for both, so the blocks along
a wall run as those beside them do and water that spreads is a fan. Counted as level, each
turned by 45 degrees from the next, and the pattern was parquet.

**No wall stands out of a sheet.** A block with water above it draws its walls only up
to where the sheet over it comes down: down a step in shallow water the sheet slants into
the block below, and a wall up to the block's top stood out of it as a white dash at every
step.

**The way is asked of the corner**: the four by four columns round it are pulled *together*,
of each the surface no more than a block up or down for every block aside. Whoever has the
corner gets one answer, and the shader lets the streaks of one way go over into those of
the next between two corners (`ways` in `water.wgsl`), as far apart in tone as one pattern
is, so that a turn is no calm patch. With a way for each block a stream down natural steps
was a herringbone: a block at the side of a step has an edge to go over sideways too, and
its streaks broke off on its border. Taking the mean of three by three blocks made the
turns fewer, and each still was a cut.

**A spring is the top of its stream** (`stream.rs`, `spring`): water that stands, that feeds
water that runs, and that is of no pool, which is two blocks wide both ways. So what a
player pours on a slope, one block or a few in a row, slopes into the sheet; drawn as a lake
is, it was a cube on the hill. The greedy pass is told that it runs. A lake keeps every
block of its own.

| corner of running water | height | run | foam | thin |
|---|---|---|---|---|
| beside water that stands | that water's | 0 | 0 | 0 |
| on the flat | the mean round it | 2 | 0 | 0 |
| on a slope of one-block steps | the mean: one slanting sheet | 7 | 2 | 0 |
| on a rim over open ground | the mean with the ground | as above | 0 | 7, and 13 at its foot |
| where it goes over an edge | 5 sixteenths lower: it bends | 9 | 4 | 0 |
| where a fall comes down | the top of that row | 11 | 9, a block on 5 | 0 |

The first draft's foams, for the falls and rivers that are generated (L4, L6):

| foam | where |
|---|---|
| 3 | every still top cell within one block of a fall's foot |
| 2 | every side face of a fall, at level 0, at coarse levels and in the far terrain alike; a river top with `rapid` 2; a `Flowing` top a player's water made whose next cell downstream is solid in its row; a river top whose next cell downstream is solid *by an edit* (a dam, a pier) |
| 1 | a river top with `rapid` 1; a fall's lip, unless the river there has more; every still top cell two blocks from a foot |
| 0 | everything else: all other still water, a sloping river's risers at coarse levels, a river's banks |

A coarse or far riser between two wet cells is a fall's side, foam 2, only where the
higher cell's `rapid` is 3 and the rise is two blocks or more. Otherwise it is plain
water with the foam of the top it belongs to.

A generated river's own stair of banks gives no piling foam: a river runs in one of 8
directions and its bank steps into the channel every few blocks; only a block a player
put there counts.

The foot's cells are still water, and still water does not scroll. So that their foam
is not one white blotch repeated per block and standing still, a foot cell carries the
`flow_dir` pointing away from the foot (its eight neighbours are the eight compass
directions; a cell beside a wide foot takes the direction away from the nearest foot
cell) at speed 0: the foam drifts outward at a block a second.

**A fall's alpha is its own.** The water shader's opacity is measured to the opaque
scene *behind* the fragment (`water.wgsl:168-173`): right for the sea, whose bed is
behind it; wrong for a sheet one block thick, which would be solid against the sky and
change pixel by pixel with what stands behind it. A side face of moving water
(`flow_dir` 9, one bit of the flat word) skips that term and takes `fall_alpha`, 1 by
default: opaque (it was 0.65, the shore's own alpha, before round 2 of the look). One face of a sheet is all that is drawn of
it (D18), so that is what the player sees, whether the sheet hangs free or runs down
rock. (The first draft counted on a front and a back face of 0.41 each; against rock
there is no back face, and the soil behind turned the fall mauve.)

**What runs is as dense whatever lies under it.** A lake's opacity follows the way
through it to the ground behind. Under a slanting sheet lie the tops and the sides of the
steps, grass and soil, and through a sheet that let a third through they were read: dark
triangles in rows across every stream. So running water has `run_alpha` (0.88) over its
whole width, and is clear only where it is thin, toward its banks. A corner that barely
runs comes to that from a lake's opacity, so no line shows where a lake becomes a river;
falls stay opaque, and from under water nothing changed.

### 7.4 Falls by distance

| distance | what draws it | what the player sees |
|---|---|---|
| 2 to 160 (144 up and down) | falling cells, foam 2, scrolling down at 4 blocks a second | a pale streaked sheet, the rock behind showing through, a white foot drifting out over the pool |
| 160 to 1,024 | levels 1 to 3: the riser between two wet coarse columns at a recorded fall, with a push and foam 2 | the same pale band over the rock |
| past 1,024 | the far terrain's wall between two wet quads (already a water face: `crates/world/src/far.rs:1326-1345`), foam 2 at a recorded fall; tops at their `fill16` | a pale band, still |
| a river too narrow for the cell | the cell's rock riser tinted toward foam by `fall_share`, the river's width over the cell's | a faint pale streak on the cliff |

The push (`Vertex::with_shift`) draws the wall a sixteenth of a block along its normal, in front of the rock
riser in the same plane (at 1,024 blocks that is about 6e-9 of reversed depth, a
thousand times a 32-bit float's step there: estimated).

A river is drawn at a coarse cell of `w` when it is at least `w / 2` wide
(P3 §12.20). Steep ground is headwater ground: the rivers that fall are the narrow
ones, and by that rule a brook's fall would be gone at 288 blocks. The foam rule of 7.3
answers it by its own principle (the share of white is the same at every distance):
where a cell's river is too narrow to draw but its line has a fall inside the cell, the
cell's rock riser is tinted by the fall's foam times the river's share of the cell's
width. Nothing is drawn wider than it is, and a brook's fall is a faint streak at a
kilometre instead of nothing.

The far face keeps these in bits that are free on it (`FarFace::pack`,
`crates/render/src/far.rs:228-245`): on a water face, foam in 2 bits and `fill16` in 4
bits of word 2 (not read for water today: `far.wgsl:344`); the rock riser's tint in 3
bits of a wall's word 2, because the canyons' rocks took the spare bits of word 0. The
one table of a far face's bits is `PHASE3_ARCHITECTURE.md` §12.27.2.

### 7.5 Shores and under water

Shores do not change: alpha 0.65 where the way through the water is short, rising to 1
at 48 blocks. The eye is under water by the surface it sees: its cell is water, and
either the cell above is water or the eye is below `surface_at` at its `x, z`. The
picture's test and the simulation's (7.1) are the same function, so the breath and the
picture agree. The view under water keeps its numbers in a river. Inside a fall's
sheet the whole frame turns to the under-water view for the frames the eye is in the
cell, as in the classic voxel game.

### 7.6 What the real rivers hold today

Counted by the second critic on main `09861ae`: every column of three squares of 1,024
x 1,024 blocks, one seed (a sample, not a census).

| | all three squares |
|---|---|
| river columns | 18,844 |
| neighbouring river columns one row apart | 301 of 31,799 pairs (0.95%) |
| ... two rows or more apart (a fall) | 0 |
| river columns one block deep | 16,030 (85%) |
| top block `fill16` 14 to 16 (a trench from it runs 7) | 3,344 (17.7%) |
| top block `fill16` 1 to 4 (a trench runs 1) | 4,710 (25.0%) |
| river columns beside still water | 0 |

What follows. There is no generated fall and almost no rapid on main, so the white of
this design shows on rivers only after step G0 gives the river line its drops; that
step ends with a census (falls per kilometre of river, by height and by width, three
seeds), and the looks of falls are judged on places that exist. No river mouth lay in
the squares, so R2 is unchecked. A trench from a brook's top layer runs anything from 1
to 7 blocks by a number the player cannot see (section 15, W3).

### 7.7 Loose drops where water falls

The owner, 2026-12-24, on the fall: drops that splash loose would make it beautiful.
Not built: a faint mist where the water lands, which the second opinion asked for beside
the drops (`Sheet::Mist` is there and nothing lays it in a world yet).

- **Where** (`Splash`, `crates/voxel/src/stream.rs`): once for every block of wall a
  running chunk has, at its foot where it comes down on water or on bare ground, and at
  its lip where the water goes over the edge. Only where the water comes down 28
  sixteenths of a block or more: down steps of one block a stream was striped with white
  dots. The places come out of the mesh and nothing else; a chunk without a fall has
  none, and still water, which is not laid by `stream.rs`, never has any.
- **How** (`crates/render/src/shaders/drops.wgsl`): a drop is a throw under gravity (16
  blocks a second a second) worked out anew in every frame from its place, its number and
  the water's clock. Nothing is stepped, kept or uploaded, so one clock is one picture and
  a paused game holds its drops still. Every drop is thrown a whole number of times while
  the clock counts its 256 seconds, so the clock starting again shows nowhere.
- **How high**: from a foot, 0.4 of `drops_high` under a fall of one block to all of it
  from four blocks on; over a lip a quarter of it, further out, and then down as deep as
  the water below lies. A drop is gone once it is under the water again.
- **What it is**: a square three quarters of a texel wide, one in four twice that, facing
  the eye, opaque, from the blue of a fall's streaks to that of its foam and never white,
  lit by the light the water's top is lit by, by as much of the daylight as reaches the
  wall it is thrown from: dark in a cave, no glow at midnight. It shrinks to nothing at the end of its
  throw.
  Drawn in the main pass before the water, so water in front covers it.
- **How far**: all of them to 16 blocks, fewer from there, none past 40. None at the far
  terrain's Low and Off settings.

## 8. Budgets

The prototypes are dense arrays. A price measured on one is the array's price, and is
labelled so; the engine's own price is measured in the step named. *Measured in S5* means
`--bench edits`, a release build on one of GitHub's Linux machines (2026-12-24, the best of
three rounds of 600 ticks, the maps of the land made before): what it costs a player's
machine is still to be taken.

| what | number | label |
|---|---|---|
| Fluid step | 15 ticks, 0.25 s | source: the classic game's 5 ticks at 20 Hz (its community wiki, page "Water") |
| The rule, a flood's front, cold, on an array | 842 to 914 ns a cell, one thread | measured twice: the classic prototype (379,588 cells asked in 153 steps, a lake 792 long let down 18 terraces) and the first critic's rerun |
| The same read through a map of chunks, one lookup a read | 4,327 ns a cell | measured by the first critic; the reason for the window (D10) |
| The rule, directions known | 27 to 35 ns a cell | measured: 519 moving cells of a settled flood, one thread |
| The rule without kept directions | 1,409 to 1,545 ns a cell | measured, both runs |
| Apply and queue | 94 to 112 ns per cell asked | measured (the prototype's array and `BTreeSet`) |
| The rule in the engine, through the window | at most 0.8 microseconds a moving cell, its write and its batch included | measured in S5: a tick that asks the whole budget, 0.197 ms at the 99th of a hundred |
| `FLUID_BUDGET` | 256 moving cells a tick | chosen to fit the frame: about 0.25 ms at the array's cold price with apply; the bench of S5 must show the fluid tick under 0.5 ms p99 in the flood scenario, or the budget is lowered. Measured there, a hundred springs on a pass: 0.043 ms a tick, p99 0.197, longest 2.2 (the first ticks, 19 chunks worked out at once) |
| Throughput at the budget | 3,840 cells a step, 15,360 a second | arithmetic |
| Cells asked per step, large flood | median 2,392; 131 of 153 steps over 2,048; largest but the first 3,184; the first 25,460 | measured by the first critic on the 792-block lake |
| What the budget does to that flood | every step but the first fits; the first step's 25,460 take 7 steps (1.7 s) | arithmetic from the two lines above |
| Standing cells due on one tick | 26 for a block dug; 2,600 a step after a hundred springs are put down at once | measured in S5, against `STANDING_CAP` 4,096 |
| Threads | one | the server has no worker pool, and `crates/app/src/threads.rs` gives every hardware thread but one to pools that exist (#454) |
| Frame cost of the rule, single player | the fluid tick, inside the host's frame | repository: `crates/app/src/game.rs:787-835`; the M3's CPU per frame at the gate's eyes is 0.46 ms, p99 1.05 (`BENCHMARKS.md:334`); the tick's own share is the line above; the frame of a client in a flood is to be taken on a laptop |
| Cells asked, a cave breach | 2,242 in all over 77 steps | measured: 8 breaches in a cave world of 471,650 open cells |
| An ordinary disturbance | 64 to 1,160 cells asked, 7 to 187 changed | measured: the fluid prototype's 8 scenes, core rule |
| An edit where nothing can be wet | the pre-test: up to 169 column records and one `any_in_box` | records at 0.35 to 1.9 microseconds each cold, cached per tile after (repository: P3 §12.20). Measured in S5: the whole edit 0.019 ms, longest 0.25 |
| An edit near water | 171 + 26 cells scheduled; the codes of up to 8 chunks built if not cached, one a tick (6.4) | measured in S5, a river's bank dug every step: an edit 0.132 ms, longest 0.85; a tick 0.091 ms, p99 1.1, longest 1.4 (before the chunks were spread: 2.8 and 5.4) |
| Cache build | one walk over a chunk's cells and its 256 column records | measured in S5: 0.36 ms a chunk, p99 1.1. **Limit: one a tick** where a player digs or pours, held by a test (`a_pour_works_out_its_chunks_one_a_tick`) |
| Settle, worst seen | 52 steps (13 s) without a budget | measured, a lake down a staircase slope |
| Settle, bound | `S' + 9 L + 1` steps and `ceil(asked / 256)` ticks more, `L <= 336` in one region | section 5 |
| Fluid region | 25 x 25 x 21 = 13,125 chunks | arithmetic; the cost is the moving front, not the region |
| Cache | 12 KB a chunk, at most 1,024 chunks: 12 MB | PROVISIONAL. The flood of S5's bench keeps 53; a front 800 blocks long reads some 450 at once (arithmetic) |
| Sent per changed cell | 4 bytes in a batch, 15 as an `Effect::Edit` | proposed; repository: `wire.rs:409-413` |
| Sent, large flood | 773 cells a step: 3.1 kB a step, 12 kB/s, to each client that perceives it | measured cells (118,328 over 153 steps), arithmetic bytes |
| Sent, ceiling | 256 cells a tick: 1 kB a tick, 62 kB/s a client, plus 15 bytes a chunk | arithmetic from the budget |
| Who is sent it | every client whose view holds the chunk: 64 chunks across (`view.rs:87`), though it is drawn to 10 | repository; a narrower interest for water is in section 15 |
| A join or a backfill beside a settled large flood | 118,328 cells: 0.47 MB as batches (1.8 MB as single edits) | arithmetic from the measured cells |
| Backfill | the edited chunks of the slab that comes into view, looked up in the regions it overlaps | built in S3, and a test holds it; the walk over every edit it replaced was estimated at 10 to 20 ms per chunk crossed with a million entries (the first critic) |
| The overlay after a drained flood | its cells stay as entries until the next load: 118,328 for the large flood, a few MB | measured cells, estimated bytes (D13) |
| Save | the queues; 25,460 entries are about 0.5 MB as text | measured peak, estimated bytes |
| Water fragment, main | 0.120 ms a full 1080p layer, 0.058 ns a pixel | measured: look prototype, GTX 1060, 64 blended layers, 30 frames, 3 rounds |
| Water fragment, this design | 0.123 ms, +2.5% | measured, same; without the fall's own alpha and the light's bits, which step L2 measures again |
| Foam interpolated (rejected) | 0.136 to 0.137 ms, +14% | measured, same |
| Two-phase flow (rejected) | 0.160 to 0.161 ms, +34% | measured, same |
| Water vertex | 0.2 to 0.3 ns, no difference between variants | measured: a million vertices, 8 instances |
| Each `draw_indexed` past the first: one a node with running water, and one | 0.07 to 0.09 microseconds; step L4 measures a river view | measured, encode and GPU together |
| Fragment interpolants | 9 components, as many as main | from the shaders: two flat words, seven floats; how a face runs rides in the light's (D15) |
| A river view: water over 30% of 1080p, 1.5 layers | 0.055 ms of fragments, of which this design adds 0.0014 | estimated from the measured line |
| A wide river in level 0's ring (24 wide, 320 long, a quad a cell) | 30,720 vertices, 0.49 MB | estimated |
| A large flood's moving cells | 118,000 top quads, 472,000 vertices | estimated from the measured flood |
| The water arena | 1,048,576 vertices, 16 MB, where main has 262,144 (`crates/render/src/water.rs:500`) | chosen: twice the large flood; and a mesh that does not fit leaves the node's previous water drawn (today the node's water, a sea included, is not drawn: `water.rs:609-637`) |
| The gate's four eyes | no voxel water, no water pass encoded | repository: `BENCHMARKS.md:4102`, `crates/render/src/scene.rs:55-57` |
| The far vertex stage | one `select` and one `mix` more on a water face: under 1 ns a vertex | estimated; confirmed by the gate run of step L7 |
| The water pass on the M3 | never measured | repository: `BENCHMARKS.md:3979`; step L7 adds a river eye and a sea eye, recorded, not gated |
| Re-mesh of a flooding chunk | 8 neighbour levels read per top cell; up to 8 chunks marked per changed cell on a corner | **not measured**; step L8 records the time, and the longest a visible chunk went without a new mesh |

The M3's known hazard is the number of live values in the fragment stage, not
instructions (repository: `BENCHMARKS.md` footnote 60). This design lowers that number;
that is the reason for per-face foam in flat bits.

## 9. Tests, each with the defect it catches

Each is seen red once, with the defect named, before its step lands.

**The rule** (`crates/world/src/fluid.rs`; "shapes" are the classic prototype's eight,
ported as fixtures)

| # | test | the defect it catches |
|---|---|---|
| T1 | `what_is_generated_is_at_rest`: every cell round the river, the coast and the lake nearest the origin and in the caves under them, on three seeds: `next == cell`, and no water under a bed, for those caves are dry (`CAVES.md` §4.7). They are found by rule (`places::shore`, which the server's tests of digging use too), so that a change of the land takes the tests along. `the_river_in_a_canyon_is_at_rest`: the same on each kind of a canyon's own floors, at its fords, where a river of the land comes in and where water stands on dry ground. `hunt_for_unrest`, by hand, looks at as many squares as there is time for | a generator change that leaves water facing air; a rule change that makes rivers creep. Red by: removing "no film", counting river cells as sources, removing the curtain |
| T2 | `a_source_on_flat_ground_spreads_seven_blocks`: 113 cells, levels by distance | an off-by-one in `feed` |
| T3 | `water_goes_to_a_pit_within_reach_and_nowhere_else` | rule (b) missing, or its tie rule |
| T4 | `a_pit_dug_beside_a_stream_turns_it` | dependents too narrow |
| T5 | `removing_the_source_drains_the_flow`; `two_sources_round_a_ring` (15, 30, 15, 30, 15, 0 cells) | flowing cells that keep each other alive |
| T6 | `one_settled_state`: each shape and 1,000 random volumes, stepped, stepped with a budget of 16, and worked off in place in 6 random orders: the same bytes. Edits are applied at rest here; T40 is the test with edits mid-flow | a rule that reads moving water in stratum 1, or reads upward. #345's shuffle test cannot catch these: cells read from one snapshot give one result by construction |
| T7 | `a_tick_is_a_function_of_the_states`: edits every third step; the whole change log is the same with a tick's cells worked out in 6 random orders and cut over 1, 2 and 8 workers | a cell reading a result of the same tick; results applied in arrival order (what would break the day the step is cut over threads) |
| T8 | `sleeping_chunks_end_in_the_same_state`: 6 random patterns of parking and waking mid-flow, with edits to moving water while chunks are parked | a parked cell lost; a write into a sleeping chunk; a wake that does not reschedule |
| T9 | `the_settled_state_is_a_fixed_point`: after every settle, every cell asked: nothing changes | any missing dependent |
| T10 | `the_dependents_cover_what_next_reads`: a counting view records every cell `next(p)` reads; each has `p` among its dependents | the same, found without luck; the first to fail when the rule changes |
| T11 | `every_disturbance_settles_within_the_bound`: the stated bound, in ticks, with the budget on | an oscillation; a counterexample is reported, not hidden by a larger bound |
| T12 | `a_dam_built_and_taken_out_leaves_the_river_as_generated`, on a level stretch and on a brook one block deep with a step every column; `a_brook_takes_its_bed_back_over_steps_and_corners`, every stretch of one of the generator's; `a_pit_walled_off_in_a_river_stays_dry` and `a_pit_walled_off_on_a_step_stays_dry`; `a_river_runs_as_far_as_it_is_full` | healing wrong; a step up, a step down or a corner not counted; a corner counted that the river goes round, or a river that runs on under a wall; a brook that runs 7 whatever it is drawn at |
| T13 | `a_lake_cannot_be_emptied_by_a_breach`; `a_cell_taken_from_the_sea_comes_back`; `a_leak_into_an_underwater_room_goes_when_plugged` | pinned water changed; the heal thresholds |
| T14 | `a_river_never_makes_a_source`; `a_river_in_pools_makes_no_source_either`; `what_is_dug_at_a_ford_stays_small`: on each floor of a giant canyon the bed dug out at six fords | the two-source creep (21 sources measured; 9,333 at a ford) |
| T15 | `a_fall_into_a_lake_ends_at_its_surface` | "supported: solid or source": a diamond of film on the lake |
| T16 | `a_gap_of_one_block_lets_the_right_levels_through` | distance counted through walls |
| T40 | `the_budget_does_not_decide_how_many_sources_are_made`: an L of 21 sources, a stone in its corner two steps later, at moving budgets of 8, 64 and 256 | standing water under the moving budget (measured: 120, 30 and 21 sources). The random volumes cannot see it (0 differences in 1,000) |
| T42 | `a_straight_trench_from_the_sea_makes_no_source`; `a_dug_corner_of_the_shore_does` | the two-source rule counting one neighbour; a claim about trenches that is not the rule |
| T17 | `a_brook_never_stands_higher_beside_itself`: for every `fill16` but 1, the fed cell's drawn height is at most the brook's | the reach table |

**Running** (`crates/server`: `src/fluid/tests.rs`, `tests/fluids`; `crates/app`)

| # | test | the defect it catches |
|---|---|---|
| T18 | `the_cache_never_changes_a_tick`: the same replay, with a shard installed and a save loaded mid-flow, with room for no chunk, for two and for all; `water_turns_to_a_hole_in_the_chunk_beside_it`, dug while that chunk is not kept, or sent by another machine; `a_new_world_forgets_the_water_of_the_last` | work put off because of the cache; a stale cache cell or mask, also in the chunks beside; the last world's codes in a new one |
| T19 | `a_flow_saved_mid_way_is_the_same_tick_for_tick` | a queue not saved whole; parked cells not saved |
| T20 | `every_edit_path_schedules_the_reach`; `a_hole_dug_on_dry_ground_turns_a_stream`, up to five blocks away; `an_edit_far_from_water_asks_nothing` | an edit path that bypasses `World::edit`; water looked for nearer than the rule reads; a desert that pays |
| T21 | `a_drained_flood_is_the_generated_world_again`: chunk contents equal the generator's, and after a save and a load the overlay holds no entry for it | a drained cell left as water; an entry equal to the generator that survives a load |
| T41 | `the_replica_shows_running_water_and_runs_none` (the app); `a_client_out_of_view_while_a_flood_drained_sees_it_gone` (he saw the pool, left, it drained, he comes back) | a client scheduling; a drained cell that needs a road of its own (red today by construction if entries were removed) |
| T43 | `no_water_moves_where_a_near_client_is_not_told`: for every awake chunk, a client at the player's place perceives it | the fluid region taller than the view |
| T44 | `water_runs_in_every_chunk_level_0_draws` (the app): every level-0 node of the selection round an eye is awake, also when the body is a chunk lower | a parked front inside what is drawn |
| T12, T13, T42 again, on the game's land | `a_trench_dug_in_a_rivers_bank_fills_and_drains`, `a_trench_from_the_sea_or_a_lake_takes_seven_blocks`, `a_shaft_under_the_water_fills_and_drains_when_plugged`, `a_cave_under_a_river_is_dry_until_it_is_dug_open`, `a_dam_across_a_river_leaves_no_mark`, `digging_anywhere_near_water_leaves_no_mark`; `hunt_for_a_mark`, by hand | what the generator makes that the shapes of the rule's own tests do not have |
| D7 | `a_flood_beside_a_walking_player_keeps_to_its_budget`, `water_waits_for_somebody` | more than a tick's share worked out in one tick; water that runs where nobody is, or is forgotten there |
| D11 | `a_changed_chunk_is_meshed_again_only_where_level_0_is_drawn`, `a_drawn_chunk_that_changed_is_never_given_up` (the app) | a flood that meshes chunks nobody draws; a flood behind the player whose mesh is thrown away |
| T22 | `a_column_falling_out_of_the_region_parks_and_resumes` | unbounded work under a shaft; water lost at the edge |
| T23 | `a_region_flowing_elsewhere_lands_where_it_would_have_locally`; two clients see the same flood; `a_shards_install_replaces_a_chunks_entries`; `water_crosses_a_shard_seam_in_both_directions` (written in S6, ignored until S7) | a queue not carried by shards; batches out of order; a stale entry kept by the receiver; water stopping for good at a seam |
| T24 | gate item 4, `cubara-server --test fluids`: a scripted player stands at a fixed place and keeps the region awake; a dam on a real river, a breach under the real sea and a trench from a lake; the number of cells changed is not zero; hash equal at 1 and 6 workers every 100 ticks; `ready` empty and `parked` empty inside the region at the end; the overlay over the fluid region compared | the gate passing while water outside the furnaces' radius differs; the gate passing because nothing was awake (seen red by removing the player) |
| T38 | `every_water_id_has_one_light_class`; T39 `a_settled_flow_moves_no_column_top` (a settled fall and sheet, 600 ticks: no `Effect::Edits`, no column's top changed) | a state given a light of its own; a rule that flickers at rest and relights for ever (6.8) |
| T25 | bench, not a test: cells asked a tick, ms a fluid tick (p99 under 0.5), CPU per frame p99 while a flood runs, cache builds a tick, overlay bytes copied a frame on a client, the most standing cells due on a tick | the copy of 6.5; a budget that no longer fits the tick |

**The picture**

| # | test | the defect it catches |
|---|---|---|
| T26 | `the_corner_table`: a source beside `Flowing(1)` gives 13; a falling column's top is 16; a pool's corners beside one are 16; a sheet's outer corner on flat ground is under its own height | flat tops; the taper missing |
| T27 | `a_river_crossing_a_block_boundary_is_one_slope` | the mean by rows |
| T28 | `the_open_sea_meshes_as_before`: sea-only meshes byte for byte, and the goldens that hold only still water do not move | merging keyed on something still water lacks; the scroll applied at `flow_dir` 0; the taper touching the sea |
| T29 | `a_flat_quad_never_meets_a_sloped_one_at_another_height`; T29b `every_cell_round_a_corner_agrees_or_has_a_wall_between` (1,000 random height fields, with tops at 0, 16, 16, 32 round one corner as a fixture); T29c the same at levels 1 to 3 and `a_river_has_no_slit_across_a_level_border` | a crack or a hole in the surface (the first draft's rule gave 10, 16 and 21 at one corner); a slit between coarse cells |
| T30 | `a_running_sheet_crosses_a_chunks_border_unbroken`; `a_spring_is_laid_with_its_stream_over_a_chunks_border`; `a_change_past_a_chunks_border_remeshes_the_water_that_reads_it`; `a_change_past_a_border_makes_the_water_that_reads_it_anew` | a cell outside the lattice read without its level; a line in a flood's foam and streaks along chunk borders |
| T31 | `a_coarse_fall_is_a_pale_wall`; `a_coarse_slope_is_not_a_fall` (a river of `rapid` 0 to 2 at levels 1 to 3 and at far quads of 4 to 16: no riser with a fall's foam); `a_coarse_fall_is_the_near_falls_mean` | a fall drawn as a cliff; every sloping river a flight of white stairs; a fall changing colour where levels swap |
| T32 | `water_that_runs_is_drawn_after_all_that_stands_and_its_sides_last`; `a_face_is_drawn_in_its_waters_turn`; `running_water_is_drawn_over_the_sea_behind_it_whichever_came_first`; `water_that_runs_is_drawn_from_its_outside_only`; golden `a_fall_before_the_sea` with the nodes inserted in either order (for that a fall's strands lie on its body where their chunk ends: the water of two chunks is in no order) | one index range: the fall, or the river over its lip, erased by the sea behind it; a lake's wall drawn over the lake; a fall's inside drawn over the river |
| T33 | `the_scroll_wraps_without_a_step`; `where_its_way_turns_no_streak_breaks_off`; `whoever_has_a_corner_says_the_same_of_it`; `no_strand_breaks_off`; `every_pattern_is_even_in_every_copy`; `there_is_as_much_foam_from_afar_as_from_near`; `the_far_foam_is_the_near_foams_mean` | a jump every 256 s; streaks cut off on a block's border; foam that grows or goes with the distance; a seam at the join |
| T34 | R1 `still_water_is_drawn_at_fourteen`; R2 `a_river_meets_still_water_within_a_sixteenth`; R3 `a_generated_fall_is_the_rules_cells`; R4 `rapid_is_the_same_from_a_column_a_cell_and_a_quad`; `a_far_river_stands_where_the_voxels_does` | each requirement of 7.1 |
| T35 | `the_eye_is_under_water_below_the_surface_it_sees`; `the_breath_and_the_picture_agree_on_a_sloped_river`; `a_film_of_water_does_not_slow_a_walk` | the fixed 14/16; drowning with the head out of a river; ankle-deep water as deep water |
| T45 | `a_full_arena_keeps_the_water_it_had`; `a_river_bank_has_no_piling_foam` (a real oblique river); `the_foot_foam_drifts_outward` | a sea vanishing when a flood fills the arena; a dashed white line along river banks; a still white blotch per block |
| T36 | `one_answer_for_which_way_water_runs`: the mesher's `flow_dir` and `water::cell` agree on a generated river and on a flood | two implementations (Rule 5) |
| T37 | goldens: `water_flows_down_a_slope`, `a_sheet_across_a_chunk_corner`, `a_river_runs` at clock 0, 0.5, and 255.9 beside 0.1; after G0: `a_fall_near`, `a_fall_against_the_sky`, `a_fall_at_130` (in the morph band), `a_fall_across_the_160_line`, `a_fall_at_300`, `a_fall_across_the_join`, `a_fall_at_1500` | the picture itself, and the places where levels meet |

## 10. Build steps

Seventeen steps, each one pull request with its tests seen red first. Tracks: **G** is
the generator's falls, **S** the simulation, **L** the look, **B** the bucket. "With" names what can
be built at the same time on another machine.

| step | what | depends on | with |
|---|---|---|---|
| G0 | the generator makes falls; a census | nothing here: `MOUNTAINS.md`, "Where a river falls" | everything but L6, L7 |
| S1 | the nine block ids | nothing | L1, L3, S3, G0 |
| S2 | the rule module | S1 | L1 to L5, S3, G0 |
| S3 | the overlay: clear and remove; the copy measured on a client; backfill by region; `Effect::Edits` | nothing | S1, S2, L1 to L5, G0 |
| S4 | the queue in `World`, `World::edit`, save, hash | S2, S3 | L4, L5, G0 |
| S5 | the server: cache and window, tick, region, batches; the bench | S4 | L5, L8, G0 |
| S6 | gate item 4; shards carry the queue and replace on install | S5 | L7, L8 |
| S7 | water crosses a shard's edge | S6 | L7, L8 |
| L1 | running water after what stands; the arena's size and its refusal | nothing | all of S, L3, G0 |
| L2 | the vertex bits and the shader | nothing; not at the same time as the light's "free the bits" step | all of S, L1, L3, G0 |
| L3 | the column record (R1, R2, R4) | nothing | all of S, L1, L2 |
| L4 | generated rivers slope and run, at every level | L2, L3 | S2 to S4, L1, G0 |
| L5 | the eye, the breath and the walk read the surface | L4 | S2 to S5, G0 |
| L6 | generated falls are cells (R3); the coarse wall | **G0**, L1, L4, S1, S2 | S3 to S5 |
| L7 | the far terrain's rivers and falls; the bench's water eyes | L3, L6 | S4 to S7 |
| L8 | simulated water drawn | L4, S1 | S4 to S7 |
| B1 | the bucket | S5, L8, copper (`ORES_AND_TOOLS.md`) | S6, S7, L5, L7 |

### 10.1 The order: what shows first is built first

The owner asked for waterfalls by name, so the steps are built in the order of what a
player sees, in four stages. Each stage was checked against the table above: every
step's dependencies lie in its own stage before it, or in an earlier stage.

| stage | steps, in order | what the player has at its end |
|---|---|---|
| 1 | L1, L2, L3, L4, then L5 | rivers that visibly run: one sloping surface, streaks moving downstream; breath and the walk read the drawn surface |
| 2 | G0, S1, S2, then L6 | waterfalls: sheets of falling water with a white foot, a pale band from far |
| 3 | S3, S4, S5, then L8 and B1 | water a player lets loose: it flows, is drawn as it flows, and he can carry it in a bucket |
| 4 | S6, S7, L7 | gate item 4; water across a shard's edge; rivers and falls past the join |

Within a stage, steps that do not depend on each other may be built at the same time on
another machine (the table's last column); the stages say what is merged first.

Three notes on this order.

- **L2 lands before the light design's step that frees the vertex bits** (its step 4).
  Both edit `crates/voxel/src/mesh.rs`, `vertex_decode.wgsl`, `water.wgsl` and P3 §5's
  table (6.8); with L2 first, the light's step rebases onto the water vertex as this
  document lays it out, and carries its light bits in the same flat word.
- **Before L6 and before L8, the look variants of 12.1 are drawn to `shots/water`** for
  a second opinion: for L6 the fall's sheet, foot, lip, alpha and coarse wall (L-b, L-c,
  L-c2, L-d, L-j), from hand-built falls and from G0's `places.rs` entries; for L8 the
  sheet's edge and the scroll speeds (L-a, L-h). Each variant from the same eye at the
  same clock, the default beside it. The default stays unless the owner's word replaces
  it.
- - **L5 follows L4 at once, in stage 1.** From L4 on, a river is drawn at its `fill16`,
  while the simulation's "under water" still reads the cell (7.1). Swimming (#343) is
  already in main, so between L4 and L5 a player wading in a shallow river would lose
  breath with his head in the air. L5 depends on L4 alone, so it closes stage 1.

# 10.2 The steps

**G0. The generator makes falls** (#354 decision 5).
`crates/world/src/worldgen/hydro/`, `river_ground.rs`, `places.rs`. Where a river's
line crosses a drop, its level falls by a whole number of blocks at one point instead
of over a slope, so neighbouring columns stand two rows or more apart. It is not this
design's to say where falls lie: `MOUNTAINS.md` says it, in its section "Where a river
falls" (which record holds a fall, on which map level it is made, and how often one
comes), and G0 builds that. It is this design's to say that nothing about falls
can be built or judged before it, and what it must hand over: a `places.rs` entry for a
fall of each river width, and a census in its pull request (falls per kilometre of
river, by height and by river width, on three seeds; rapids by class). Until L6, a fall
is what `no_generated_water_faces_air_below_its_top` already allows for: a wall of
water.
*The player sees:* rivers that drop over an edge as a wall of water.

**S1. The nine ids** (#345), *built*. `crates/voxel/src/registry.rs`,
`assets/blocks/water.ron`: `shapes: [Fluid]`, a shape beside `Full` that makes one block
for each state of a fluid (`FluidState`), named for it; `fluid_state(id)`,
`fluid_block(material, state)`; `TerrainBlocks::is_solid` false and `is_water` true for
all nine; one entry but for its name for all nine, light included (6.8). The first draft
had `fluid: Some(Fluid { reach: 7 })` on the material; a state is a form of a block, as
`PHASE1_ARCHITECTURE.md` §3.5 has it, and a reach that is not 7 would contradict the
codes of 4.1. Tests: T38; the ids round-trip; an older save reads `cubara:water` as
before.
*The player sees:* nothing.

**S2. The rule** (#345), *built*. `crates/world/src/fluid.rs`: everything of section 4
and 6.1. `step` takes the world and writes, for what stands must be written before what
moves is asked (6.3). Tests T2 to T17, T40, T42; T6, T8, T9 and T11 on nine shapes and
1,000 seeded volumes, a hundred times as many by hand (`CUBARA_FLUID_VOLUMES`).
*The player sees:* nothing.

**S3. The overlay and the one road** (#346), *built*. `crates/world/src/world.rs`:
`EditMap` by region and by chunk, `remove`, `clear_chunk` and `chunks_in`.
`crates/server/src/wire.rs`, `lib.rs`, `view.rs`, the client's effect path in
`crates/app`: `Effect::Edits`, and `Effect::edits`, which reads a single edit and a batch
alike; backfill and a join's snapshot send batches of what they fetch (6.5). Tests:
batches round-trip and reach the replica whole; a flood of 100,000 entries in another
region costs a walking player nothing; a write copies its own chunk's edits only.
*The player sees:* nothing.

**S4. The world** (#346), *built*. `crates/world/src/fluid/cells.rs`,
`worldgen/waters.rs` (`generated_water`), `world.rs`, `crates/sim/src/save.rs`, `hash.rs`:
the rule reads the game's own blocks through codes and window (6.4); `World` holds the
`FluidQueue` behind an `Arc`; `World::edit` with the pre-test (6.3); the three saved
vectors, format 10; the whole queue in the hash. Tests T1, T19, T20, T41.
*The player sees:* nothing yet (nothing steps the queue).

**S5. The server** (#346), *built*. `crates/server/src/fluid.rs`, `lib.rs`, `view.rs`
(`VIEW_VERTICAL` 10 and the compile-time assertion of 6.6), the client's batch path in
`crates/app` (`streaming.rs`: what a batch marks for re-meshing): the cache; `tick_fluids`
as 6.3 with the region of 6.2. Tests T18, T21, T22, T39, T41, T43, T44, two clients seeing
the same flood, and T12 and T13 on the game's own rivers and coasts
(`crates/server/tests/fluids`): a trench in a river's bank and from the sea, a shaft under
both, a dam, and holes anywhere, each put back to leave the land as it was. Bench T25: the
other lines of `--bench edits`.
*The player sees:* water flows, in single player and multiplayer. Until L8 it is drawn
as flat full-height blocks.

**S6. The gate, and shards carry it** (#346). `crates/server/src/bin/cubara-server.rs`,
`shard.rs`, `scripts/check-phase-gate.sh`: `--test fluids` (T24) and its gate line;
shard extract and install carry the queue entries of their chunks, install replaces a
chunk's entries; cells within 6 blocks of a seam park on a shard. T23, with
`water_crosses_a_shard_seam_in_both_directions` written, failing, and ignored by name.
*The player sees:* nothing new; gate item 4 passes. Across a shard's edge water stops.

**S7. Water crosses a shard's edge** (new issue, under #344). `crates/server/src/shard.rs`,
`coordinator.rs`, `fluid.rs`: asks for cells outside the shard reported and routed to
their owner; the read-only margin of 6 blocks of codes and the near players' positions,
refreshed at each hand-off (6.6). The ignored test of S6 is un-ignored and green, in
both directions, with a fall and a spreading sheet over the seam.
*The player sees:* water runs across a shard's edge as across any chunk border.

**L1. Running water after what stands; an arena that cannot lose a sea.** `crates/render/src/water.rs`
(the ledger's three index regions and the order of the draws; 1,048,576 vertices; a mesh that does not fit
leaves the node's previous water drawn), `scene.rs`. Tests T32, T45's first.
*The player sees:* nothing yet.

**L2. The vertex carries flow, speed and foam; the shader scrolls and foams.**
`crates/voxel/src/mesh.rs` (`Vertex::with_flow`, `with_foam`, `with_run`, `with_shift`),
`crates/render/src/shaders/water.wgsl` (the scroll, the foam, a fall's own alpha),
`vertex_decode.wgsl`, `haze.rs`, `water.rs` (`WaterView::clock`, the flow layer),
`render.rs` (`FrameUniform::water.z`), `materials.rs`,
`flow_tile.rs` (the tile of patterns), P3 §5's bit table. `WaterLook` (12.1) is introduced
here in `crates/voxel/src/water.rs` with its foam, tile, speed and fall fields, and
`--water-look` in `crates/app/src/main.rs`; later steps add their fields. The fragment cost is measured
again with the fall's alpha in. Tests T33's first two, and every golden that holds only
still water byte for byte the same.
*The player sees:* nothing in the world.

**L3. The column record says what is drawn (R1, R2, R4).**
`crates/world/src/worldgen/mod.rs` (`Ground`, `Column`), `river_ground.rs` (`rapid`,
the mouth), `columns.rs`, P3 §12.20. It moves the record's pins, not the blocks. Tests
T34's R1, R2, R4; R2 on river mouths found by a search over three seeds, since none lay
in the squares counted.
*The player sees:* nothing yet.

**L4. Generated rivers slope and run, at every level.** `crates/voxel/src/water.rs`
(new: 7.1 and 7.2), `voxel.rs` (the water mask, `push_water_quad`), `aniso.rs` (the
same corner function over coarse cells, the border to a coarser node),
`crates/world/src/mesh.rs` (the records of a node's columns and one beyond). Tests T26
to T30, T36, golden `a_river_runs`. **Goldens on main move, and the pull request says
so:** `maps_mountains` and the two `fog_edge` goldens hold river water (P3 §12.20,
"Where the tests stand"); their rivers go from flat steps at 14/16 to one slope at
their `fill16` with another tile. They are re-blessed here with before and after in the
pull request.
*The player sees:* a river's surface is one slope instead of flat steps, near and far,
and it runs downstream.

**L5. The eye, the breath and the walk read the surface.** `crates/app/src/streaming.rs`
(`eye_under_water`, `eye_water_depth`), `crates/world/src/world.rs`
(`World::water_cell`, `surface_at`), `crates/sim/src/physics.rs` and `player.rs` (in
water, under water, by 7.1; `WADE_DEPTH_16THS`), P3 §9.32. Test T35. It touches what
#343 built; it lands after #343's pull request.
*The player sees:* the view and the breath go under water exactly at the surface when
wading in a river.

**L6. Generated falls are cells, and the coarse wall.** After G0, on the falls
`MOUNTAINS.md` ("Where a river falls") puts in the rivers' lines.
`crates/world/src/worldgen/mod.rs` (`level0` and `block_of` give the curtain from
`beside(x, z)`, which already holds the four neighbours' grounds;
`WorldGen::generated_water`, whose class is a cell's code, D4), `river_ground.rs`, `crates/world/src/morph.rs` (fall
columns swap, 7.2), `crates/voxel/src/voxel.rs` (foot and lip foam, falling sides),
`aniso.rs` (the wall between wet columns at a recorded fall, `with_shift`), `water.wgsl`.
Tests T1, T31, T34's R3 (with a fall of two upstream neighbours and a cascade of three
levels), T45's last two, the goldens of T37 "after G0" but the last two.
`WORLDGEN_VERSION` goes up by one, pins blessed and said so. **An existing save does
not load across it:** a mismatch is `LoadError::WorldgenVersionMismatch`
(`crates/sim/src/save.rs:765-769`), the server's `load_from` moves the old world aside
and starts a fresh one. That is how every version bump works and is the owner's choice
already made; this design does not solve saves across versions, and the pull request
names it. *Risk named:* T1 runs here for the first time on real rivers; where it is
red, the fix is in the generator (seal the place or emit its rest state), not in the
rule.
*The player sees:* waterfalls as sheets running down with a white foot drifting out.
From 160 to 1,024 blocks, a pale band on the cliff.

**L7. The far terrain's rivers and falls, and the bench's water eyes.**
`crates/world/src/far.rs` (`Face::foam`, `fill16`, the wall's foam, `fall_share`),
`crates/render/src/far.rs` (`FarFace::pack`, `foam_mean`), `shaders/far.wgsl`,
`crates/app/src/bench.rs`, `BENCHMARKS.md`. Tests T33's last, T34's far river, goldens
`a_fall_across_the_join` and `a_fall_at_1500`; the gate run; the M3's water pass
recorded when that machine is free.
*The player sees:* past the join a river stands at its own level; a fall is a pale band
on the far cliff, and a brook's fall a faint streak.

**L8. Simulated water drawn** (#347). `crates/voxel/src/stream.rs` (the sheet: heights and
ways from the states, the taper), `voxel.rs` (the greedy pass leaves what runs),
`crates/world/src/mesh.rs` (the neighbours' blocks). Built, at level 0, with its own tests
(`stream.rs`, and T30's: an edit makes the sheets anew that read it, three blocks past a
chunk's side and six over or under it, `chunks_whose_water_reads`). Open: at
coarse levels water that runs is drawn as water that stands; T29b's random fields; T37's
`water_flows_down_a_slope` and `a_sheet_across_a_chunk_corner`; a flooding chunk's
re-mesh time and the longest a visible chunk went without a new mesh, in
`BENCHMARKS.md`; `--bench gate` within noise. It needs the ids, not the queue, so it
can land before S5.
*The player sees:* water he lets loose slopes away from where it comes in, pours off
edges as streaked columns with foam where it lands, and moves the way it flows.

**B1. The bucket** (new issue, under #344). After S5 and L8, when a player's water
runs and is drawn, and after step 5 of [`ORES_AND_TOOLS.md`](ORES_AND_TOOLS.md), which
makes the copper ingot. Copper lies in the ground from PR 7 of `ROCK_LAYERS.md` on.
Files: `assets/items/bucket.ron` and `water_bucket.ron`, `assets/recipes/bucket.ron`,
their two item textures; `crates/voxel/src/item.rs` (`ItemDef` gains two optional
fields, defaulted like `tier` and `burn_ticks` so no other item changes:
`scoops: Option<Scoop { block, into }>` and `pours: Option<Pour { block, leaves }>`);
`crates/world/src/raycast.rs` (a ray that stops at the first water cell, for a held
item that scoops; today's ray passes through water); `crates/server/src/lib.rs`
(`place_held_as`: today the held item places the block of its own name; an item with
`pours` places `pours.block` and leaves `pours.leaves` in the slot, an item with
`scoops` takes instead); `crates/sim/src/inventory.rs` (swap one of the held stack for
another item, the rest staying; the new item to the first free slot, dropped at the
feet when there is none); `crates/server/src/predict.rs` (the client predicts the block
and the swap, not the flow).

How it works, with what is in the repository: an item is a RON file under
`assets/items/` and a recipe one under `assets/recipes/` (as `stone_pick.ron`: a
pattern, a key, an output); ids come from the names. The recipe is three
`cubara:copper_ingot` in a V (`"C C"`, `" C "`), giving one `cubara:bucket`, which stacks
to 16; `cubara:water_bucket` does not stack.

- **Taking.** The player uses an empty bucket on a water cell. It fills only from a
  block of standing water: a `Source`, a `Still` cell, or any `River` cell, a river's
  top block however shallow included (it then places more water than it took; the river
  heals by its own rule). Not from flowing or falling water. The
  server calls `World::edit(pos, air)`: an ordinary edit from outside, so the rules run.
  A cell taken from the sea or a lake comes back by the two-neighbour rule, a river's
  by the river rule (D7), a lone source is gone and its flow drains.
- **Placing.** The player uses a full bucket as he places a block: the open cell on the
  face he looks at gets `cubara:water` through `World::edit`, and the rules run it as
  any source. Where the generator has water in that cell, the block is the generator's
  and the cell is pinned again. The bucket in his hand is empty again.

Tests: `the_bucket_is_three_copper` (the recipe, and no other arrangement);
`a_bucket_takes_only_standing_water` (each of the nine states and a river top at every
`fill16`: it fills from exactly those above, every `fill16` included, and the block and
the inventory are untouched otherwise); `a_placed_source_is_run_by_the_rules` (on flat
ground: 113 cells within the settle bound, and all gone after it is taken back);
`a_rivers_top_taken_heals_by_the_river_rule` and `a_block_taken_from_the_sea_comes_back`
(chunk contents equal the generator's again); `two_buckets_in_a_corner_make_still_water`
(the two-source rule from placed sources); `a_full_bucket_does_not_stack`, and one
scooped from a stack of empties leaves the rest; the edit-path test T20 gains both
actions; two clients see the same pour. Each seen red by removing its line.
*The player sees:* he makes a bucket from three copper, fills it at the sea, a lake or any
river, and pours a spring wherever he likes; it spreads, falls and drains
by the same rules as all water.

Not in these steps, and named so nobody thinks it forgotten: a player's water beyond
level 0 (D19); currents that push; lava as a fluid (to water it is rock, 4.1); a lake's level that can be lowered.

## 11. What changes in the issues

**#344**
- Decision 3 (one world-level queue): the queue has `ready`, `standing` and `parked`
  (D11, D20).
- Decision 4 ("generated water is static until disturbed"): replaced by D4, D5 and D8.
  Generated water is pinned in two classes, the untouched world is at rest by test, and
  a fall is cells.
- "Out of scope: rivers (3.4)": rivers are in the blocks now and the rule says what a
  river cell is. A bucket is in (step B1, a new issue). Still out: currents, lava.
- Scope gains the steps of section 10 that no sub-issue holds. New issues: "the
  generated world's water is at rest and drawn as recorded" (L3, L6), "rivers and falls
  drawn" (L1, L2, L4, L5, L7), "water crosses a shard's edge" (S7), "the bucket" (B1). #354's decision 5
  (falls) is named as what L6 and L7 wait for (G0).
- Done-when gains: T1 green on three seeds.

**#345**
- Decision 2: the view returns a code and has `gen` (4.1, 6.1); `Cell { Solid, Open,
  Water }` cannot say that a cell is the generator's or how full a river's top is.
- Decision 3: the rule is 4.2. "Supported: the cell below is solid or a source" goes:
  moving water over water does not spread, and standing water always feeds sideways.
  Healing, the two classes and "no film" are part of the core, not options.
- Rule (b)'s drop: a cell over any water is a drop too (4.3).
- Rule (c): river cells never count; no source in a cell the generator filled with
  water. Its text "a trench dug from the sea fills and stays full" is true of a dug
  corner of the shore, not of a straight trench (T42).
- Decision 4: "itself and its 6 neighbours" becomes 5, or 171 and 26 cells (4.5).
- Decision 5: `FLUID_BUDGET` 256 for moving water; standing water has its own queue
  outside the budget; the queue is `ready`, `standing` and `parked`.
- Decision 6: one thread; the snapshot stays (D9).
- Decision 8: the settling argument is section 5's, with the term for sources made.
- Tests: `evaluation_order_does_not_matter` (it cannot fail: one snapshot) becomes T6;
  `the_budget_defers_without_changing_the_answer` becomes T40 (edits mid-flow, three
  budgets), which holds because standing water is outside the budget; the property test's main assertion is the fixed point, and T10 is added.
- The paragraph "which of the classic rules" stays as decided: (c).

**#346**
- Decision 2: `World::edit` schedules the cells of 4.5, not 7, after a cheap test that
  anything near can be wet; it returns the change, and the server keeps its cache.
- Decision 3: one `Effect::Edits` batch per chunk (block ids), not one `Effect::Edit`
  per cell; backfill and join send batches too, and backfill looks the edited chunks up
  by place (6.5).
- Decision 4 (water flows in every chunk state) is replaced by the fluid region and
  parking (D11, 6.2).
- Decision 5: `fluid_ready`, `fluid_standing` and `fluid_parked`.
- Decision 6: the whole queue is hashed, and the gate compares chunk contents over the
  fluid region.
- Decision 7: a shard's install replaces a chunk's entries; water crossing the edge is
  step S7 with its own issue, and the test for it is written here and ignored by name.
- Decision 9: the rule reads cell codes through a window, not `World` (D10); 256 moving
  cells a tick on one thread, the fluid tick's p99 under 0.5 ms; the cache build and
  CPU per frame while a flood runs are in the bench row.
- New: a drained cell is an ordinary edit (D13); `EditMap::remove` and `clear_chunk`
  for load and install; the overlay shares a chunk's edits and no longer a region's, by
  measurement (6.5); the queue behind its own `Arc`; clients never schedule.
- Done-when: "the queue is empty by tick 6,000" becomes "`ready` and `standing` are
  empty, and `parked` is empty inside the fluid region"; the script keeps a scripted
  player in place, gains a dam on a real river and a breach under the real sea, and
  asserts that cells changed; "finishes where" becomes "is the same tick for tick".

**#347**
- Decision 1: corner heights are 7.2 (absolute sixteenths, runs round a corner, the
  taper); a river's top is drawn at its `fill16`.
- Decision 2: `flow_dir` is 0 to 13 (7.3) and comes from one function: `way` in the mesher
  today, `water::cell` once something else asks too (7.1). Word 2 also carries `speed`, word
  3 the foam and the rest.
- Decision 3: speeds of 1 to 4 blocks a second; a second tile.
- Decision 4: coarse levels use the same corner function, and draw a riser between wet
  columns as water, with a fall's foam only at a recorded fall.
- "Out of scope: foam" goes: foam on moving water is in. Splashes and sound stay out.
- Scope is step L8; a batch marks every chunk that reads a changed cell; the arena is
  sized for a flood and keeps a node's water when a mesh does not fit (L1).
- "Still water looks exactly as before" becomes "still water away from moving water".

## 12. Choices filled in

No question goes to the owner. Each row is a choice a player would notice: what we
build, the real alternatives, and the one place its value stands. His word replaces
ours. Choices of behaviour are in the first table; choices between looks, with their
variants named so that they can be drawn side by side, are in 12.1.

| # | the question | what we build | alternatives | where it stands |
|---|---|---|---|---|
| 1 | How does a player make water? | With a bucket made of three copper (`ORES_AND_TOOLS.md` §4.3: what touches water is copper). It takes a block of water from the sea, a lake or any river cell however shallow, and places it as a source; the sea, lakes and rivers give without end (a river heals by its own rule). A bucket that does nothing at most brooks would look broken, and the player cannot see how full a top block is | a player cannot place water: no bucket, every flow starts by digging next to generated water (what stands until step B1); the bucket fills from a river only where the top block is at least 14 sixteenths full (about one river column in six, 7.6); water in the creative inventory only | `assets/recipes/bucket.ron`, `scoops` and `pours` in the two item files |
| 2 | Does water keep its volume? | No: sources and levels, as in the classic voxel game | one level per lake that a breach lowers, read by every level of detail (a project of its own, not blocked by this). Finite water per cell is not a real alternative: measured, it never rests on open land | the rule itself, `fluid.rs` |
| 3 | Which classic rules? | All: 7 levels, falling, toward the nearest drop, two sources make a source | the core only (water spreads as a full diamond over every ledge) | `Rules { edge, create }` in `fluid.rs`, both tested on and off |
| 4 | A dam across a river | It holds; the river stands against it and runs on below it. Nothing changes on either side; the streaks run into the dam with foam against it and out of it below. From beyond 160 blocks the dam is not drawn and the river looks whole | the river running dry below the dam down to the next tributary (kilometres; a record the river's own function would read) | D4; no constant |
| 5 | Can a lake or the sea be drained? | No. A breach makes a stream; a lake is emptied only by filling it in | one level per lake (row 2) | D4 |
| 6 | A cave opened under the sea | A falling column and up to seven blocks of stream at each landing. The cave beside it stays dry for ever | a cave that fills to the ceiling (needs volume) | D1 |
| 7 | Water taken out of the sea or a lake | Comes back with two standing neighbours, the classic rule; a leak into an underwater room goes when plugged | from one neighbour on any face (the sea returns faster, and an underwater room is lost at the first leak); never | `HEAL_STILL` |
| 8 | Water taken out of a river | Comes back with one neighbour, also one a step up or down, and over a corner that a brook turns: a dam taken out leaves no scar | two, as for the sea (a dam two thick leaves flowing cells for good) | `HEAL_RIVER` |
| 9 | How far a trench from a river runs | From the top layer, by how full the top block is: 1 to 7 blocks. Two trenches five blocks apart on one brook can run 7 and 2, by a number he cannot see. Right beside a step of the river none (6.7). Where the river is two deep, a trench one layer down runs 7 | always 7, with the trench's water drawn no higher than the brook's (section 15, W3: to be drawn beside this once L8 exists); always 7 as it is (water standing higher in the trench than in the brook) | `REACH` |
| 10 | Does a trench from water fill with still water? | From a river, never. From the sea or a lake, a straight trench is a stream 7 long; a dug corner of the shore fills, and a bay grows from it. As the classic game: the player makes still water with two sources from his bucket | a dug cell beside one source becomes a source (a trench of any shape fills; a mine that breaks into water could not be drained again) | `source_like` and the count of 2 in `standing_next` |
| 11 | How fast water runs | One block per 0.25 s, sideways and falling. A very large flood runs slower: beyond 3,840 cells on the move in a quarter second, the rest wait their turn | 0.1 s (livelier, 2.5 times the work a second); slower. A larger budget (smoother floods, more of the frame) | `FLUID_TICK`, `FLUID_BUDGET` |
| 12 | How far from a player water keeps running | 192 blocks across and 160 up and down: a little more than where flowing water is drawn. Beyond, it waits and goes on when someone comes | 64 blocks (a 40-block fall hangs in mid-air); everywhere (no bottom to the world) | `FLUID_RADIUS_H`, `FLUID_RADIUS_V` |
| 13 | Water poured off a cliff higher than 160 blocks | The column stops 160 below him, just past where his near view ends, and goes on when he climbs down | a taller region (the client is told of 10 chunks up and down; both would have to grow) | `FLUID_RADIUS_V` with `VIEW_VERTICAL` |
| 14 | A generated waterfall | Has its sheet of falling water from the start, the same cells a player's fall has (after the generator makes falls at all, step G0) | a bare wall of water that grows a sheet when first touched | D8, `worldgen/mod.rs` |
| 15 | A source or a fall over a lake | The water ends at the lake's surface; no ring of flowing water on it | the ring (it would also spread every river's upper stretch over its lower one) | "no film" in `moving_next` |
| 16 | Water that is no longer sent somewhere | Withdraws: dig a pit beside a stream and its other arms dry up. In the classic game they would stay | push-and-keep (the result depends on the order of updates) | D2 |
| 17 | A hole dug beside a lake | Gets a sloping flow, not a level pool (row 10) | a dug cell beside a source becomes a source | one line in `standing_next`, left out |
| 18 | A player's water from far | Seen to 160 blocks across and 144 up and down, as anything a player builds; a generated fall is seen as far as its river | edits carried into the far terrain (a design of its own) | D19 |
| 19 | Walking in flowing water | A film under half a block deep is walked through like wet ground; from half a block it slows and you can swim | any water slows and floats you, as in the classic game (a film 2 sixteenths high would lift a player a block above it) | `WADE_DEPTH_16THS` |
| 20 | Breath in a river and inside a fall | By the drawn surface: head above the water you see, you breathe. Inside a fall's sheet you are under water | by the cell, as today (drowning with the head out of a shallow river) | `surface_at`, read by `crates/sim` |
| 21 | Does falling into moving water break a fall? | Yes, where it is at least a block deep, standing or moving | only standing water; any water however thin, as in the classic game | the same depth test as today, on `surface_at` |
| 22 | The view from inside a fall's sheet | The whole frame turns to the under-water view for the frames the eye is in it | no under-water view in moving water (a second rule for "under water") | `eye_under_water` |
| 23 | Drops, mist, sound | Loose drops jump up where water falls nearly two blocks or more, at its foot and over its lip; twelve a block of wall, up to 0.8 block high, none past 40 blocks and none at Low (7.7). No mist, no sound | drops at every step of a stream (it is striped with dots); mist; sound: its own block | `LOWEST_FALL_16THS`, `WaterLook { drops, drops_high }`, `DROPS_FAR`, `FarQuality::shows_drops` |
| 24 | Does water push the player, items, boats? | Not yet; the direction it would push is fixed now (7.1) | a push in this block | `water::cell` |
| 25 | What does water wash away? | Nothing: it enters air only | plants and torches broken and dropped, as in the classic game, when such blocks exist | `Open` in the cell codes |
| 26 | Water over a shaft without a bottom | Falls to 160 blocks below a player, waits, and goes on when he follows | a depth cap (a tall cliff's fall would hang in the air) | `FLUID_RADIUS_V` |
| 27 | An old world after falls are built | It does not load into the new generator: the old world is moved aside and a fresh one starts, as at every change of the generator | keeping old worlds across generator versions (not this design's; already his choice) | `WORLDGEN_VERSION` |

### 12.1 Looks, with their variants

Where the design picks between looks, the variants are named here. Each is one field
of `WaterLook`, a small `Copy` value in `crates/voxel/src/water.rs` that the mesher and
the water pass are handed (as `Rings` is handed to what streams: state, not a global),
and a diagnostic flag `--water-look` sets a field for one run. So once a look is built,
its variants are drawn from the same eye at the same clock, as pictures beside the
goldens, and a second opinion is asked about them. The design's own best variant is the
default and is what the goldens pin; a variant is never a second code path, only another
value of the same one. Variants that would need another shader (smooth per-vertex foam,
shore foam by depth, a two-phase flow map) were measured and rejected in D15 and are
not built as variants.

| # | the look | default (A) | variants | the field, and the step that draws them |
|---|---|---|---|---|
| L-a | The edge of a sheet of flowing water | tapers to the ground: an open cell on a solid floor counts as height 0 at the corner (the classic look) | B: a small vertical edge (open cells left out of the mean, #347 as written) | `edge_taper: bool`; L8, from the eye of `water_flows_down_a_slope` |
| L-b | Foam at a fall's foot | every still top cell within one block of a foot cell at foam 3, within two at foam 1, drifting outward | B: the inner ring only; C: no drift (the foam stands still); D: none on the pool | `foot_foam: [u8; 2]` (inner, ring), `foot_drift: bool`; L6, from the eye of `a_fall_near` |
| L-c | How white a fall's sheet is | foam 2 all the way down, the same at every level of detail | B: foam 1 (bluer, near and far alike); C: foam 0 near and far (the classic blue sheet, lost against rock from afar) | `fall_foam: u8`, one value for level 0, the coarse wall and the far wall; L6 and L7 |
| L-c2 | How see-through a fall's sheet is | its own alpha, 1, whatever stands behind | 0.65 (the first default); B: 0.41 (the rock shows through, and brown soil turns the water mauve); C: the sea's rule kept (solid against the sky, changing with the background) | `fall_alpha`; L2 and L6, `a_fall_against_the_sky` |
| L-c3 | How see-through running water is | 0.88, whatever lies under it | B: by the way to the ground behind, as a lake (the first build: every step was read through it) | `run_alpha` |
| L-d | The lip of a fall | the rule's flowing lip, drawn as a slope from the river into the fall, as white as the river there and at least foam 1 | B: the lip drawn full height (a square shoulder) | `lip_full: bool`; L6, `a_fall_near` |
| L-e | Foam on rapids and against blocks | `rapid` 1 and 2 give foam 1 and 2; a player's flowing water piling against a block, and a river against a block a player put in it, foam 2; a river's own banks none | B: rapids only; C: none (foam at falls only) | `rapid_foam: [u8; 3]`, `pile_foam: u8`; L4, `a_river_runs` |
| L-f | How white foam is | light blue, `FOAM_COLOUR` (0.37, 0.61, 0.83) mixed at 0.75, white (0.86, 0.93, 1.0) only in thin threads where there is most of it (`white` 0.5), alpha lifted to 0.85 | B: one white, mixed at 0.85 (the first default: too white for the owner, who saw it run on 2026-12-24); C: one white, mixed at 1.0, alpha 1 (solid white) | `foam`, `white`, `foam_alpha`; L2, a hand-built mesh |
| L-g | How the flow reads | a tile of four patterns made at start (`flow_tile.rs`), read twice at two speeds; foam is where pattern and foam pass one | B: the still tile scrolled (measured contrast: it shows almost nothing); C: a tile with stronger streaks | `tile`; L2 and L4, `a_river_runs` at clock 0 and 0.5 |
| L-h | How fast it scrolls | 2 blocks a second for water that flows by the rule, 4 where it falls (one speed for a whole sheet, 7.3); 2 and 3 on rapids, 4 on generated falls | B: 1 everywhere (#347 as written); C: 1 for a player's water (a sheet of two speeds tears at its edges) | `speeds: [u8; 4]`; L4 and L8 |
| L-i | A river's rim | drawn at its `fill16`; the bank's own lift gives a quarter block | B: every river lowered 2/16 like the sea (a nearly empty top block sinks into its bed) | `river_drop_16ths: u8`; L4, `a_river_runs` |
| L-j | A coarse fall, 160 to 1,024 blocks and beyond | the riser between wet columns at a recorded fall is water with the sheet's own foam (L-c); a sloping river's risers are plain water | B: no wall (today: a cliff with a lip of water) | `fall_foam`; L6 and L7, `a_fall_at_300`, `a_fall_at_1500` |
| L-j2 | How the flow turns and changes speed | in steps: eight directions and four speeds, flat a face, so streaks turn 45 degrees on a block edge at a bend, as in the classic game | none cheap: a smooth turn needs a direction per vertex (measured out in D15) | the tables in `water.rs` |
| L-k | Do far falls move? | No: a still white band | a shimmer driven by the clock in the far vertex stage: not built as a variant (it would make every far frame differ from the last) | `far.wgsl` |
| L-l | Still water | unchanged in every pixel | gentle waves or a slow scroll on the sea: not built as a variant (his shore and colours are from images) | D16 |
| L-m | The colour under water in a river, and the view inside a fall | the sea's under-water view in both | a murky river; a clear view inside falling water: new looks, his to ask for | `crates/render/src/water.rs`, unchanged |
| L-n | A fall narrower than half a coarse cell, from far | the cell's rock riser is tinted toward foam by the river's share of the cell's width: a faint pale streak | B: not drawn, as its river is not; C: drawn at the cell's full width (2 blocks drawn 16 wide) | `fall_share` in the far face and the coarse riser; L7 |
| L-o | How many drops, and how high | 12 a block of wall, 0.8 block | A: 4, half a block (hardly seen from 20 blocks); B: 6 (too faint from 6 blocks); C: 12, 1.2 blocks | `drops`, `drops_high`; 7.7, `shots/water-drops` |

Mist and sound are not looks of this block (row 23). The looks of falls are
judged after step G0's census, on falls that exist.

## 13. What was not done

- Nothing was measured on the M3. The water pass's GPU time there has never been taken.
- The engine's own prices in section 8 (the rule through the window, the cache build, the
  pre-test, the overlay's copy of 6.5) were measured in S3 and S5 on machines of GitHub's,
  and not on a player's. A client's frame while a flood runs, and a flooding chunk's
  re-mesh time, are not measured: a laptop's, and step L8's, each with a limit that
  changes the design if it is missed.
- The classic prototype is a dense array with a made-up river and a made-up lake. It
  holds one queue, not two; the first critic measured why two are needed, and T40 is
  the test. The reach table was run in a copy of the prototype with the table as a
  switch (one line in `river_code`), not in the prototype as kept. The step-up heal was
  specified from the first critic's failing case; S2 built and ran it (T12). The step
  down and the corner came from S4's digging in generated land.
- **Water beside a volcano's lava is not asked when the level moves.** The lava's level
  rises and falls with the tick and makes no edit, and the rule asks a cell only after
  an edit beside it. So water a player poured into a crater keeps the shape it had while
  the lava under it sinks away, until something beside it changes. What asks those
  cells (the level's own passing, at most a layer in 60 ticks) is not designed here,
  nor in `VOLCANOES.md` (its §11).
- There is no generated fall in the blocks to run T1 on today.
- The shard seam (S7) is specified from the repository's pattern for items; nothing of
  it was run.
- The picture's surface, foam and fall rules are specified and costed per pixel; no
  picture of them exists yet. The corner rule by runs was worked by hand on the case
  that broke the first draft's, not run over random fields.

## 14. Contradictions between the three designs, and how each was settled

| # | the point | settled as | how |
|---|---|---|---|
| 1 | Which cells are asked after a change: 171 against "6 + 4", or about 122 with rule (b) | 171 for what moves and 26 for what stands (20 of them for a river's steps and corners) after a structural change, 5 otherwise | derived from what the rule reads (1 + 1 + 4 steps), and derived again by the first critic. The classic prototype's measurement did not decide (it passes at radii 6, 5 and 4 and fails at 3); T4 with a pit five blocks off does, and T10 records the reads. The "6 + 4" set is the right answer for the core rule alone (210 of 1,000 worlds stale without it) |
| 2 | Healing: two horizontal neighbours for still water and one for a river, against one neighbour on any of six faces | the first, with a river's columns a step up, a step down and over a corner counted too | the brief's rule (the classic game fills the gaps: two is its two-source rule) and a case worked through both: a one-block leak into an underwater room. The step-up count from the first critic's run (a dam at a step left 2 cells for good), the other two from S4's digging in generated land |
| 3 | A generated fall: the rule made blind to generated water beside cells the generator left open; or the generator emits a curtain; or a full falling column up to the upper water's top | the generator emits what `next` gives: a flowing lip over falling cells | derived from the rule (4.4); the blind rule leaves a fall with no cells, which the picture needs |
| 4 | A river top's reach: `min(6, (16 - fill16) / 2)` against a table from the drawn heights | the table, capped at 6 | arithmetic over all 16 fills against "never higher beside the brook"; the cap from `river_ground.rs` and the count that 85% of river columns are one block deep. Run in a copy of the classic prototype with the table as a switch: at rest, the same bytes in every order, a trench from a top block of 6 gives levels 6 and 7. The prototype as kept still holds the formula |
| 5 | Does a full river cell count for the two-source rule? | Never | the classic prototype rerun: 21 sources made on one river when they count; the design that counted them relied on the blind rule of point 3 |
| 6 | Where water runs: a region round players with parked cells, against everywhere with parking at unloaded chunks | the region | the repository: nothing enters `Unloaded` (`chunk_state.rs`), the server has no loaded-chunk grid, the world has no bottom |
| 7 | The region's radius: 8 chunks, against 4 chunks and 64 blocks below | 12 chunks across, 10 up and down | the repository: what level 0 can draw (`node.rs:258-330`, the squash of 2 in `streaming.rs:47`: 10 or 11 chunks across, 9 up and down) and what a client is told of (`VIEW_VERTICAL`, 10). The first draft's 10 on every axis was neither |
| 8 | A player's fall from far: at every distance, level 0 only, or "where a coarse cell picks its column" | level 0 only | the repository: `coarse_nodes_do_not_reflect_edits`; no coarse cell picks an edit |
| 9 | The corner rule: by rows, by rows with a taper, by joined absolute heights | absolute heights cut into runs round each corner, with the taper on a solid floor | the three rules written out over a river's block boundary, a lip and a shore; then the second critic's case (tops at 0, 16, 16, 32 round one corner) showed "joined to this cell" gives one corner three heights, and the rule became a function of the corner |
| 10 | Which way water runs: three functions with three signatures, two of them in a crate the mesher cannot reach | one, `water::cell` in `crates/voxel`, 0 to 9 | the crates' manifests: `crates/world` depends on `crates/voxel` |
| 11 | The budget and the view: 4,096 cells in 1 ms on `World`, against 2,048 on a cache with workers | 256 moving cells a tick on one thread, through a window; standing water outside the budget | measured: 842 to 914 ns a cell on an array, 4,327 through a map; the tick is inside the host's frame (`game.rs:787-835`); 131 of 153 steps of the large flood ask more than 2,048 cells, so a budget spent on the due tick is a spike one tick in fifteen |
| 12 | "Supported": moving water spreads over solid, sources and generated water, against over solid only | over solid only, and a cell over water is a drop | the classic game's wiki, and the rerun: under the first, one touch grows a river by 17 to 20% |
| 13 | What is sent: an edit per cell, or a fluid batch per chunk | a batch of block edits per chunk, for water and for every other edit, live, at backfill and at join | `wire.rs`: 15 bytes against 4; and one road for every changed block, a drained cell included (D13, D21) |

## 15. What can wait

Found by the two critics, not blocking, each with what would be done.

| # | what | what would be done, and when |
|---|---|---|
| W1 | Nothing orders the sides of two falls over one pixel, nor a low top of one node against a higher one of a node whose highest is lower. (Of two tops the lower was drawn over the higher: seen in L2's pictures, and in D18 since.) Seen on 2026-12-24 in the hand-built fall: 22 pixels of 518,400 go by the order its chunks came in, most likely its loose strands against its body in the next chunk, and `a_fall_before_the_sea` is red on it | an order by distance: a draw for each node with sides that run, where one draw does them all today |
| W2 | A diagonal river's streaks jump 0.15 of a tile when the render anchor moves (4,096 x 0.7071 is not a whole tile; `crates/render/src/anchor.rs:45`) | done in L2: a diagonal of `FLOW` is 181/256 along each axis (7.3), T33's wrap test asks a rebase, and `the_water_does_not_jump_when_the_anchor_moves` asks it of a frame |
| W3 | A trench from a brook runs 1 to 7 blocks by a number the player cannot see: 17.7% of river columns give 7, 25% give 1 (7.6) | the variant of choice 9: reach always 0 and the fed cell's *drawn* height capped at its feeder's surface, a rule in `water::cell` only; drawn beside the default once L8 exists |
| W4 | A fluid batch for a chunk whose level-0 node is not selected asks for a mesh nobody draws, and each batch cancels the chunk's mesh job in flight (`crates/app/src/streaming.rs:2187-2213`): a chunk touched four times a second whose job waits longer than 0.25 s shows no new mesh until the flood stops | 6.3 skips unselected chunks, and S5 takes one snapshot a frame, not a chunk. Cancelling costs a chunk no place: jobs are worked nearest first since 2026-12-16 (`job_order`), not in the order asked, so only a job that a worker has in hand is lost. L8's bench row records the longest wait |
| W5 | Every client whose view holds a chunk is sent its water, 64 chunks across, though it is drawn to 10 | an interest radius for water. It would be a second rule for who is told what, so it waits until the ceiling of 62 kB/s is seen to matter |
| W6 | A drained flood's cells stay in the overlay as air until the next load (D13) | the autosave drops entries equal to the generator in chunks no client has in view; when a long session's overlay is measured to grow |
| W7 | The settle bound the prototype asserts (`8 * (h + 1) + made`) is not the one stated, and neither was checked with the budget on | done in S2: T11 asserts the stated bound in ticks, at budgets of 256 and 16 |
| W8 | `PARK_CAP` and the unpark order by distance are specified, not measured | S5's bench: a player leaving and re-entering a large flood |
| W9 | A spectating camera sees parked water (the region follows bodies) | the region follows the camera too, when spectating is a mode players use |
| W10 | `--ring-schedule` (a diagnostic) can draw level 0 past the fluid region | T44 runs with the game's schedule; the flag's help says so |
