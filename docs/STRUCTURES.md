# Structures and villages

**Status: designed and prototyped on 2026-12-23. Nothing of it is in the game.** A critic
reads it next; then it is built in the steps of §11.

Every number below carries where it comes from:

- **measured**: the prototype of §12 (one thread of an Intel i7-8750H laptop, release
  build, the machine shared with other jobs, so times are upper bounds);
- **repository**: a file and line, or a section of `docs/PHASE3_ARCHITECTURE.md`
  (written §12.x, §9.x) or `docs/PHASE1_ARCHITECTURE.md` (written P1 §x);
- **source**: the paper, cited as doi:10.1109/CoG57401.2023.10333146;
- **estimated**: worked out from the others, not yet measured. Each has a test or a
  bench line in §10 that replaces it with a measurement.

---

## 1. The owner's words, and what the player gets

> *"Je kan ook alvast bedenken hoe structures zouden werken en in de wereld zouden
> zitten. hoe zouden dorpen werken?"* (23 December 2026, §12.22.8)

His world (§12.22): mostly mountains and hills, now and then a flat delta, young steep
ranges and old gentle ones, a sea that winds into the land, rare giant canyons, rock
layers that show their ore by their colour, and emerald as *"a kind of currency, rare"*.
The paper this design builds on (doi:10.1109/CoG57401.2023.10333146) grows a settlement the way a
real one grows: a first piece of road on the flattest ground, then many small agents that
each add one road, one plot, one farm, a wall, step after step, each choosing the best of
a few random places that meet its rules.

**What the player gets.**

1. **Villages that fit their valley.** Streets bend with the land, houses stand where it
   is level, fields lie outside, a bridge crosses where the river is narrow. No two are
   alike, and the same seed gives the same village on every machine.
2. **Villages built from what the place has.** The walls are the rock of the mountain
   behind them, in the colour that tells which ore that layer holds. The timber is the
   wood that grows there. Roofs are steep where it snows and flat in the desert.
3. **A country, not dots.** Roads run between settlements along the valleys and over the
   passes, with a shelter on the pass and a bridge at the river. Following a road always
   leads somewhere.
4. **Old and new.** Living villages where people would live, ruins where they gave up:
   high, cold, dry, or far from everything. A ruin is the same village, stopped early
   and left to the weather.
5. **Nothing pops.** A village is seen from the next ridge as it is seen from its
   square: the same outline at every distance, as trees are (§9.7, §9.16).
6. **Something to earn.** Villages buy what the player digs and grows and pay in
   emerald; emerald buys what cannot be made. Ruins hold a few.

**What it does not include.** Inhabitants. The game has no creatures yet (eating and
being attacked were deferred in phase 2, `ROADMAP.md`). The plan keeps what they will
need (§6.7): every home has beds, every workshop a workplace, every plot a build year.

---

## 2. What is already there (repository)

| Fact | Where |
|---|---|
| A structure today is the oak: its shape in `assets/structures/oak.ron`, its placement in code, a pure function of `(seed, chunk column)` with a declared reach. A chunk runs the placement for its nine columns and keeps the blocks that land inside it. Nothing is queued or written into a neighbour | P1 §8.4; `crates/world/src/worldgen/trees.rs:202`, `:222`; `crates/voxel/src/structure.rs:1` |
| Only edited chunks are saved; everything else is generated again | P1 §7.4 |
| Everything is a pure function of seed and position; a cache is an accelerator only, and a cold cache and one warmed from far away agree bit for bit | §3 |
| Every world feature is a field of the column record or a pure function of one, read by the voxels and the far terrain alike | §2; `crates/world/src/worldgen/mod.rs:272` |
| What a surface wears is `Cover` (land, bench, bare) | `crates/world/src/worldgen/mod.rs:135` |
| Four maps, each a pure value of `(seed, level, region)`: nodes 16,384 / 2,048 / 256 / 32 blocks apart, 64 x 64 nodes a region. Levels 0 to 2 keep their rivers; level 3 keeps the ground | §12.3, §12.13; `crates/world/src/worldgen/map/mod.rs:93` |
| A node holds its place, height, the neighbour its water runs to, the area it drains, and whether a river runs there | `crates/world/src/worldgen/map/node.rs:43`, `:96` |
| A chunk or patch whose map region is not made is not started; its coarser parent stays drawn | §12.3, item 6 |
| A canyon is decided by a cell of 64 km from that cell alone, and its box lies inside the cell, so a column asks one cell | §12.21.3 |
| Climate is four integers a column: sea-level temperature, its swing, humidity, its swing; colder with height | §12.16 |
| The rock stack exists; rock kinds with an ore each, in the canyons' eight colours, are #570 | §12.15, §12.22.5, issue #570 |
| A tree past the voxel rings is three boxes drawn one by one while it is 3.5 pixels tall, then a tint of its ground | §9.16 |
| A player walks 5 blocks a second and has no step-up: a one-block step is a jump | `crates/sim/src/physics.rs:67` |
| The only block entity is the furnace | `crates/world/src/block_entity.rs:51` |
| `WORLDGEN_VERSION` is 6 | `crates/world/src/worldgen/mod.rs:782` |

---

## 3. Decisions

Each with its reason and what was turned down.

### D1. A structure is generated, never stored

A structure is a pure function from `(seed, position)` to blocks, laid over the ground
exactly as a tree is. A chunk asks which structures can reach it and keeps the blocks
inside itself. The save holds only what a player changed.

*Reason.* It is the rule the world already has (P1 §8.4, §7.4, §3), and the only one
under which a chunk made first, last, on the server or on a client is the same chunk.

*Rejected.* **Writing a structure into the world when its first chunk loads** (how the
classic voxel game does it): it needs pending writes for chunks not yet made, a merge
order, and saved "structure starts"; P1 §8.4 turned it down for trees for those reasons.
**Saving generated villages**: saves stop being proportional to what was built.

### D2. Where things are is decided on map level 2, in a fifth map: the realm

Which node holds a settlement, of which size, living or ruined, and which settlements a
road joins, is a pure value of `(seed, map-level-2 region)`: **the realm** (§5). It reads
the level-2 nodes (256 blocks apart) and the climate, nothing finer.

*Reason.* (a) A road's far end must be known without making the land in between at block
detail; level 2 is made for the whole view anyway, being the parent of every level-3
region. (b) The same answer serves the horizon, a map item and the chunk underfoot.
(c) Measured: level 2 predicts well enough. Of 2,441 land nodes of level 2 on the default
seed, every one has a 128-block box with at least half its ground level within 192 blocks
(with the rock layers switched on: 98% to 100% by relief class). So a place chosen on
level 2 can always be given a site on level 3 (§12.3).

*Rejected.* **Deciding per cell of 1,024 blocks from level 3** (the canyon's pattern):
correct for one village, but a road needs the settlements up to 4 km away, each needing
its own level-3 scan with margins: about 100 level-3 regions for one countryside chunk
on a cold server (estimated: 5 x 5 districts of 4 km). **A noise field of "population"**:
blind to valleys, rivers and coasts, which is where the paper's believability comes from.

### D3. A settlement is planned once, as a small 2D plan, and built chunk by chunk from it

The paper's four phases (source) become three pure values and one pass:

| Paper | Here | Pure value of | Size | Cost |
|---|---|---|---|---|
| terrain analysis | **site**: the box, the centre | settlement, level-3 ground | 32 B | under 1 ms (est.) |
| blueprint planning, differentiation | **plan**: roads, plots with kind, floor height and build step, wall, farm masks | site, the real columns of its box | 0.25 to 2 kB (measured) | 1 to 4.5 ms, after 4 to 220 ms of reading columns (measured) |
| block placement | **chunk pass**: the blocks of the pieces that reach this chunk | plan, position | none kept | 1 to 2 µs a touched chunk for plain houses (measured) |

*Reason.* This split is what makes it stream (§6.6). Planning needs the whole box and is
iterative, so it cannot be a chunk's job; but it is small and two-dimensional, so it is
made once, off the frame, long before the player arrives. Placing blocks is large but
local, so it is each chunk's own.

*Rejected.* **Planning inside chunk generation**: 250 ms in a job that has microseconds.
**Planning at 4-block resolution**: no cheaper where it matters (reading the columns
dominates, not the loop) and plots lose their doors. **A fixed set of hand-made villages
pasted on flat ground**: what the paper was written against; it cannot adapt to a valley.

### D4. The loop is bounded, positional and in integers

Fixed number of steps; a fixed number of candidates weighed per agent turn; every search
has a node budget; every random draw is `hash(seed, settlement, step, agent, draw)`;
heights and scores are integers; ties break on the cell index. Stopping after any step
gives a valid plan (the paper's "anytime" property, source), and a plan of 60 steps
starts with the plan of 30 (measured, §12.2).

*Reason.* P1 §8.2 (positional hashing, never a stream), §3 and §4 (integers after one
quantisation). The prefix property gives three sizes and the ruins for free (D9).

*Rejected.* **A random stream through the whole loop**: adding one agent would re-roll
every village in every world. **Running until nothing changes**: no bound on time.

### D5. What changes the ground is in the column record; what stands on it is a piece

Roads, yards and levelled plots change what a column *is*: its cover, and under a
building its surface by at most two blocks. They are fields of the column record, read
by every level of detail through the one function (§2). Walls, roofs, bridges and
furniture are **pieces**: boxes of blocks laid over the column, as a tree is.

*Reason.* §2 is binding, and it is the owner's first priority that nothing changes as he
walks up to it. A road drawn only at level 0 would appear at the ring's edge.

*Rejected.* **Everything as an overlay**, the ground untouched: floating foundations and
half-buried doors, which is what the paper's jury criticised (source, its section on the
jury's comments). **Carving and filling freely** (terraces of ten blocks): changes far
means and river banks; kept to two blocks, and a steeper place gets a smaller building
or none.

### D6. A building is its outline first

A building is at most eight solids (boxes, gable prisms, lean-tos). Its blocks are the
shell of those solids with details cut *inside* the shell: doors, windows, rooms. The
coarse voxel levels and the far terrain draw the same solids in flat colours.

*Reason.* The outline at a distance is then the outline up close by construction, not by
tuning (the lesson of §9.7 and §9.16, where a tree's far stand-in had to be fitted to
its silhouette afterwards).

*Rejected.* **Free-form templates per building** as the only source: each needs its own
hand-made stand-in, and the two drift. Templates stay for small things (D7). **The
paper's cell structures** (prefabricated cells tiled by a height map, source): kept as
an idea for the hall, expressed as solids.

### D7. Three kinds of structure, one chunk pass

| Kind | Examples | Decided by | Reach |
|---|---|---|---|
| **Small** | cairn, shepherd's hut, shrine, ruined tower, mine adit, lighthouse, wayside stone | a cell of 256 blocks, from itself alone; its box inside the cell | 32 blocks |
| **Settlement** | hamlet, village, town; living or ruined | the realm (D2), then site and plan (D3) | 192 / 256 / 384 box |
| **Way** | road, trail, bridge, pass shelter | the realm's links, each hop refined on level 3 | the hop's box |

One pass in chunk generation asks all three through one index (§4.3).

### D8. Materials are roles, filled from the place

A building is written in **roles** (plinth, wall, frame, floor, roof, trim, path, fence,
window, door, light). A settlement's **palette** fills the roles once, from the rock that
crops out there, the wood that grows there and the climate (§7). The palette is data.

*Rejected.* **A style per biome written by hand**: the biome list is not decided (#365),
and the owner's rock layers already vary within one biome.

### D9. A ruin is a village that stopped

Same realm, same planner, fewer steps, then a decay pass in the chunk pass (§7.5).

### D10. The emerald enters by trade, not only by mining

Villages pay emeralds for goods and sell for emeralds (§8.5). The ore keeps its own rare
layer (§12.22.5, #570).

---

## 4. The structure system

New code lives in `crates/world/src/worldgen/built/`; shapes and palettes in
`assets/structures/`, `assets/palettes/`, `assets/templates/`, loaded by `cubara-voxel`
beside the other registries (as `structure.rs` says, the world crate has no serde).

### 4.1 Types

```rust
/// What a piece's cell does to the block the ground gave.
pub enum Cell { Keep, Air, Block(BlockId) }

/// One solid of a building's outline (D6). Coordinates are blocks from the piece's origin.
pub struct Solid { pub min: [i8; 3], pub max: [i8; 3], pub form: Form, pub role: Role }
pub enum Form { Box, Gable { along_x: bool }, Lean { toward: u8 }, Flat }

/// A thing that stands on the ground: a building, a bridge, a well.
pub struct Piece {
    pub origin: [i32; 3],        // world blocks; y is the floor
    pub size: [u8; 3],           // its box; nothing of it lies outside
    pub kind: PieceKind,         // which generator, or which template
    pub facing: u8,              // 0..4, the side its door is on
    pub palette: PaletteId,
    pub decay: u8,               // 0 whole .. 255 a trace on the ground
    pub key: u32,                // hash(seed, owner, index): its own draws
}

/// Pure. The same answer from every chunk the piece reaches.
pub fn piece_cell(piece: &Piece, kinds: &Kinds, at: [i32; 3]) -> Cell;
/// Pure. The solids the coarse levels and the far terrain draw.
pub fn piece_solids(piece: &Piece, kinds: &Kinds) -> ArrayVec<Solid, 8>;

/// What a column gets from the built world (D5), added in `WorldGen::ground_at`.
pub struct BuiltColumn {
    pub cover: Option<Cover>,    // Road, Trail, Yard, Field
    pub surface: Option<i32>,    // a levelled plot's floor; within 2 of the land's own
    pub no_tree: bool,
}
```

`Cover` gains `Road = 3`, `Trail = 4`, `Yard = 5`, `Field = 6`. A road's top block is
the palette's `path`; under it the land's own layers.

**The rule that makes a piece chunk-independent:** `piece_cell` may read the piece and
the position, and nothing else. It may not read the ground. What a piece needs of the
ground (its floor height, how deep its plinth goes) is in the plan (`Plot::pad`) or in
`BuiltColumn::surface`, both made before any chunk asks.

**Order in a cell.** Player edits, then pieces (`Block` and `Air` win, `Keep` passes),
then trees, then the ground. Two pieces never overlap: the planner's plot map forbids it
inside a settlement, and boxes of different owners are kept apart by §4.2.

### 4.2 Who owns which ground

| Owner | Its ground | Kept apart by |
|---|---|---|
| a small structure | a box inside its 256-cell | the cell |
| a settlement | its box: the site's origin and the class's side | settlements are at least 6 level-2 nodes (1,536 blocks) apart (§5.2); a box is at most 384 wide and lies within 256 of its node |
| a way | columns within 1 block of the hop's line, outside every settlement box | a hop ends at a settlement's centre; inside the box the plan owns it (§6.2) |
| a small structure against the two above | not placed if its box touches a settlement's reach or a way | asked of the index (§4.3), both pure |

A settlement's box crosses chunk, level-3 and level-2 borders freely. Nothing depends on
a border: the realm's rules are local (§5.2), so two regions that both look at a node
near their shared border give it the same answer, and the test of §10 (T3) makes one
settlement from both sides.

### 4.3 The index: what a chunk asks

```rust
/// For one cell of 1,024 x 1,024 blocks: what is built in it. An accelerator (§3).
pub struct BuiltCell {
    pub settlements: ArrayVec<SettlementId, 4>, // whose reach (node +- 448) touches the cell
    pub hops: Vec<HopId>,                       // whose box touches the cell
    pub chunks: [u64; 64],                      // one bit a chunk column: anything built here
}
impl WorldGen {
    /// None for nearly every tile. Made with the tile, as `Rivers` and the canyon patch are.
    fn built_over(&self, min: [i32; 2], max: [i32; 2]) -> Option<Arc<BuiltPatch>>;
}
```

A chunk is 16 wide and 1,024 is a multiple of 16, so a chunk lies in one cell. The pass:

1. `chunks` bit clear: done. One load and one test (estimated under 100 ns).
2. Else collect the plots, hops and small pieces whose boxes meet the chunk (the plan
   keeps a per-chunk list, §6.5) and run `piece_cell` over the overlap only.
3. `ground_at` reads `BuiltPatch` for cover and surface where the tile has one.

The `chunks` bits need the plans of the cell's settlements, so the first chunk of a cell
with a settlement waits for the plan, as a chunk waits for its map region (§12.3, item
6). A cell without a settlement or a way never waits.

### 4.4 Drawn far away

| Distance | Ground (roads, yards) | Pieces |
|---|---|---|
| level 0 | the column record | their blocks |
| voxel levels 1 to 3, to 1,024 blocks | the column record through the coarse rules, as any cover | their solids as one instanced draw, in the flat colour each role's block has per face (the oak's `oak_shades` rule, §9.16) |
| far terrain | cover counts in a quad's top as a share, as the wooded share does (`QuadGround::trees`) | solids one by one while 3.5 pixels tall (`FULL_PX`, the trees' fade), then a tint of the quad's top in the roof's colour by built share |

How far (estimated from §12.7's pixel, 0.00107 of the distance at 1080 rows): a house 8
blocks tall is drawn one by one to about 2.1 km, a hall of 14 to 3.7 km, a tower of 24 to
6.4 km; beyond that a village is a warmer patch in its valley. A far patch carries the
solids of the settlements whose box meets it, from the plan; the plan is asked for when
the patch first reaches the level that draws solids, which is the moment that starts the
planning (§6.6).

The far trees' machinery (`cubara_world::far_trees`, `cubara_render::far_trees`) is
widened from "oak boxes" to "solids with a colour": one instanced draw, no second path
(`ARCHITECTURE.md` rule 5).

### 4.5 Edits, block entities, versions

- Breaking or placing a block in a village is an edit like any other: the chunk is saved
  whole (P1 §7.4). A village does not grow back.
- A generated chest or trading stall is a block. Its contents are a pure function of
  `(seed, owner, slot)` and become a block entity in the chunk's side table when a
  player first opens it; from then on it is saved (P1 §3.6).
- Turning structures on changes generated blocks: one `WORLDGEN_VERSION` step, in the
  last build step, with every changed golden listed.

---

## 5. The realm: where settlements and roads are

### 5.1 The value

```rust
/// Pure value of (seed, map-level-2 region). About 16 x 16 km.
pub struct Realm {
    pub settlements: Vec<Settlement>,   // those whose node is in the region
    pub links: Vec<Link>,               // those whose lower end is in the region
}
pub struct Settlement {
    pub node: [i64; 2],                 // level-2 node index
    pub class: Class,                   // Hamlet, Village, Town
    pub setting: Setting,               // Valley, Confluence, Delta, Coast, Lake, Pass, Oasis, Bench
    pub state: State,                   // Living, Ruin { age: u8 }
    pub key: u64,                       // hash(seed, node): its id and its draws
}
pub struct Link { pub a: [i64; 2], pub b: [i64; 2], pub hops: Vec<[i64; 2]>, pub trail: bool }
```

### 5.2 Choosing the nodes (pure, local, integers)

For a level-2 node `v` on land, from itself and its eight neighbours:

1. **Relief** `r`: the largest height step to a neighbour, in blocks.
2. **Water** `w`: a river runs through it (its amount `q`); or a neighbour is sea; or a
   lake reaches it.
3. **Climate** at its height (§12.16): annual mean `t`, humidity `h`.
4. **Setting and class**, first match:

   | Setting | Rule | Class at most |
   |---|---|---|
   | Delta | wet, `q >= Q_TOWN`, a sea neighbour, `r <= 12` | Town |
   | Confluence | two wet arms run in, each `q >= Q_ARM`, `r <= 24` | Town |
   | Coast | a sea neighbour, sea on at most 5 of 8 sides (a bay, not a cape), `r <= 48` | Village |
   | Lake | a lake within one node, `r <= 48` | Village |
   | Valley | wet, `r <= 64` | Village |
   | Oasis | `h < 250` and wet or a lake | Village |
   | Pass | on a link's hops, the highest hop, 40 blocks over both ends (§5.3; decided after links) | Hamlet |
   | Bench | none of the above, `r <= 96` | Hamlet |

   Dry land with `h < 250` and no water holds nothing (the owner: *"het mag best wel 10
   kms zijn zonder goed water"*, §12.22.1).
5. **Score** `s = 4 * water + (128 - r) / 4 + class bonus`, an integer. **Priority** is
   `(s, hash(seed, node))`.
6. **A node holds a settlement if** its score reaches `REALM_BAR`, and no node within 6
   nodes (Chebyshev) has a higher priority, and `hash(seed, node, 1) % 256 <
   REALM_KEEP[setting]`.
7. **Living or ruin**: `hash(seed, node, 2) % 256 < LIVING[zone]`, where the zone is
   temperate (`8 <= t <= 20` and `h >= 350`, the spawn's own rule, §12.16 item 7), harsh
   (`t < 2`, or `h < 250`, or above the tree line) or between. A ruin's age is a third
   hash.

Step 6 is a local maximum, so it reads a fixed neighbourhood and has no order: the same
node gets the same answer from any window that holds its neighbourhood. The realm of a
region is computed on a view of level 2 widened by 40 nodes (6 for the maximum, 2 for
the node rules, 32 for the links of §5.3), which is inside the eight regions round it.

### 5.3 Links

Two settlements `A`, `B` are linked if they are at most 16 nodes (4,096 blocks) apart,
no third settlement `C` is nearer to both than they are to each other (the relative
neighbourhood rule: local, symmetric, sparse, and it leaves no settlement with a
neighbour in reach unlinked), and a path exists within budget.

The path is a cheapest-path search over level-2 nodes inside the box of `A` and `B`
grown by 4 nodes (at most 25 x 25 nodes, so at most 625 expansions). An edge costs its
length times `1 + (8 * rise / length)^2`; a sea or lake node is closed; crossing a wet
river adds a bridge's price by its width. A road therefore runs along valleys and
crosses a ridge at its lowest saddle, which is how passes get their roads without
anyone looking for passes. A path steeper than one in two somewhere is a **trail**
(narrow, with steps) rather than a road. The owner wants a way up that can be found or
made with a few blocks (§12.22.3): a trail is that way, marked.

A link is its list of nodes. Two links that run through the same pair of nodes share
that **hop**: a hop is keyed by its two nodes, so there is one road.

### 5.4 Refining a hop (level 3, when a chunk or patch near it is wanted)

```rust
/// Pure value of (seed, the hop's two nodes). Points 8 blocks apart.
pub struct Hop { pub line: Vec<[i32; 2]>, pub bridges: ArrayVec<Bridge, 4>, pub trail: bool }
```

Each node has one **waypoint**: a settlement's centre (§6.1), else the gentlest dry
point within 64 blocks of the node on an 8-block lattice. The hop is a cheapest path
between its two waypoints over an 8-block lattice of the level-3 ground, inside their
box grown by 96 blocks (at most 3,100 cells): rise at most 4 per step for a road, 8 for a
trail; a river's channel may be crossed only square to it, where it is narrowest in the
box, and becomes a **bridge** piece by span (a plank up to 6 blocks, one stone arch up
to 16, arches on piers up to 40; wider is a ford with a jetty on each bank and no
bridge). Consecutive hops meet at the waypoint, which belongs to the node, not the hop.

### 5.5 What it holds, and what it costs

A realm of a level-2 region: 4,096 node rules, a local maximum, and (estimated from the
dials of §8.2) 20 to 40 settlements and as many links, each a search of at most 625
expansions: **estimated 3 to 8 ms and under 8 kB**, on a background worker, beside the
region's own 4.4 ms (repository, §12.13). A hop: one search of at most 3,100 cells,
estimated under 1 ms, about 250 bytes.

---

## 6. The village planner

The paper's method (source), kept: feature maps that every agent reads and updates; a
first piece of road on the flattest ground; a list of small agents that each try to add
one thing per step and may fail; every agent finds the places that meet its
constraints, weighs a random subset and takes the best; one agent may clear others'
plots for an important building; a wall once, round what stands at that step; generic
plots turned into homes, shops and works by a small economy with clustering. Changed:
what makes it pure, bounded and streamable.

### 6.1 The site

`site(settlement)`: on the level-3 ground (`Maps::tile`, a 4-block lattice) within 256
blocks of the node, the box of the class's side with the highest share of level, dry
lattice cells (rise at most 1 in 4), ties by position. The **centre** is the flattest
17 x 17 window in it nearest its middle. The site reads no rivers' carving and no
caves, so a link can be refined without the plan.

Measured on the game's land (§12.3): a 128-block box has a median level share of 0.71 to
0.74 on three seeds; with the rock layers on, 0.80 with a tenth of boxes under 0.24.
So nearly every node finds a box, and where it does not the class steps down (a village
becomes a hamlet, a hamlet a single hut): a link never ends at nothing.

### 6.2 What the planner reads

| Map | From | Use |
|---|---|---|
| height, 1 block | the real columns of the box (`tiled(..).remembering()`, `column`) | everything |
| water | `column.water_top` | no plot, no road but a bridge |
| pit | `column.top < column.surface` | no plot |
| slope | largest step to the four neighbours | roads, plots |
| the given roads | the hops that end at the centre, cut to the box | the first roads |

The paper kicks the growth off with a small piece of road on the flattest spot
(source). Here the roads from the neighbours are that piece: a village grows along the
road through it. A settlement with no link gets the paper's piece.

### 6.3 The agents and the schedule

One step runs, in this order (prototype: `proto/src/lib.rs`, `Planner::run`):

| Agent (paper's name) | Turn | Constraint | Weighs | Takes the best by |
|---|---|---|---|---|
| road, one per open end | every step | in the box, not water, plot or wall; 1 block a step, 1 in 2 overall | 5 headings of 16, length 7 to 12 | level free ground ahead, less climb, less turn |
| bridge | when an end meets water | water at most 20 wide, far bank within 2 blocks of height | straight on | first that fits |
| road split | every 2nd step | 14 blocks from a junction; at most `max_ends` open ends | 8 places on the roads | first that fits |
| road connect | every 3rd step | two road points 16 to 56 apart whose way along the roads is 2.5 times the direct way | 4 pairs; a search of 6,000 and one of 4,000 nodes | first that pays |
| civil plot, 3 agents | every step | beside a road, set back 3 to 4, relief at most 2, a 1-block gap all round | 24 places, 4 sizes (6x8 to 9x11) | near the centre, less relief |
| well | step 1 | relief at most 1 | 24 | nearest the centre |
| farm, 2 agents | from step 6 | outside the wall, relief at most 2 | 24, 3 sizes (10x12 to 14x14) | far from the centre |
| hall (the paper's "critically important") | step 10 | relief at most 3, a road beside it; **may clear plots** | 64 places within 30 of the centre | fewest plots lost, nearest |
| tower | steps 14, 26, 38 | at most 3 | 24 | high ground, far from its own kind |
| small things, 2 agents | from step 8 | relief at most 1 | 24, 3 sizes | near the centre |
| wall | once, towns only, step 40 | | | the hull of all plots but farms, pushed out 7 |
| differentiation | after the last step | a home while under 3 idle workers; works need 2; a shop needs 1 worker, 2 goods, 1 coin | every civil plot | shops near homes and shops and away from works; works near works and the edge |

To add later, each one agent and one piece generator, which is the paper's own point
(source, its future work): a mill (a river column beside the plot), a jetty and boats
(a plot on water at a coast or lake), a mine adit (where an ore's rock crops out within
the box, §7.3), terraces (farms that follow a contour: grown at plan time by widening
the farm cell by cell over columns of its own height, kept as a mask in the plan).

### 6.4 Sizes

| Class | Steps | Box | Wall | Buildings (measured on 36 real sites, §12.3) |
|---|---|---|---|---|
| Hamlet | 12 | 96 | no | about 6 on synthetic land |
| Village | 30 | 192 | no | 4 to 77, median about 35 |
| Town | 60 | 256 to 384 | step 40 | 4 to 102, median about 50 in a 192 box |

A ruin runs `steps * (255 - age) / 255`, at least 6: an old ruin is also a small one.

### 6.5 The plan

```rust
pub struct Plan {
    pub box_min: [i32; 2], pub side: u16,
    pub roads: Vec<Road>,      // points; the step each was laid
    pub plots: Vec<Plot>,      // x0, z0, w, d, pad, kind, facing, born: 10 bytes
    pub wall: Vec<[i16; 2]>,
    pub farms: Vec<FarmMask>,
    // made with it, for the chunk pass:
    pub cover: Bitmap2,        // road, yard, field: 2 bits a column
    pub per_chunk: ChunkLists, // which plots touch which chunk
}
```

`Plot::pad` is the floor's height: `(lowest + highest + 1) / 2` of the land's surface in
the plot, so within 1 of every column where the relief is at most 2, and at most 2 where
the hall allows 3. It is in the plan, so every chunk of a building has the same floor.

### 6.6 What makes it stream

The paper reports 33.0 to 134.3 s for one settlement, by build area and steps (source,
its table of total runtimes, measured there on an AMD Ryzen 7 3700U against the running
game). Why it takes that long there was not examined here. What was measured here is the
part this design needs:

| | Measured (§12) |
|---|---|
| the feature maps of a 128 / 256 box | 0.15 / 0.58 ms |
| the loop, 30 / 60 steps, 128 box | 0.84 / 1.53 ms (median of 40), 2.4 ms at most |
| the loop, 30 / 60 steps, 256 box | 1.14 / 2.58 ms, 3.4 ms at most |
| the loop on 36 real sites, 30 / 60 steps, 192 box | 0.9 to 2.8 / 1.2 to 4.5 ms |
| reading the 36,864 real columns of a 192 box | 4 to 86 ms; 7 to 222 ms with the rock on; slowest beside a river |
| a plan | 244 to 1,966 bytes |
| the blocks of one touched chunk (plain houses and roads) | 0.8 to 1.7 µs median |

So one settlement is **at most about a quarter of a second of one background thread**,
nearly all of it reading the land, and then microseconds per chunk. Five things make it
stream:

1. **The plan is asked for early and far away.** The first asker is the far patch that
   reaches the level drawing solids, kilometres out (§4.4). At 5 blocks a second
   (repository) a player covers 1.25 blocks in the quarter second.
2. **A frame never waits.** Plans are made by the workers that make map regions
   (`threads.rs`), nearest first, behind the regions they need. A chunk inside a box
   whose plan is not made is not started, by the existing rule (§12.3, item 6).
3. **Block placement is per chunk and independent** (D1, §4.1).
4. **Bounded.** The largest loop measured is 4.5 ms; the budget is 20 ms and a test
   counts the weighed candidates, not the time (§10, T7).
5. **Anytime.** A plan is valid after every step (D4), so the size of a settlement is
   the number of steps.

Kept: the 64 most recently used plans, each about 40 kB with its bitmap (estimated: 2.5
MB). A cache, so any of it may be dropped and made again (§3).

### 6.7 What a plan keeps for later

`born` (the step) is the building's age: older plots are nearer the centre, which the
paper uses for a chronicle (source) and which here orders decay and, later, style. A
home has `2 + (w * d) / 24` beds. A settlement's name is a pure function of its key
(§11, step 12).

---

## 7. Buildings and materials

### 7.1 The palette

```rust
/// Pure value of the settlement: asked once, at its centre and eight points round it.
pub struct Palette { pub role: [BlockId; ROLES] }
pub fn palette(seed: u64, s: &Settlement, place: &Place, table: &PaletteTable) -> Palette;
pub struct Place {
    pub rock: [RockId; 2],     // the two rock kinds most often under the soil in the box (#570)
    pub wood: Option<WoodId>,  // the commonest species; None above the tree line or in desert
    pub wooded: u8,            // share of the box a tree may grow on (`top_cover`)
    pub t: i32, pub wet: i32,  // climate at the centre's height (§12.16)
    pub snow: bool,            // the annual mean at the centre under 2 degrees
    pub reeds: bool,           // delta, lake or river with relief under 12
}
```

| Role | Rule |
|---|---|
| plinth, and the fill under a floor | the commonest rock, as cobble of that rock |
| wall | wooded share over a third and wood: planks on a frame of logs; else the commonest rock; in a town, the hall and the wall are always rock |
| trim, the hall's quoins | the second rock: two colours where two layers meet |
| frame, floor, door, fence | the local wood; with none, rock and no fence but a low wall |
| roof | by climate, first match: `wet < 250`: flat, of the wall's material, with a parapet. `snow`: steep (rise 3 in 2), wood shingles, else slabs of a rock marked `splits`. `reeds`: thatch, rise 1 in 1. Otherwise: rise 1 in 1 shingles in wooded land, else rock slabs |
| path | gravel of the commonest rock; planks on a bridge |
| light | a lamp (the light engine's block, when it exists; until then none) |

So a village under a red layer is red, and the player who has learnt that red rock
holds iron reads it from the next ridge. This shows nothing a cliff would not show, and
it is the owner's own rule doing it (*"de kleur matcht aan de ore"*, §12.22.5); no tool
points at ore.

Until #570 gives rock kinds and #364 species, `rock` is `cubara:stone` and `wood` is oak
everywhere: the palette table has one row, and villages are cobble and oak.

### 7.2 Building kinds

Each is a generator: `(plot, kind, palette, key) -> solids`, then cells from the solids.

| Kind | Solids | Inside |
|---|---|---|
| cottage (plot up to 7x9) | a box 4 high, a gable along the long side | one room, beds, a table |
| house (9x11) | a box of two floors, a gable; one in three an L with a lean-to | stairs, two rooms |
| shop | a house with an open front under the eave | a counter, the trading stall (§8.5) |
| works | a box, a gable, a chimney box | by hash: forge (a furnace), carpenter, weaver |
| barn (farms) | a long box, a steep gable | open |
| hall | a nave, a tower two to three times its height at one end, a lean-to aisle | benches, a chest |
| tower | a box 9 to 24 high, a flat top with a parapet | a ladder |
| well, stall, cart, bench, shrine, lamp post | a template (`assets/templates/*.ron`, at most 16^3, written in roles) | |

A door is on the side `Plot::facing` names, at the floor; if the road there is a block
lower, a step of the plinth's material stands before it.

### 7.3 The mine

Where the rock kind of an ore crops out within the box (asked of #570's one rule at the
surface under the soil), one works plot becomes a **mine**: a timbered mouth and an adit
of 12 to 40 blocks that follows the layer's own tilt, with the small clusters the layer
has there left in its walls. It shows a new player what *"de steenlaag volgen"* means,
and gives nothing the player could not dig. Mines are rarer than their rock: one
settlement in four that could have one (`MINE_KEEP`).

### 7.4 Fields

A farm plot is `Cover::Field`: tilled soil in rows along the contour, a fence or low
wall of the palette round it. Crops are blocks the game does not have; until it does, a
field is furrows.

### 7.5 Ruins

Decay is applied in `piece_cell`, per block, from `piece.decay` (the settlement's age
less the plot's `born`, so the oldest houses are the most ruined):

- a block survives if `hash(key, x, y, z) % 256 >= decay * weight[role] * (1 + height
  above the floor) / 8`; the weights fall from roof and frame (gone first) to wall to
  plinth (stays);
- over 96, no roof at all; over 200, the plinth's outline in the grass;
- yards and floors are `Cover::Land` again, so the world's own trees stand in the rooms;
- a road of a ruin keeps its cover where `hash % 256 >= age`: a path that comes and goes;
- a bridge loses its middle span over 128.

A ruin's solids are its walls cut to the mean surviving height, so the far outline
matches (D6). Chests in ruins hold the loot of §8.5.

---

## 8. The player's world

### 8.1 Where settlements sit

| Land (the owner's) | What stands there | From |
|---|---|---|
| a valley with a river | villages along the floor, every few kilometres, on the flat beside the water; a bridge; a mill | Valley |
| where two valleys meet | a town with a wall | Confluence |
| *"een deltalandschap dat vlak is"* | the largest towns, many farms, long straight field edges, thatch | Delta |
| the sea winding inland: bays, gulfs | fishing villages in bays, jetties; a lighthouse on a cape or an island | Coast; small |
| a lake | a village on the shore | Lake |
| passes between ranges | a road or trail over the lowest saddle, a shelter on top, a cairn every 200 blocks above the tree line | links; Pass; small |
| young, steep ranges | little: huts, cairns on summits, a ruined tower on a spur | Bench; small |
| old, gentle ranges | hamlets on benches, terraced fields | Bench |
| desert | villages only on water, flat roofs; ruins of those whose river dried up (a dry bed with a ruin is the story of §12.6's dried rivers) | Oasis |
| a giant canyon | a village on the floor as in any valley; a ruined tower on the rim; where a link must cross a narrow one, the one great bridge of that region | Valley; small; hop |
| a volcano | nothing within its cone; ruins on its lower flanks | small |
| cold and high | ruins outnumber the living | §5.2 step 7 |

### 8.2 How often (dials, each one constant)

The measurement that matters (§12.3): **the land does not ration villages.** On three
seeds, 85% to 99% of land boxes of 128 blocks are at least a third level, also at 400 to
1,200 blocks of height. So how many there are is ours to set, and it is set by what the
owner said about the sea: *"zo kan je wel het idee hebben van echt lost [...] zijn, maar
ben je nooit echt lang op zoek naar iets zonder een mogelijk doel te hebben"*
(§12.22.1). On land that becomes: something built is never more than a few minutes away
in land people could live in, and the wild stays wild.

| Thing | Target (estimated; pinned by the census of §10, T12) | Dials |
|---|---|---|
| any settlement, in temperate land with water | one per 9 to 12 km2: the next one 3 to 3.5 km off, 10 to 12 minutes on foot | the 6-node spacing, `REALM_BAR`, `REALM_KEEP` |
| living against ruined | 3 in 4 living in temperate land; 1 in 2 between; 1 in 5 in harsh land | `LIVING` |
| a town | one per 600 to 1,000 km2: one or two in view from a high peak | Delta and Confluence only, `Q_TOWN`, `Q_ARM` |
| a small structure | one per square kilometre in habitable land, one per 4 km2 in harsh land: within 900 blocks (three minutes) of nine places in ten | one candidate a 256-cell, `SMALL_KEEP[zone]` |
| a road | every settlement with another within 4 km | the link rule |
| a mine | one settlement in four that sits on an ore's rock | `MINE_KEEP` |
| a great canyon bridge | at most one per canyon | the hop rule |

On the spawn: the world starts on temperate land (§12.16 item 7), where three in four
settlements live, so a new player's first village is within about a quarter of an hour's
walk (estimated). It is not placed at the spawn: nothing is guaranteed (§12.22.5 item 7).

### 8.3 Roads, trails, bridges

A road is 3 wide, of the palette's path nearest it, on the land's own surface: it rises a
block at a time, at most one in two. A trail is 1 wide and may rise one in one. With no
step-up in the game (repository) a rise is a jump; when slabs or stairs exist a road's
rises take them, which is one rule in the hop's blocks. Bridges by span as in §5.4;
their deck is level at the higher bank, their piers stand in the river's bed and never
block it (a pier is one column wide per 6 of span; the owner's rule for islands, that
nothing blocks a river, kept for bridges).

### 8.4 Ruins against living villages

A living village: whole roofs, tended fields, paths, lamps, a well with water, stalls
that trade. A ruin: no roofs, trees in the rooms, a path in pieces, chests. Between
them, by age: an **abandoned** village (age under 64) is whole but dark and overgrown at
the edges, and does not trade.

### 8.5 The currency

The owner: emerald is *"a kind of currency, rare"* (§12.22.6), and need not be common.

1. **The emerald is the coin.** One item, from #570's ore. It has no other use.
2. **It enters by trade more than by mining.** Its layer is rare and nothing guarantees
   one nearby; a player who never finds it can still earn emeralds by selling. So the
   ore is a windfall, not a gate.
3. **The trading stall** is a block in a living village's shops and at the hall: a block
   entity (P1 §3.6) with a short list of offers. It works with no inhabitants, and when
   they exist one stands behind it.
4. **Offers follow the village.** A pure function of `(seed, settlement, stall)`:
   - it **buys** what it lacks: in a village of timber, rock and coal; in a village
     without a mine, the ores; everywhere, food when the game has it. Bundles for one
     emerald, as in the classic voxel game: 16 coal, 12 copper, 8 iron, 32 planks;
   - it **sells** what its works make and its place has: a forge sells steel tools (the
     step the owner made large on purpose, §12.22.6: five to ten emeralds buys what a
     special furnace would), a delta village sells seeds and saplings, a mine sells its
     ore; a town's hall sells a **map** to the nearest town, mine or ruin.
5. **A purse.** A stall holds 8 to 24 emeralds (by class) and refills by one a day
   (the calendar of #367); what it has paid out is the saved part of its block entity.
   So a village cannot be farmed without end, and emeralds stay scarce.
6. **Ruins hold a few**: a chest in the hall or the tower with 0 to 3 emeralds and
   ordinary goods, a pure function of `(seed, settlement, chest)`.
7. **Prices are data** (`assets/trades/*.ron`), every one PROVISIONAL.

---

## 9. Budgets

| What | Budget | Now |
|---|---|---|
| a chunk with nothing built (nearly all) | one bit test, under 100 ns | estimated |
| a chunk in a village | under 50 µs over the ground's own cost, and under 10% of a chunk's generation on `--bench worldgen` | 0.8 to 1.7 µs for plain houses (measured); full generators estimated 10 to 30 µs |
| `ground_at` in a tile with no settlement or way | unchanged: one `Option` test a tile | by construction |
| a realm (one per 16 km region) | 10 ms, 8 kB, background | estimated 3 to 8 ms |
| a site | 2 ms | estimated under 1 ms |
| a hop | 2 ms, 250 B | estimated under 1 ms |
| the columns of a plan | 250 ms, background | 4 to 222 ms (measured) |
| the planning loop | 20 ms and 40,000 weighed candidates | 4.5 ms and about 10,000 at most (measured) |
| a plan | 4 kB packed; 64 kept, 2.5 MB | 0.25 to 2 kB (measured) |
| a frame | never waits for any of it | by the rule of §12.3 item 6 |
| far solids | one instanced draw shared with the trees; at most 8 solids a building; a town of 100 buildings is 800 instances | the far trees draw 326,000 sites in view (§9.16) |
| the frame benches (`--bench gate`, `flight`) | no regression outside noise away from a village; the row in a village reported with its delta | to measure in step 5 |

The slow case to watch is the columns of a box beside a river with the rock on (222 ms):
it is the river ground's own cost (#561 is the open issue on it), paid once per
settlement on a worker.

---

## 10. Tests, each with the defect it catches

Every one is seen red once before it lands, with the injected defect in the pull
request's table (`CLAUDE.md`).

| # | Test | Catches |
|---|---|---|
| T1 | `a_chunk_with_a_building_is_the_same_alone_and_among_neighbours`: generate the four chunks a house spans in every order, and each alone in a fresh world | a piece that reads the ground or another chunk; order dependence |
| T2 | `a_cold_cache_and_one_warmed_from_far_away_agree` for realm, site, hop and plan | a cache that decides something (§3) |
| T3 | `a_settlement_near_a_region_border_is_one_settlement`: the realms of both level-2 regions, and of the corner's four, name the same node, class and links | a rule that reads the region instead of the neighbourhood; too small a margin |
| T4 | `the_realm_is_the_same_on_every_system`, `a_plan_is_the_same_on_every_system`: pinned fingerprints for three seeds | a float or a hash-map order in the path to a decision |
| T5 | `a_plan_of_60_steps_starts_with_the_plan_of_30` (the hall's clearing excepted, and listed) | a draw that depends on the total, a stream instead of positional draws |
| T6 | `no_plot_touches_water_a_road_a_wall_or_another_plot`, `every_plot_is_within_6_blocks_of_a_road`, `every_road_cell_is_reachable_from_the_centre` over 200 real sites | a broken constraint; an orphan road |
| T7 | `the_loop_is_bounded`: weighed candidates and search expansions under the budget on 200 real sites, the steepest and wettest included | an unbounded search |
| T8 | `a_floor_is_within_two_blocks_of_the_land` and `no_building_floats`: under every wall cell at the floor there is plinth or ground down to the land's surface | floating platforms (the paper's jury) |
| T9 | `the_column_record_agrees_at_every_level`: `lod_consistency` (§9.2) run in a village and across a road | a road or a pad that level 0 has and a coarse level has not |
| T10 | `a_village_swaps_nothing_where_the_voxels_end`: pixels drawn by one side only at the ring's edge, as `a_wood_swaps_nothing_where_the_voxels_end` (§9.16), bound from the first measurement | solids that are not the blocks' outline |
| T11 | `a_hop_meets_the_next_at_its_waypoint`, `a_road_never_crosses_a_lake_or_the_sea`, `a_bridge_blocks_no_river` (every channel column under a deck is still water) | broken roads; a dammed river |
| T12 | `a_country_of_settlements` (ignored, with its numbers): on 8 seeds of 64 x 64 km, settlements per 100 km2 by setting and zone, the share living, the nearest-neighbour distance, the share of temperate land within 900 blocks of something built | a dial that drifted; replaces §8.2's estimates |
| T13 | `a_tree_stands_on_no_road_and_in_no_living_house`, and `in_a_ruin_it_may`, at level 0 and for far trees | the two tree paths disagreeing |
| T14 | `a_palette_follows_the_place`: with a fixture of three rocks and two woods, a village on red rock is red, above the tree line it has no timber, in a desert its roofs are flat | a palette read at the wrong place or height |
| T15 | `a_ruin_is_its_village_decayed`: at decay 0 the blocks are the living village's; the kept share falls with decay and with height; the plinth outlasts the roof | decay that changes the plan |
| T16 | `a_stall_cannot_be_drained`: after the purse is paid out it buys nothing until the next day; reload keeps it | endless emeralds |
| T17 | `a_chest_is_filled_once`: opening, closing, reloading | loot made again |
| T18 | golden images: a village from its square, from 300, 1,000 and 3,000 blocks; a ruin; a bridge | the look, per commit |
| T19 | `--bench worldgen` gains `BUILT:` (a realm, a site, a hop, a plan's columns and loop, a village chunk, an empty chunk) | a cost that grew |

---

## 11. Build steps, one pull request each

| # | Step | Files | Needs | The player sees |
|---|---|---|---|---|
| 1 | **Pieces and the chunk pass.** `Piece`, `Solid`, `Cell`, roles, templates; the tree pass becomes "trees and pieces"; small structures on 256-cells (a cairn, a ruined hut) behind a switch. T1 | `worldgen/built/{mod,piece,small}.rs`, `trees.rs`, `world.rs`, `voxel/src/template.rs`, `assets/templates/` | none | with the switch: cairns and huts |
| 2 | **The realm.** Settings, classes, living or ruin, links; `examples/realm_map` draws it. T2 to T4, T12 | `built/realm.rs`, `map/maps.rs` (a cache slot) | none | nothing; a picture for the owner of where villages and roads would be over 64 km |
| 3 | **Site and plan.** The prototype's loop moved in, the hops as given roads; `examples/settlement_map`. T5 to T7 | `built/{site,plan,agents}.rs` | 2 | nothing; pictures of plans on real sites |
| 4 | **Ground and plain houses.** `Cover::Road`, `Yard`, `Field`; pads in `ground_at`; `BuiltPatch` with the tile; trees kept off; cottages of cobble and oak. T8, T9, T13 | `worldgen/mod.rs`, `columns.rs`, `built/{index,house}.rs`, `far.rs` (cover shares) | 1, 3 | with the switch: a village of plain houses and paths, at level 0 |
| 5 | **Every distance.** Solids at voxel levels 1 to 3 and in the far terrain; the tint. T10, T18, bench rows | `world/src/far_trees.rs`, `render/src/far_trees.rs`, `far_trees.wgsl`, `app/src/far_trees.rs` | 4 | the village from the next ridge, with no change walking in |
| 6 | **Ways.** Hops, road and trail blocks, bridges, the pass shelter. T11 | `built/{hop,bridge}.rs` | 2, 4 | roads from village to village, bridges, a shelter on a pass |
| 7 | **Palettes.** Roles from rock, wood and climate; `assets/palettes/`; roof forms. T14 | `built/palette.rs`, `voxel/src/palette.rs`, new blocks (§13, last row) | 4; fully only after #570 and #364 | red villages under red rock, flat roofs in the desert |
| 8 | **Building kinds.** House, shop, works, barn, hall, tower, farm fields, well and the other templates; interiors | `built/kinds/*.rs`, `assets/structures/`, `assets/templates/` | 4, 7 | a village that reads as one: a hall, a square, workshops at the edge |
| 9 | **Ruins.** Decay, abandoned state, overgrowth. T15 | `built/decay.rs` | 5, 8 | ruins |
| 10 | **On in the game.** `WORLDGEN_VERSION` (the lead gives the number), pins, every changed golden with its reason, `BENCHMARKS.md` rows, T19 | `worldgen/mod.rs`, goldens | 1 to 9 | all of it, in a new world |
| 11 | **Emeralds.** Chest and loot; the trading stall, purse, `assets/trades/`. T16, T17 | `world/src/block_entity.rs`, `sim/src/inventory.rs`, `server/`, `render/src/ui.rs` | 10; the emerald item of #570; the calendar of #367 for the refill | selling coal for emeralds, buying a steel pick |
| 12 | **Names, the mine, the mill, jetties, terraces, the lighthouse.** One agent and one generator each | `built/kinds/`, `built/names.rs` | 10; the mine needs #570 | a name on a sign at the road; a mine that follows its layer |

Steps 1 to 3 change no generated block and can land at once, in parallel after step 2's
types. Step 4 is the first that touches `ground_at`, and is where the lead should look
hardest.

---

## 12. The prototype

In `proto/` beside this file, outside the repository: `src/lib.rs` (the planner, the
chunk pass, the picture), `src/bin/plan.rs` (synthetic land), `src/bin/land.rs` (the
game's land, read through the repository's world crate as a path dependency, nothing in
the repository changed), pictures in `proto/out/`. Run with
`cargo +1.98 run --release --offline --manifest-path proto/Cargo.toml --bin plan` and
`--bin land -- proto/out 16384 [seed ...]` (`ROCK=1` switches the rock layers on).

### 12.1 What it is

The loop of §6.3 as written there, in integers, with positional draws; the wall as a
hull; the economy; a chunk pass of plain gabled boxes with doors and windows. Not in it:
the realm, hops, palettes, decay, the far solids.

### 12.2 The loop on synthetic land (measured; 40 seeds each)

| Box / steps | Feature maps | Loop, median / max | Buildings | Plan | Candidates weighed | A touched chunk |
|---|---|---|---|---|---|---|
| 96 / 12 (hamlet) | 0.08 ms | 0.28 / 0.46 ms | 6 | 299 B | 1,584 | 1.3 µs |
| 128 / 30 | 0.15 ms | 0.84 / 1.23 ms | 13 | 731 B | 4,807 | 1.6 µs |
| 128 / 60 | 0.15 ms | 1.53 / 2.44 ms | 13 | 1,927 B | 9,998 | 1.7 µs |
| 256 / 30 | 0.58 ms | 1.14 / 2.55 ms | 30 | 1,146 B | 4,948 | 1.7 µs |
| 256 / 60 | 0.58 ms | 2.58 / 3.38 ms | 34 | 3,333 B | 9,856 | 1.7 µs |

The paper's table for the same four sizes reads 33.0, 38.7, 111.7 and 134.3 s (source).

- Two runs, and a run on a copy of the land, give the same plan on all 200 (asserted).
- Every plot the 60-step plan placed before step 30 is in the 30-step plan (67 of 106
  plots; one site checked).
- Rougher land gives smaller villages without any rule saying so: 49, 19, 3, 0 and 0
  buildings at five steps of roughness, in about 1 ms each.

### 12.3 The game's land (measured; three seeds, 16 x 16 km round (1792, 1792) each)

| | default seed | seed 1000 | seed 3000 | default, rock on |
|---|---|---|---|---|
| land boxes (of 65,536) | 67% | 100% | 100% | 67% |
| height over the sea, p10 / p50 / p90 | 81 / 263 / 466 | 400 / 638 / 903 | 547 / 742 / 972 | 88 / 276 / 470 |
| level share of a 128-box, p10 / p50 / p90 | 0.59 / 0.71 / 0.81 | 0.45 / 0.74 / 0.96 | 0.49 / 0.73 / 0.91 | 0.24 / 0.80 / 1.00 |
| boxes at least a third level | 99.5% | 96.2% | 99.0% | 84.7% |
| ... of those, with a river through them | 1,985 | 3,364 | 3,726 | 1,609 |
| ... on a coast | 311 | 0 | 0 | 207 |
| ... on a pass (saddle test at 384 blocks) | 2 | 9 | 13 | 35 |
| lakes; rivers over 8 wide | 0; 0 | 0; 0 | 0; 0 | 0; 0 |
| level-2 nodes with a half-level box within 192 blocks | 100% of 2,441 | | | 98% to 100% by relief class |
| the planner on 12 sites, 30 steps: buildings | 8 to 53 | 7 to 74 | 4 to 59 | 19 to 77 |
| ... reading the box's columns | 5 to 57 ms | 4 to 86 ms | 7 to 58 ms | 7 to 222 ms |
| ... the loop, 30 / 60 steps | 0.9 to 2.8 / 1.8 to 4.5 ms | 0.9 to 2.2 / 1.7 to 3.6 ms | 0.9 to 2.0 / 1.2 to 3.5 ms | 1.1 to 2.0 / 1.8 to 3.9 ms |

Read from it:

1. **Level ground is not scarce at a village's scale**, also high in the ranges: the
   land's slopes are long. Frequency is a dial (§8.2). The rock layers change that most
   (a tenth of boxes fall under a quarter level), which is where hamlets on benches come
   from.
2. **Level 2 can choose the places** (D2).
3. **Rivers are narrow in these squares** (half width at most 2.7 blocks) and there are
   no lakes: the Delta, Confluence and Lake settings were not met in 800 km2 and are
   untested. T12 runs on 64 km squares to find them; if deltas are rarer than one per
   1,000 km2, `Q_TOWN` comes down until towns exist.
4. **Beside a river the planner builds less** (4 to 31 buildings against 40 to 77 on dry
   benches): the carved bank takes the level ground and the bridge agent is the only way
   across. That is right for a narrow valley and too timid for a wide one; the given
   through-road of §6.2, which the prototype lacks, crosses the river first.

### 12.4 What the prototype does badly, so the build does not copy it

- Farms are placed rarely (0 to 10 a village): 24 samples seldom find 12 x 16 level
  blocks beside a road. The build gives farms the contour growth of §6.3 and lets them
  stand up to 24 blocks from a road.
- The economy turns too many plots into works (a third, at the edge): the weights of
  the differentiation are untuned.
- Plots are square to the axes while roads run in 16 directions: along a slanting street
  the fronts step. Kept: it is how a voxel street looks; the road agent already prefers
  the axes and diagonals.
- The wall is a hull with straight sides; the paper runs a search between the hull's
  points so the wall follows the ground (source). The build does that, with the hop's
  search.

---

## 13. Choices filled in

Only what a player would notice. Each is ours, filled in from what the owner decided,
else from the paper, else from the classic voxel game; his word replaces it, and each
value stands in one place.

| Question | What we build | Alternatives | Where the value stands |
|---|---|---|---|
| How far apart are settlements? | The next one 3 to 3.5 km away in temperate land with water, 10 to 12 minutes on foot; far fewer in harsh land | Denser, as the classic voxel game (under 1 km): the mountains feel small. Sparser (10 km): the roads have nothing to join | `built/realm.rs`: `REALM_SPACING`, `REALM_BAR`, `REALM_KEEP` |
| How often is something small in reach? | Within three minutes' walk (900 blocks) of nine places in ten of habitable land: the owner's rule for the sea, on land | Nothing between villages | `built/small.rs`: `SMALL_KEEP` |
| Living or ruined? | Three in four living in temperate land, one in five in cold, high or dry land | All living; half and half everywhere | `built/realm.rs`: `LIVING` |
| How large is a village? | Hamlet about 6 buildings, village about 40, town 50 to 100 with a wall; towns only at deltas and where valleys meet | Towns anywhere flat | `built/plan.rs`: `Rules::{HAMLET, VILLAGE, TOWN}` |
| Do villages have people? | Not yet: the game has no creatures. Lamps, fields and stalls show that one is lived in | Wait with villages until creatures exist | none; `Plot` keeps beds and workplaces |
| What are houses made of? | The rock under the village and the wood round it; roofs by climate (steep in snow, flat in desert, thatch by water) | One style per biome, drawn by hand | `assets/palettes/*.ron` |
| Does a village show which ore is near? | Yes, by the colour of its walls, as a cliff does; one in four on an ore's rock has a short mine along the layer | No mine; a sign that names the ore (too close to the tool he turned down) | `built/kinds/mine.rs`: `MINE_KEEP` |
| Does the ground change under a village? | Floors are levelled by at most 2 blocks; roads lie on the land as it is | Terraces cut deep into slopes | `built/plan.rs`: `MAX_PAD_RELIEF` |
| How steep is a road? | One block up per two along at most; steeper ways are narrow trails with steps | Roads that cut and fill to an even grade | `built/hop.rs`: `ROAD_RISE`, `TRAIL_RISE` |
| Which rivers get a bridge? | Up to 40 blocks wide; wider is a ford with a jetty on each bank | A ferry; no crossing | `built/bridge.rs`: `SPANS` |
| How is emerald earned? | By selling to a village's stall (16 coal, 12 copper, 8 iron or 32 planks for one), and rarely by mining its layer or from a ruin's chest | Only by mining; a smaller coin of nine to an emerald | `assets/trades/*.ron` |
| What does emerald buy? | What a village makes: steel tools at a forge, seeds and saplings in a delta, ore at a mine, a map at a town's hall | Anything at all; nothing but maps | `assets/trades/*.ron` |
| Can a village be sold to without end? | No: a stall holds 8 to 24 emeralds and gains one a day | No limit | `assets/trades/*.ron`: `purse`, `refill` |
| Do broken villages repair themselves? | No. What a player breaks stays broken | Regrowth over days | none (P1 §7.4) |
| Is there a village at the start? | No guarantee; the start is on temperate land, where the nearest is about a quarter of an hour away | One always in sight of the spawn | none |
| New blocks this needs | Gravel path, thatch, wood shingles, rock slabs for roofs, cobble per rock kind, fence, door, window, ladder, lamp, chest, trading stall, tilled soil | Fewer: everything of cobble, plank and log (what step 4 ships with) | `assets/blocks/` |

---

## 14. Open, for the critic

1. **`ground_at` gains a reader** (§4.3). It is the one place every level reads, so the
   road is consistent, and it is the hottest path in the generator. The claim that a
   tile without anything built pays one `Option` test is by construction, not measured.
2. **A plan reads real columns, rivers and all** (up to 222 ms). The alternative, the
   land before the rivers, is 10 times cheaper and puts houses in the cut bank.
3. **The realm reads level 2 only.** A level-2 node's height off a river is not the
   level-3 ground's; the site step absorbs that (100% and 98% found a box), and the
   class steps down where it does not. Not measured: deltas, lakes, the 64 km census.
4. **Pads change `surface` by up to 2 blocks** inside a settlement. Far means and river
   banks are untouched by rule (no plot within the bank's reach), not by test, until T9.
5. **Dependencies not built**: rock kinds (#570), species (#364), the calendar (#367),
   a light block, slabs and stairs, creatures. Each has a fallback named above, and
   steps 1 to 6 and 9 to 10 need none of them.
6. **Roads on coarse voxel levels** are 3 wide against cells of 2, 4 and 8: they pass
   through the existing coarse cover rules, and how a 3-wide line looks at level 3 is
   seen first in step 4's goldens.
