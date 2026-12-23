# Structures and villages

**Status: designed and prototyped on 2026-12-23, then revised after a critic's review and
a check against the other designs of that day (§14, §15). Nothing of it is in the game.**
It is built in the steps of §11.

Every number below carries where it comes from:

- **measured**: the prototype of §12, and after the critique §12.5 (one thread of an Intel i7-8750H laptop, release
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
   leads somewhere, and a road can always be walked.
4. **Old and new.** Living villages where people would live, ruins where they gave up:
   high, cold, dry, or far from everything. A ruin is the same village, stopped early
   and left to the weather.
5. **Nothing pops.** A village is seen from the next ridge as it is seen from its
   square: the same outline at every distance, as trees are (§9.7, §9.16). Its roofs
   shade its floors and carry the snow.
6. **Something to earn.** Villages buy what the player has worked for and pay in
   emerald, a few at a time; emerald buys what cannot be made. Ruins hold a few.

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
| What a surface wears is `Cover` (land, bench, bare), packed in 2 bits of the column's word. `BIOMES.md` replaces it as the answer with `SurfaceId`, 5 bits in a far face, 27 of 32 in use | `crates/world/src/worldgen/mod.rs:135`, `:401`; `BIOMES.md` §7.3, §10; §12.27.2 |
| The generator answers in three shapes that must agree: a tile, a far patch wider than 16 (no rivers, the plane), a lone column; and three single-block functions the physics reads | `mod.rs:1076`, `:1019`, `:1263`, `:3040` to `:3079`; `world.rs:545` |
| A node above the tallest oak over its area's highest surface is sky and is never made | `mod.rs:3008`; `world.rs:762` |
| The delta is a record of the land with `delta_at`; a lake is a pan the climate fills; an oasis is a dry lake with a spring | `LAND.md` §5; `BIOMES.md` §9.1 |
| Light and snow find the top the sky sees from `land_top`: ground, water, leaves | `LIGHT.md` §5.1; `SEASONS.md` §4.4 |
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
(c) Measured: level 2 predicts well enough for a site to be found. Of 2,441 land nodes of level 2 on the default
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
| terrain analysis | **site**: the box, the centre | settlement, level-3 ground, the rivers' lines | 32 B | under 1 ms (est.) |
| blueprint planning, differentiation | **plan**: roads, plots with kind, floor height and build step, wall, farm masks | site, the real columns of its box before any building | 0.25 to 2 kB (measured) | 1 to 4.5 ms, after reading the columns: 27 ms at the median for a village, 67 at most for a town; five times that with the rock on (measured, §12.5) |
| block placement | **chunk pass**: the blocks of the pieces that reach this chunk | plan, position | none kept | 1 to 2 µs a touched chunk for plain houses, written box by box (measured) |

*Reason.* This split is what makes it stream (§6.6). Planning needs the whole box and is
iterative, so it cannot be a chunk's job; but it is small and two-dimensional, so it is
made once, off the frame, long before the player arrives. Placing blocks is large but
local, so it is each chunk's own.

*Rejected.* **Planning inside chunk generation**: up to half a second in a job that has microseconds.
**Planning at 4-block resolution**: no cheaper where it matters (reading the columns
dominates, not the loop) and plots lose their doors. **A fixed set of hand-made villages
pasted on flat ground**: what the paper was written against; it cannot adapt to a valley.

### D4. The loop is bounded, positional and in integers

Fixed number of steps; a fixed number of candidates weighed per agent turn; every search
has a node budget; every random draw is `hash(seed, settlement, step, agent, draw)`;
heights and scores are integers; ties break on the cell index. The loop only adds what
meets its constraints, so stopping after any step leaves a plan that can be built: a
property of this loop, tested (T6), not one taken from the paper.

*Reason.* P1 §8.2 (positional hashing, never a stream), §3 and §4 (integers after one
quantisation). A ruin is then the same loop stopped early (D9, T5).

*Rejected.* **A random stream through the whole loop**: adding one agent would re-roll
every village in every world. **Running until nothing changes**: no bound on time.

### D5. What changes the ground is in the column record; what stands on it is a piece

A road, a field and a levelled floor change **the column**: its surface (`SurfaceId`,
`BIOMES.md`), its height by at most 2, whether a tree may stand. They are the last step
of the one function every reader of the ground goes through, on **every** path of the
generator: the tile, the lone column the physics asks, the single-block functions
(§4.3). A house, a bridge and a well are **pieces**: boxes of blocks laid over the
ground after it, as trees are.

*Reason.* PHASE3 §2: a feature that lives only in the blocks is invisible to the coarse
levels and the far terrain, and one that lives only in one path of the generator is
invisible to the feet. A path that is a surface is drawn at every level by what draws
grass, and costs two of the far face's five free ids and nothing else.

*Rejected.* **Roads as blocks laid by a piece**: gone at level 1, back at level 0.
**New kinds of `Cover`**: the column packs its cover in 2 bits, and `BIOMES.md` already
answers "what lies here" with one id. **Deep terracing**: the owner's land is the point;
a village adapts to it (the paper's stance, source).

### D6. A building is its outline first

A building is at most 8 **solids** (boxes, stepped roofs, things that follow the
ground), each with a role and a rule for its openings. The blocks are the solids, cell
by cell; the far outline is the same solids, drawn by the same rule: a gable steps
course by course in both, a door is a hole in both, a ruin loses whole courses and wall
segments in both (§4.1, §7.5). The same solids give the top that light and snow see
(§4.6).

*Reason.* *"It is the swap that he sees, not the level of detail"* (§9.16). One
description, three readers: blocks, the far drawing, the sky.

*Rejected.* **Solids fitted to the blocks afterwards** (the first draft): a smooth roof
over stepped blocks, a mean height over a ragged ruin; the critic showed each is a swap.
**Hand-made far models per building**: a second source of truth. **Voxel templates
only**: no outline to draw far away.

### D7. Three kinds of structure, one chunk pass

| Kind | Examples | Decided by | Reach |
|---|---|---|---|
| **Small** | cairn, shepherd's hut, shrine, ruined tower, wayside stone | a cell of 256 blocks, from itself alone; its box inside the cell | 32 blocks |
| **Settlement** | hamlet, village, town; living or ruined | the realm (D2), then site and plan (D3) | a box of 96 / 192 / 256 |
| **Way** | road, trail, bridge, pass shelter, cairns | the realm's links, each hop refined on level 3 and then on the real columns | the hop's box |

One pass in chunk generation asks all three through one index (§4.4).

### D8. Materials are roles, filled from the place

A building is written in **roles** (plinth, wall, frame, floor, roof, trim, fence, window,
door, light). A settlement's **palette** fills the roles once, from the rock that
crops out there, the wood that grows there and the climate (§7). The palette is data.

*Rejected.* **A style per biome written by hand**: the biome list is not decided (#365),
and the owner's rock layers already vary within one biome.

### D9. A ruin is a village that stopped

Same realm, same planner, fewer steps, then decay by course and wall segment, the same
in the blocks and the solids (§7.5). A village on a river that dried up is always one.

### D10. The emerald enters by trade, a few at a time

A village pays emeralds for goods that took work, from one small purse, and sells for
emeralds (§8.5). The ore keeps its own rare layer (§12.22.5, #570).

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
pub struct Solid {
    pub min: [i8; 3], pub max: [i8; 3],
    pub form: Form,
    pub role: Role,          // its colour
    pub openings: Openings,  // the rule for doors and windows, and their colour
}
pub enum Form {
    Box,
    /// A stepped roof: one course a block, each a block narrower on both sides.
    /// One solid; the blocks and the far shader both step it by the same rule.
    Gable { along_x: bool, rise_2: u8 },   // rise in half blocks a block: 2 is one in one
    Lean { toward: u8 },                   // stepped the same way, one side
    Flat,                                  // a box with a parapet
    /// So many blocks up from each column's own ground (walls, fences, cairns,
    /// a trail's steps): the one form that reads the ground.
    OnGround { height: u8 },
}
/// Where a solid has holes: a function of the position in the solid, nothing else.
pub enum Openings { None, Door { side: u8 }, Windows { every: u8, at: u8 }, DoorAndWindows { side: u8, every: u8, at: u8 } }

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
/// `ground` is the surface of this cell's own column before the built layer (§4.3).
pub fn piece_cell(piece: &Piece, kinds: &Kinds, at: [i32; 3], ground: i32) -> Cell;
/// Pure. The solids the coarse levels and the far terrain draw.
pub fn piece_solids(piece: &Piece, kinds: &Kinds) -> ArrayVec<Solid, 8>;

/// What a column gets from the built world (D5): the last step of `ground_at`.
pub struct BuiltColumn {
    pub surface: Option<SurfaceId>, // path or field; None keeps what the land wears
    pub height: Option<i32>,        // a levelled plot's floor, or a ramp; within 2 of the land's own
    pub road_centre: bool,          // a road's or trail's centre line runs through this column
    pub no_tree: bool,              // a yard, a path, a field, a floor
}
```

**Roads and fields are surfaces.** `BIOMES.md` makes `SurfaceId` the one answer to what
lies on a column, for a block, a coarse cell, a far quad and a tree (its §7.3). This
design adds **two surfaces and no kind of `Cover`**: `path` (top `cubara:path`) and
`field` (top `cubara:tilled`), rows of the same table, in `assets/surfaces/`. The built
step is the last rule of `surface_at`: where a plan or a hop says path or field, that is
the column's surface. A yard and a square are not surfaces: they wear what the land
wears and only keep trees off (`no_tree`), so a village green is the biome's own grass.

**The count.** A far face has 5 bits for the surface from `BIOMES.md` step 4 on: 32
values, 27 in use (`PHASE3_ARCHITECTURE.md` §12.27.2). These two make **29 of 32**, and
that table is changed in the pull request that adds them. Word 2 of a far top is full,
and this design asks nothing of it. **There is one path and one field for the whole
world**: a path per rock kind would need eleven ids where three are left. A gravel road
is gravel everywhere; the village's colour is in its walls.

The first draft added `Cover::{Road, Yard, Field}`. The critic showed that a column
packs its cover in 2 bits (`crates/world/src/worldgen/mod.rs:401`, `:406`), that
`GroundLayer` had no path, and that there was no path block. All three are settled by
the surface: it is `BIOMES.md`'s to pack, and a surface names its own blocks. What this
design still needs in the column word is **one bit, `road_centre`** (bits 61 to 63 are
free today; the bit is handed out with `BIOMES.md`'s packing of the id).

**A road at a coarse level.** A coarse cell wears the surface of one of its columns,
picked by a hash (`top_pick`, which `BIOMES.md` keeps), so a road 3 wide in cells 8 wide
would be a dotted line. One rule beside `top_pick`: **a cell wears the path if a column
with `road_centre` lies in it**, and never otherwise. A road is then unbroken at every
voxel level and in far quads of 8: 3 blocks wide at level 0 and 2, 4 and 8 at levels 1
to 3. A field goes by the plain pick, being wide.

**The rule that makes a piece chunk-independent.** `piece_cell` may read the piece, the
position, and **the surface of its own column before the built layer**
(`ground_before_built`, §4.3): a pure function of seed and place that the chunk has
already. It may read nothing else, and never another column. What a piece needs beyond
that (its floor's height) is in the plan (`Plot::pad`). The first draft forbade reading
the ground at all; the prototype's own chunk pass reads the column's height for the
plinth and the road, and a town wall, a fence, a cairn and a trail's steps cannot be
written without it. The purity needs only that the ground read is not the ground the
piece itself changes.

**A plinth, always.** Every building's lowest solid is its plinth: from the floor down to
3 blocks under it, cut off at each column's own ground. A floor is within 2 of the land,
and the coarse ground stands at most 2.2 blocks under level 0 on steep ground
(`mod.rs:2475`), so at no level of detail does a building show air under it.

**Order in a cell.** Player edits, then pieces (`Block` and `Air` win, `Keep` passes),
then trees, then the ground. Two pieces never overlap: the planner's plot map forbids it
inside a settlement, and boxes of different owners are kept apart by §4.2.

### 4.2 Who owns which ground

| Owner | Its ground | Kept apart by |
|---|---|---|
| a small structure | a box inside its 256-cell | the cell |
| a settlement | its box: the site's origin and the class's side | settlements are at least 7 level-2 nodes (1,792 blocks) apart in one axis (§5.2); a box is at most 256 wide and lies within 256 of its node |
| a way | columns within 1 block of the hop's line, outside every settlement box | a hop ends at a settlement's centre; inside the box the plan owns it (§6.2) |
| a small structure against the two above | not placed if its box touches a settlement's reach or a way | asked of the index (§4.4), both pure |

A settlement's box crosses chunk, level-3 and level-2 borders freely. Nothing depends on
a border: the realm's rules are local (§5.2), so two regions that both look at a node
near their shared border give it the same answer (T3).

### 4.3 Every path of the generator reads the built world

The generator answers in three shapes and through three single-block functions, and a
column must be the same from each ("the area is a speed and never a result",
`mod.rs:1062`). The first draft wired one.

| Path | Where | Reads the built world |
|---|---|---|
| the tile: a chunk's or a node's job | `over_tile`, `mod.rs:1076` | yes: a `BuiltPatch` made with the tile, as `Rivers` and the canyon patch are |
| the lone column: physics, raycasts, the server's edits | `plane_at`, `lone_rivers`, `mod.rs:1263`, `:1297` | yes: through a scratch of the last few `BuiltCell`s and plans, as `lone_rivers` keeps river lines, so a lone column takes no shared lock |
| the far patch of quads wider than 16 | `lod`, `mod.rs:1019` | **no**, as it reads no rivers (`carved_at`, `mod.rs:1222`). §4.5 says what that means on screen |
| `block_at`, `is_solid_with_trees`, `is_water_with_trees` | `mod.rs:3040`, `:3061`, `:3079` | yes: pieces before trees, on the lone path's ground |

`ground_at` becomes two steps, as `carved_at` is the first of it today:

```rust
/// Rivers, lakes (#575), the canyons' lift: the land as it is with nothing built.
fn ground_before_built(&self, x: i32, z: i32) -> Ground;
/// `ground_before_built`, then the built step, last of all.
fn ground_at(&self, x: i32, z: i32) -> Ground;
```

**The plan reads the land before any building.** `column()` gives the ground a building
changed, so a plan that read it would read its own result. The site, a hop, the plan and
`Form::OnGround` read `ground_before_built`, through a reader of its own,
`column_before_built(x, z)`, which no built step can reach; the architecture check
forbids `built/` to call `column()` or `ground_at`. `the_plan_reads_no_building` makes a
plan, forces every column of its box through the built step, and makes it again: equal.

**At a cave mouth or a pit.** The column record shows a pit as `top < surface` (the
floor the sky sees under an open pit). On such a column and the two round it the plan
puts **no plot, no pad, no road, no walk and no field**: a village leaves a hole in the
ground alone, with a low wall round it (`OnGround`) where a road passes within 4. A
mouth in a steep face does not show in the record, and needs no rule: plots stand on
relief of at most 2 and a plinth goes 3 down, so no building reaches such a face; a hop
that walks past one is a path on the ground before the mouth. Without the
split the plan would read the ground that is made from the plan. The built step comes
after the canyons' lift and after #575's lakes step; #575 and #577 both rewrite
`ground_at`, `carved_at`, `lod` and `surface_bound`, so step 4 lands after them.

**A plan is never missing where a player can touch the world.** The physics asks lone
columns on the tick thread (`sim/src/lib.rs:239`, `:306` through `World::is_solid_at`,
`world.rs:545`), and "nothing on the thread that draws or ticks makes a region"
(`maps.rs:603`). A plan costs up to hundreds of milliseconds (§6.6). So:

1. Plans, sites, hops and realms are kept as map regions are (`map/cache.rs`): the least
   recently used is dropped, **never one somebody holds an `Arc` of**.
2. Every resident level-0 chunk that a settlement's box or a hop's box touches holds its
   plan or hop. The server holds the plans and hops whose box comes within the physics'
   reach of any player (the player's box grown by the sweep of one tick, rounded up to
   chunks, plus one chunk).
3. A tick therefore finds the plan made. If it does not, it makes it there (pure, slow)
   and adds one to `built_made_on_tick`. `walking_makes_no_plan_on_the_tick` and `--bench
   walk` assert that counter is 0.

### 4.4 The index: what a chunk asks

```rust
/// For one cell of 1,024 x 1,024 blocks: what is built in it. An accelerator (§3).
pub struct BuiltCell {
    pub settlements: ArrayVec<SettlementId, 4>, // whose reach (node +- 384) touches the cell
    pub hops: Vec<HopId>,                       // whose box touches the cell
    pub chunks: [u64; 64],                      // one bit a chunk column: anything built here
    pub top: [u8; 64 * 64 / 16],                // per 4 x 4 chunk columns: the tallest piece over its ground, blocks
}
```

**Which realms a cell is made from.** A link belongs to the region of its lower end, and
its path may run 16 nodes from that end and 4 more for the search's box (§5.3), into a
second and across a corner into a third region. So **a `BuiltCell` reads the realm of
every level-2 region within 20 nodes of the cell**: one to four realms. From its own
region's alone a road would stop at the border (T3 has the link across a border and
across a corner).

A chunk is 16 wide and 1,024 is a multiple of 16, so a chunk lies in one cell. The pass:

1. `chunks` bit clear: done.
2. Else the terrain is filled first, as today, and **then each piece on the chunk's list
   writes over its own box's overlap with the chunk**, then the edits. Not a closure a
   cell: `Chunk::from_fn` asks all 4,096 cells, and asked that way plain houses cost 20
   to 23 µs a chunk at the median and up to 107 (the critic's measurement), against 0.8
   to 1.7 µs written box by box (§12.2). It needs an entry into `cubara-voxel` that
   `Chunk::from_fn` is not: `Chunk::write_box(min, max, impl FnMut([usize; 3]) ->
   Option<BlockId>)`, added in step 2 (`ChunkStorage::from_ids` stays private,
   `mod.rs:3101`).
3. The built step of `ground_at` reads the `BuiltPatch` where the tile has one.

**The sky bound.** A node is skipped as certain sky above `highest_generated_over(surface
bound)`: the surface plus the tallest oak, 12 blocks (`mod.rs:3008`; `land_under`,
`is_sky_under`, `world.rs:762` to `:796`). A tower of 24 or a hall's tower of 36 would be
cut off at a chunk border, and never made. `highest_generated_over` takes the built
height in: over a node's columns it adds the largest `BuiltCell::top` there, and 2 for
pads (`top` is 0 for nearly every node, so the bound does not move where nothing is
built; a constant 40 everywhere would cost node jobs over the whole world). Where a
realm or plan the node may need is not made, the node is **not known sky** (the existing
meaning of `None`, `world.rs:745`), so nothing is decided before it is known.
`known_land` gives the far terrain the same top. `the_node_over_a_tower_is_not_sky` is
red with the bound as it is. Nothing in this design writes below the surface (the mine
is out, §15).

**Waiting, as a state machine.** What must be made before a job of an area starts, in
order, each on the workers that make map regions and never on the thread that draws or
ticks:

| Stage | Made by | Needs |
|---|---|---|
| 0 | the map regions of the area (as today) | `Maps::prepare`, `maps.rs:606` |
| 1 | the realms of the level-2 regions within 20 nodes of the area | each: level 2 widened by 30 nodes, so up to the eight regions round its own |
| 2 | the sites of the settlements whose reach touches the area; the hops whose box does | level 3 round each (stage 0 of that ground) |
| 3 | the plans of those settlements whose box touches the area | the real columns of the box before the built layer |

`built_known(area) -> Option<..>` stands beside `surface_bound_known` and is `None` while
any stage is missing; `prepare_node` and `far::prepare` (`world.rs:481`) ask for the
stages in this order. A job whose area is not known is not started: its coarser parent
stays drawn (§12.3, item 6). A far patch that should carry solids is not handed over
until its plans are made, so a village never appears on a patch that is already drawn.
Timing may change **when** something is drawn and never **what**:
`a_slow_plan_changes_no_block` delays a plan by a second and compares every chunk of the
box with the undelayed one.

Stage 1 is paid by **every** chunk in the world, since a small structure is refused
where it touches a way and so must know the ways: once per 16 km, the realm (§5.5) and
up to eight more level-2 regions (4.4 ms each on the M3, §12.13; all of them made anyway
for any view wider than 16 km). The first draft's "a cell without a settlement never
waits" and "one load and one test" were wrong about a cold start: they hold once stage 1
is made.

### 4.5 Drawn far away: three distances, each tested

| What | Drawn | How it ends |
|---|---|---|
| paths and fields | wherever the column record is read, through the surface's 5 bits: level 0, voxel levels 1 to 3, far quads of 8 (the centre-line rule) and of 16 | In quads of 16 a path goes by the **plain pick**: a road 3 wide is picked in about one quad in five along its line, so it thins to a dither. Quads of 32 and wider take the surface most of their columns have (`BIOMES.md` §10) and read the plane (§4.3): no path, and a field only where it fills the quad. T10 has the line between quads of 16 and 32 across a road |
| pieces | their solids, one instanced draw, while 3.5 pixels tall (`FULL_PX`, the trees' fade, §9.16), shrinking to nothing at 3 | as a tree does |
| beyond | **nothing.** No tint | |

The first draft tinted a far quad by its built share. A share needs the plan; the far
terrain reaches 262 km; at one settlement per 10 km2 a patch 16 km wide would need 25
plans to tint a village that is 1% of a quad of 512. Dropped. If a town should show at
10 km, it is tinted from its site alone (class and box, a few bytes): §15.

How far (estimated from §12.7's pixel, 0.00107 of the distance at 1080 rows): a house 8
blocks tall is drawn to about 2.1 km, a hall of 14 to 3.7 km, a tower of 24 to 6.4 km. A
far patch carries the solids of the settlements whose box meets it. **The plan is asked
for as a job of its own when the site first comes within that distance plus 512
blocks**, by the list that orders map regions (`wanted`), so the patch's job finds it
made and is never the one that starts it.

A solid is drawn by the far trees' machinery (`cubara_world::far_trees`,
`cubara_render::far_trees`), widened from "oak boxes" to "solids": one instanced draw,
no second path (`ARCHITECTURE.md` rule 5). The shader steps a `Gable` course by course
and cuts `Openings` by the same integer rule `piece_cell` uses, in the opening's colour.
A solid at a coarse voxel level stands where its piece stands (on `Plot::pad`), on its
plinth.

**D6's claim, restated.** The outline far away equals the outline near by because one
rule draws both, not "by construction": the first draft's prism was not the stepped
roof, a wall had no door, and a ruin's blocks decayed one by one while its solid was cut
at a mean. T10 moves to **the pieces' own step (step 2)**, on the hut and the ruined tower, because it decides
the `Solid` type everything after is built on.

### 4.6 A roof is cover: light and snow

`LIGHT.md` finds the top the sky sees in a column from `land_top`: the ground, the
water's top and the leaves above it (its §5.1). With that alone the sun would shine
through a roof and `SEASONS.md`'s snow (its §4.4: on roofs, not on a floor inside a
house) would lie on the floor. So a building tells its top:

```rust
/// The highest block a piece puts in this column, if any does. Pure; from the solids alone.
pub fn built_top(&self, x: i32, z: i32) -> Option<i32>;
```

- **`land_top` takes the highest of its three and `built_top`.** It is the one function
  both designs read, so light and snow agree: the roof is lit and turns white, the floor
  under it is shaded and stays bare, and light comes in through door and windows from
  the side by `LIGHT.md`'s own rule, since `Openings` are air.
- **It is exact, and cheap.** For a column it walks the pieces on its chunk's list (§4.4)
  whose box holds the column and takes the top of their solids there: a `Gable`'s course
  at that column, a ruin's surviving course or segment by §7.5's table. A column outside
  every box, which is nearly all, pays the chunk's one bit. Because decay is by course
  and segment and never by block, the top needs no cell to be made. A roofless ruin's top
  is its wall's on the wall and the floor inside, so snow lies in a ruin's rooms.
- **Detail levels 1 to 3.** There a building is drawn as its solids, as a tree is drawn
  as a model (§9.7), and `LIGHT.md` treats a tree the same way: the model carries its
  own shade and the coarse light takes the canopy into the cell's top. A building is
  handled as that tree is: `coarse_sky`'s top `T` of a cell is the highest of the ground
  and `built_top` over the cell's picked column and the columns with a solid in it, and
  the solid's own faces are lit as a tree model's are. Snow at those levels and in the
  far terrain is on the solid: a `Gable`, `Lean` or `Flat` top face turns white by
  `SEASONS.md`'s rule for its place and height, in the shader that draws it.
- **Edits.** A player who takes a roof away has made an edit; `LIGHT.md`'s rule (the
  highest edit that is not clear, then down while clear) then finds the floor, since
  `built_top` only ever starts the walk too high, never too low.

Tests: `the_floor_of_a_house_is_shaded_and_bare`, `a_roof_turns_white_and_a_ruins_floor_too`,
`built_top_is_the_highest_piece_block` (against the chunk's own blocks, every column of
200 buildings, living and ruined), each at levels 0 to 3 (T21).

### 4.7 Edits, block entities, versions

- Breaking or placing a block in a village is an edit like any other: the chunk is saved
  whole (P1 §7.4). A village does not grow back.
- A generated chest or trading stall is a block. Its contents are a pure function of
  `(seed, owner, slot)` and become a block entity in the chunk's side table when a
  player first opens it; from then on it is saved (P1 §3.6).
- Turning structures on changes generated blocks: one `WORLDGEN_VERSION` step, in step
  10, with every changed golden listed.
- Until then the switch is a developer's flag. It is never written to a save, a world
  made with it says so in its header, and a build without it refuses that world: a
  loaded chunk is diffed against what is generated now (`unedited_chunk`,
  `world.rs:815`), so a world saved at step 4 and opened at step 8 would otherwise turn
  every changed house block into an edit.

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
    pub class_at_most: Class,           // Hamlet, Village, Town: the most it may become
    pub setting: Setting,               // Delta, Confluence, Coast, Valley, DryValley, Oasis, Bench
    pub state: State,                   // Living, Ruin { age: u8 }
    pub key: u64,                       // hash(seed, node): its id and its draws
}
pub struct Link { pub a: [i64; 2], pub b: [i64; 2], pub hops: Vec<[i64; 2]>, pub trail: bool }
```

**The realm says what a place may become; the site says what it is** (§6.1). The class
that is built is a field of the site (level 3, under a millisecond), which may step it
down. Whoever shows a settlement, far away, on a map item or in `examples/realm_map`,
reads the site, never the realm alone: or a map would show a town where a hut stands.

**All distances in the realm are in node indices, in integers.** Level-2 nodes are
jittered and have `f64` places (`map/node.rs:45`); none of them enters a decision. "Within
6 nodes" is Chebyshev distance of indices. Two settlements are "16 nodes apart" when
`dx * dx + dz * dz <= 256` of their indices. An edge between neighbours is 256 long, or
362 on a diagonal.

### 5.2 Choosing the nodes (pure, local, integers)

For a level-2 node `v` on land, from itself and its eight neighbours:

1. **Relief** `r`: the largest height step to a neighbour, in blocks.
2. **Water**: a river runs through it (`wet`), or ran and dried up (`dried`,
   `wet_state::DRY`, `map/node.rs:115`); `sea`: how many of the eight neighbours are sea;
   `arms`: how many wet neighbours run into it.
3. **Climate** at its height (§12.16): annual mean `t`, humidity `h`.
4. **Setting**, first match:

   | Setting | Rule | Class at most | Bonus |
   |---|---|---|---|
   | Delta | `Maps::delta_at(node) >= 500` (`LAND.md` §5: the one delta there is), and `wet` | Town | 16 |
   | Confluence | `arms >= 2`, `r <= 24`, and the river drains at least `TOWN_DRAINS` (100 km2: `area >= 97,657` cells of 32 x 32) | Town | 16 |
   | Oasis | within 2 nodes of an oasis of `BIOMES.md` §9.1 (a dry lake with a spring; asked of its record) | Hamlet | 8 |
   | Coast | `1 <= sea <= 5` (a bay, not a cape), `r <= 48` | Village | 8 |
   | Valley | `wet`, `r <= 64` | Village | 8 |
   | DryValley | `dried`, `r <= 64` | Village, **always a ruin** | 8 |
   | Bench | none of the above, `r <= 96` | Hamlet | 0 |

   - A node whose box of a canyon (§12.21.3: one lookup of its 64 km cell) holds it has
     no setting. Level 2 does not hold the canyon's lift, so the realm would score the
     plain that is not there (§15 has the full rule).
   - A node with `h < 250` and no water (`wet`, `sea`, `dried`, or an oasis) has no
     setting: *"het mag best wel 10 kms zijn zonder goed water"* (§12.22.1). A village
     on a river through the desert is a Valley whose palette has `wet < 250` (§7.1).
     The first draft's own Oasis rule, which Valley always matched first, is gone.
   - **No second delta, lake or oasis.** The delta is `LAND.md`'s `delta_at`, the oasis
     is `BIOMES.md`'s, and a lake is `LAND.md`'s pan with water in it: `sea` counts a
     neighbour node inside a lake (`wet > 0`) as it counts the sea, so a lake shore is a
     Coast with no rule of its own. A node inside a pan, wet or dry, has no setting: a
     dry pan is a lake bed. Until those designs are in the maps, there is no Delta, no
     Oasis and no lake shore, and nothing here stands in for them. (The run below used
     a stand-in for the delta, `wet`, `sea > 0`, `r <= 12`, to count; the rule is
     `delta_at`.)
   - The first draft's Pass setting is not a settlement at all (§5.4).
5. **Score** `s = 32 * W + (128 - r) / 4 + bonus`, with `W = 1` if `wet` or `sea > 0`,
   else 0. **Priority** is `(s, hash(seed, node))`.
6. **Two competitions.**
   - A node **competes on water** if its setting is not Bench and `hash(seed, node, 1) %
     256 < KEEP_WATER`. It **holds a settlement** if it competes and no node within 6
     that competes on water has a higher priority.
   - A node **competes on the bench** if its setting is Bench and `hash(seed, node, 1) %
     256 < KEEP_BENCH`. It holds a settlement if it competes, no node within 6 that
     competes on the bench has a higher priority, and **no settlement of the water
     competition lies within 6**.

   The first draft applied the keep after the maximum: a maximum that failed its hash
   left its whole 13 x 13 neighbourhood empty, so the dial could only take villages
   away, and no Bench node ever won against water 6 nodes off (0 of 44, the critic's
   run). Now a node that fails its keep does not compete and its runner-up takes the
   place, and benches have their own contest.
7. **Living or ruin**: a DryValley is a ruin. Else `hash(seed, node, 2) % 256 <
   LIVING[zone]`, where the zone is temperate (`8 <= t <= 20` and `h >= 350`, the spawn's
   own rule, §12.16 item 7), harsh (`t < 2`, or `h < 250`, or above the tree line) or
   between. A ruin's age is a third hash.

Both contests are local maxima, so they read a fixed neighbourhood and have no order.
The realm of a region is computed on a view of level 2 widened by **30 nodes** (16 for a
link's other end and its third settlements, 12 for a bench's contest and the water
contest it yields to, 2 for the node rules), inside the eight regions round it.

**Run as written** (§12.5; `proto/src/bin/check.rs` with `FIXED=1`; 256 x 256 nodes
round the start on three seeds; without the canyon, oasis and dryness rules, whose
inputs are not in the maps yet):

| Seed | Land | Settlements | Land per settlement | Nearest other, p10 / p50 / p90 (blocks) | On a bench | Town settings | With no link |
|---|---|---|---|---|---|---|---|
| 0x5d6eed052bd55fee | 3,196 km2 | 330 | 9.7 km2 | 1,810 / 2,290 / 2,896 | 94 (28%) | 23 | 0 |
| 1000 | 2,825 km2 | 266 | 10.6 km2 | 1,810 / 2,318 / 3,083 | 116 (44%) | 17 | 0 |
| 3000 | 4,295 km2 | 398 | 10.8 km2 | 1,864 / 2,290 / 2,919 | 209 (53%) | 23 | 2 |

All measured, on squares of 65 km. The first draft's rule, run as it was written by the
critic, gave at the very most 9 and 24 settlements on its two 16 km squares, none on a
bench, and a keep that could only take villages away. The full table is in §12.5.

`KEEP_WATER = 192`, `KEEP_BENCH = 48` are the values the rest of this document uses.

### 5.3 Links

Two settlements `A`, `B` are linked if they are at most 16 nodes apart (§5.1's meaning),
no third settlement `C` is nearer to both than they are to each other (the relative
neighbourhood rule: local, symmetric, sparse), and a path exists within budget.

The path is a cheapest-path search over level-2 nodes inside the box of `A` and `B`
grown by 4 nodes (at most 25 x 25 nodes, so at most 625 expansions). An edge of length
`len` (256 or 362) that rises `rise` blocks costs `len + 64 * rise * rise / len`, in integers (the draft's `len * (1 + (8 * rise /
len)^2)`); a sea node is closed, and so is a node in a canyon's
box; crossing a wet river adds a bridge's price by its width. A road therefore runs
along valleys and crosses a ridge at its lowest saddle, which is how passes get their
roads without anyone looking for passes. A path steeper than one in two somewhere is a
**trail** (narrow, with steps). The owner wants a way up that can be found or made with
a few blocks (§12.22.3): a trail is that way, marked.

A link is its list of nodes. Two links that run through the same pair of nodes share
that **hop**: a hop is keyed by its two nodes, so there is one road.

### 5.4 Refining a hop (level 3, then the real columns)

```rust
/// Pure value of (seed, the hop's two nodes).
pub struct Hop {
    pub line: Vec<[i32; 2]>,           // every column of its centre line, steps of at most 1
    pub ramps: Vec<([i32; 2], i8)>,    // columns it raises or lowers, by at most 2
    pub bridges: ArrayVec<Bridge, 4>,
    pub shelter: Option<[i32; 2]>,     // the pass shelter, if this hop is the link's highest
    pub trail: bool,
}
```

Each node has one **waypoint**: a settlement's centre (§6.1), else the gentlest dry
point within 64 blocks of the node on an 8-block lattice of the plane. Three passes:

1. **The guide**, on an 8-block lattice of the level-3 plane, inside the waypoints' box
   grown by 96 blocks (at most 3,100 cells): a cheapest path, rise at most 4 per step
   for a road, 8 for a trail. The rivers' own lines (`Hydro::near_area`, no carving) are
   walls it may cross only square to them, where the channel is narrowest in the box;
   each crossing becomes a **bridge** by span (a plank up to 6 blocks, one stone arch up
   to 16, arches on piers up to 40; wider is a ford with a jetty on each bank).
2. **The walk**, on the real columns before the built layer, in a corridor 8 blocks
   either side of the guide: a cheapest path a block at a time **with steps of at most
   1**, the game's own step rule (no step-up, `sim/src/physics.rs:282`). The guide
   alone would not do: four blocks in eight can be one wall of four, and the plane is
   not the carved ground at a river's bank, where every hop with a bridge goes.
3. **The ramps.** Where the corridor has no such walk, the hop is a trail and the
   missing steps are **built**: a ramp of the path block that fills or cuts at most 2
   blocks a column (the pad's own allowance, through `BuiltColumn::height`). This is
   the one place where a road does not lie on the land as it is. Where 2 blocks are not
   enough the link has no hop there and is dropped: a way that cannot be walked is not
   drawn.

Consecutive hops meet at the waypoint, which belongs to the node, not the hop.

**The pass shelter is a piece of the way, not a settlement.** The hop that holds a
link's highest point, 40 blocks over both ends of the link, carries a shelter (a hut and
a cairn) beside its line there. It takes no part in the contests or in the links, so it
cannot remove the link that made it (the first draft's Pass hamlet could).

### 5.5 What it holds, and what it costs

A realm of a level-2 region: 4,096 node rules, two local maxima, and (from the run
above) 20 to 30 settlements and about as many links, each a search of at most 625
expansions: **estimated 3 to 8 ms and under 8 kB**, on a background worker. The node
rules alone, measured with the regions they read: not measured apart: 1.6 to 2.3 s for 12,544 to 92,416 nodes with every map region they read made in it, so the regions are nearly all of it. A realm reads its
own level-2 region and, for the 30-node margin, up to eight more (4.4 ms each on the M3,
§12.13); a view wider than 16 km has them already. A hop: one search of at most 3,100
cells, a river query of its box, and the real columns of a corridor of 17 by up to 450
blocks (7,650 columns; at the 16 to 20 ms a 192 box of 36,864 columns costs, estimated 3
to 5 ms, more beside a river): **estimated 5 to 10 ms**, about 1 kB.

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

```rust
/// Pure value of (seed, settlement): where it stands and what it is.
pub struct Site {
    pub box_min: [i32; 2],
    pub centre: [i32; 2],
    pub class: Class,          // what is built: at most the realm's `class_at_most`
    pub by_water: bool,        // the box holds the water its setting was chosen for
}
```

`site(settlement)` reads the level-3 ground (`Maps::tile`, a 4-block lattice) and the
rivers' own lines (`Hydro::near_area`, no carving) within 256 blocks of the node.

1. Every box of the class's side on the lattice has a **level share**: its cells that
   are dry and rise at most 1 in 4.
2. **A water setting must keep its water.** For Delta, Confluence, Coast, Valley and
   DryValley, only boxes count in which water (a river's line widened by its half-width,
   or the sea) covers **3% to 40% of the box and at least 1% of its middle half (`SITE_WATER_MID`)**. Among
   those, the highest level share wins, ties by position. The first draft took the
   highest level share alone, which is the box with no river in it: measured, the
   middle half of the box held no water at all in 14 of 25 sites of a water setting,
   and in 1 of 25 with this rule (§12.5).
3. If no box holds the water, the best box without it stands and `by_water` is false;
   if the best level share is under a third, the class steps down (a village becomes a
   hamlet, a hamlet a single hut). A link never ends at nothing.
4. The **centre** is the flattest 17 x 17 window nearest the box's middle; with
   `by_water`, nearest the bank instead: at least 10 and at most 40 blocks from the
   water.

The site reads no carving and no caves, so a link can be refined without the plan. The
plane and the real land agree closely enough for this (the critic's measurement: level
share 0.71 on the plane against 0.63 real at worst, surfaces within 6 blocks).

### 6.2 What the planner reads

| Map | From | Use |
|---|---|---|
| height, 1 block | the real columns of the box **before any building** (`column_before_built`, §4.3), never `column()` | everything |
| water | `column.water_top` | no plot, no road but a bridge |
| pit | `column.top < column.surface`, and the two columns round it | no plot, pad, road, walk or field (§4.3; T8) |
| slope | largest step to the four neighbours | roads, plots |
| distance to water | a breadth-first field from the water cells | `by_water`: where the first road and the hall stand |
| the given roads | the hops that end at the centre, cut to the box | the first roads |

The paper kicks the growth off with a small piece of road on the flattest spot
(source). Here the roads from the neighbours are that piece: a village grows along the
road through it, and a valley's road crosses its river, so the bridge is in the village.
A settlement with no link gets the paper's piece.

### 6.3 The agents and the schedule

One step runs, in this order (prototype: `proto/src/lib.rs`, `Planner::run`):

| Agent (paper's name) | Turn | Constraint | Weighs | Takes the best by |
|---|---|---|---|---|
| road, one per open end | every step | in the box, not water, plot or wall; 1 block a step, 1 in 2 overall | 5 headings of 16, length 7 to 12 | level free ground ahead, less climb, less turn |
| bridge | when an end meets water | water at most 20 wide, far bank within 2 blocks of height | straight on | first that fits |
| road split | every 2nd step | 14 blocks from a junction; at most `max_ends` open ends | 8 places on the roads | first that fits |
| road connect | every 3rd step | two road points 16 to 56 apart whose way along the roads is 2.5 times the direct way | 4 pairs; a search of 6,000 and one of 4,000 nodes | first that pays |
| civil plot, 3 agents | every step | beside a road, set back 3 to 4, relief at most 2, a 1-block gap all round; **a door walk** (below) | 24 places, 4 sizes (6x8 to 9x11) | near the centre, less relief |
| cottage row, 2 agents | from step 4 | as a civil plot, 5x6 to 6x7, sharing a side wall with a neighbour | 24 | beside an older plot |
| well | step 1 | relief at most 1 | 24 | nearest the centre |
| farm, 3 agents | from step 6 | outside the wall, within 24 of a road, a seed of 6x6 at relief 1, **grown along its contour** (§7.4) | 24 seeds | far from the centre, most area grown |
| hall (the paper's "critically important") | step 10 | relief at most 3, a door walk; **may clear plots** | 64 places within 30 of the centre | fewest plots lost, nearest |
| tower | steps 14, 26, 38 | at most 3 | 24 | high ground, far from its own kind |
| small things, 4 agents | from step 3 | relief at most 1, on a yard or beside a road | 24, 3 sizes | near the centre |
| wall | once, towns only, step 40 | | | the hull of all plots but farms, pushed out 7, each side a search over the ground between its ends (source: the paper does the same); **a tower at every corner and a gate where a road crosses** |
| differentiation | after the last step | a home while under 3 idle workers; works need 2; a shop needs 1 worker, 2 goods, 1 coin | every civil plot | shops near homes and shops and away from works; works near works and the edge |

**The door walk.** A building is placed only if a walk exists from the cell outside its
door to a road: at most 12 cells, each step at most 1 block, over free ground only (no
water, plot or wall). The agent tries the side facing the road first, then the other
three, and the walk is laid as yard cells that no later plot may take. The
first prototype derived the door's side from the heading of the road stretch the plot
was sampled from; with slanting roads, with the connect agent's stretches (stored with
heading 0) and with the hall (a fixed side), **a third of all doors had no road in
front of them** (the critic's measurement: 96 of 294 and 173 of 487). With the walk:
6 of 1,492 on the same sites (§12.5), all of a kind the prototype lets stand and the
build does not (a building without a walk is not placed; T6 demands 0).

To add later, each one agent and one piece generator, which is the paper's own point
(source, its future work): a mill (a river column beside the plot), a jetty and boats
(a plot on water at a coast), a lighthouse.

**What is the paper's and what is not** (source). Its variety comes from many building
generators, a large library of small structures, farms that follow the terrain, and a
wall with towers one can walk; its sample settlements are generated at 300 x 300
blocks. Here: the generators of §7.2 are built from cells of solids so that a village
of 40 shows at least 12 outlines (T15b); six agents place small things and cottages
between the larger plots; farms grow along contours **in step 8, not later**; the wall
has towers, gates and a walk. Not taken over: its chronicle of how the settlement grew
(§13 lists it as a choice), and its largest size (a town here is 256 across, for the
budget of §9).

### 6.4 Sizes

| Class | Steps | Box | Wall | Buildings |
|---|---|---|---|---|
| Hamlet | 12 | 96 | no | about 6 (measured on synthetic land) |
| Village | 30 | 192 | no | 10 to 79, medians 41, 52 and 58 on 35 real sites (measured, §12.5) |
| Town | 60 | 256 | step 40 | not measured on a 256 box of real land; about 34 on synthetic land at 256 (§12.2) |

A ruin runs `steps * (255 - age) / 255`, at least 6: an old ruin is also a small one.

### 6.5 The plan

```rust
pub struct Plan {
    pub box_min: [i32; 2], pub side: u16,
    pub roads: Vec<Road>,      // points; the step each was laid
    pub plots: Vec<Plot>,      // x0, z0, w, d, pad, kind, facing, born: 10 bytes
    pub walks: Vec<Walk>,      // each door's walk to its road
    pub wall: Vec<[i16; 2]>,
    pub farms: Vec<FarmMask>,
    // made with it, for the chunk pass:
    pub ground: Bitmap2,       // path, field, yard, centre line: 3 bits a column
    pub per_chunk: ChunkLists, // which pieces touch which chunk
    pub top: u8,               // the tallest piece over its ground: the sky bound (§4.4)
}
```

`Plot::pad` is the floor's height: `(lowest + highest + 1) / 2` of the land's surface in
the plot, so within 1 of every column where the relief is at most 2, and at most 2 where
the hall allows 3. It is in the plan, so every chunk of a building has the same floor.

### 6.6 What makes it stream

The paper reports 33.0 to 134.3 s for one settlement, by build area and steps (source,
its table of total runtimes, measured there against the running game on other
hardware). Why it takes that long there was not examined here, and the two are not
compared: this loop does a part of that work. What was measured here is the part this
design needs:

| | Measured (§12) |
|---|---|
| the feature maps of a 128 / 256 box | 0.15 / 0.58 ms |
| the loop, 30 / 60 steps, 128 box | 0.84 / 1.53 ms (median of 40), 2.4 ms at most |
| the loop, 30 / 60 steps, 256 box | 1.14 / 2.58 ms, 3.4 ms at most |
| the loop on 36 real sites, 30 / 60 steps, 192 box | 0.9 to 2.8 / 1.2 to 4.5 ms |
| reading the real columns of a 192 box (36,864) | median 27 ms, 58 at most; with the rock on median 132 ms, 242 at most |
| reading the real columns of a 256 box (65,536) | median 45 ms, 62 at most; with the rock on median 222 ms, 423 at most |
| a plan | 244 to 1,966 bytes |
| the blocks of one touched chunk, written box by box (plain houses and roads) | 0.8 to 1.7 µs median |

So one settlement is **at most about half a second of one background thread** for a
town with the rock on and a quarter for a village, nearly all of it reading the land,
and then microseconds per chunk. Five things make it stream:

1. **The plan is asked for early and far away**, as a job of its own, when the site
   comes within the distance its tallest solid is drawn at plus 512 blocks (§4.5). At 5
   blocks a second (repository) a player covers 2.5 blocks in the half second; at the
   free-fly speed of 24, 12.
2. **A frame and a tick never wait.** Plans are made by the workers that make map
   regions (`threads.rs`), nearest first, behind what they need (§4.4's stages). A
   chunk inside a box whose plan is not made is not started, by the existing rule
   (§12.3, item 6). A plan that somebody holds is never dropped (§4.3).
3. **Block placement is per chunk and independent** (D1, §4.1).
4. **Bounded.** The largest loop measured is 4.5 ms; the budget is 20 ms and a test
   counts the weighed candidates, not the time (§10, T7).
5. **Valid after every step.** The loop only ever adds things that meet their
   constraints, so stopping after any step leaves a plan that can be built (by
   construction; T6 runs on plans stopped at every step). The size of a settlement is
   its number of steps.

Kept: every plan that is held, and the 64 most recently used besides, each about 40 kB
with its bitmap (estimated: 2.5 MB).

### 6.7 What a plan keeps for later

`born` (the step) is the building's age: older plots are nearer the centre, which here
orders decay and, later, style. A home has `2 + (w * d) / 24` beds. A settlement's name
is a pure function of its key (§11, step 12).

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
    pub reeds: bool,           // `delta_at` over 500, or a river with relief under 12
}
```

| Role | Rule |
|---|---|
| plinth, and the fill under a floor | the commonest rock, as cobble of that rock |
| wall | wooded share over a third and wood: planks on a frame of logs; else the commonest rock; in a town, the hall and the wall are always rock |
| trim, the hall's quoins | the second rock: two colours where two layers meet |
| frame, floor, door, fence | the local wood; with none, rock and no fence but a low wall |
| roof | by climate, first match: `wet < 250`: flat, of the wall's material, with a parapet. `snow`: steep (rise 3 in 2), wood shingles, else slabs of a rock marked `splits`. `reeds`: thatch, rise 1 in 1. Otherwise: rise 1 in 1 shingles in wooded land, else rock slabs |
| light | a lamp (the light engine's block, when it exists; until then none) |

The path is not a role: it is the world's one path surface (§4.1); a surface per rock
would use up the far face's ids.

So a village under a red layer is red, and the player who has learnt that red rock
holds iron reads it from the next ridge. This shows nothing a cliff would not show, and
it is the owner's own rule doing it (*"de kleur matcht aan de ore"*, §12.22.5); no tool
points at ore.

Until #570 gives rock kinds and #364 species, `rock` is `cubara:stone` and `wood` is oak
everywhere: the palette table has one row, and villages are cobble and oak.

### 7.2 Building kinds

Each is a generator: `(plot, kind, palette, key) -> solids`, then cells from the solids
by the one rule of §4.1. **A building is put together from cells of solids on a grid of
its plot**, not drawn as one box: a body of one or two floors, then by the plot's key a
wing (an L or a T), a lean-to, a porch, a chimney, a dormer, a jettied upper floor, the
ridge along or across. That is what gives a village of 40 at least 12 different
outlines (T15b) within 8 solids a building, and it is the far outline too.

| Kind | Solids | Inside |
|---|---|---|
| cottage (plot up to 7x9), cottage row | a body 4 high, a gable; half of them a lean-to or a porch | one room, beds, a table |
| house (9x11) | a body of two floors, a gable; a wing in one of three, a dormer or a jetty in one of three | stairs, two rooms |
| shop | a house with an open front under the eave | a counter, the trading stall (§8.5) |
| works | a body, a gable, a chimney | by hash: forge (a furnace), carpenter, weaver |
| barn (farms) | a long body, a steep gable | open |
| hall | a nave, a tower two to three times its height at one end, a lean-to aisle | benches; a chest only in a ruin |
| tower | a body 9 to 24 high, a flat top with a parapet | a ladder |
| wall | `OnGround` 5 high and 2 thick with a walk on top, a tower at each corner, a gate at each road | stairs up at each tower |
| well, stall, cart, bench, shrine, lamp post, woodpile, trough, hayrick, market cross, signpost, kiln | a template (`assets/templates/*.ron`, at most 16^3, written in roles) | |

A door is on the side `Plot::facing` names, at the floor, and its walk (§6.3) starts
there; if the walk's first cell is a block lower, a step of the plinth's material stands
before the door.

### 7.3 The mine: not in this design

The first draft had a mine adit along an ore's layer. It needs volume queries under the
ground (the far ground's `known_land`), a piece that follows a tilted layer, and #570,
and it is the one thing that would write below the surface. It gets a design of its own
after #570 (§15).

### 7.4 Fields

A farm is the `field` surface: the world's one tilled block, in rows along the contour. It is
**grown at plan time**: from a level seed of 6 x 6 the mask widens cell by cell over
columns within 1 block of the seed's height, up to 400 cells, never over water, a plot,
a road or a wall, and is kept in the plan as a mask. So fields follow the hillside in
strips instead of being rectangles that seldom fit (the first prototype placed 0 to 10
a village). A fence or low wall of the palette (`OnGround`) runs round it. Crops are
blocks the game does not have; until it does, a field is furrows.

### 7.5 Ruins: one table

`age` is the settlement's (0 to 255). A piece's `decay` is `age` plus `2 * (steps -
born)` capped at 255, so the oldest houses are the most ruined. One table decides both
the blocks and the solids, so the outlines agree (T15):

| Decay | Blocks and solids alike |
|---|---|
| 0 | whole: a living village's own blocks |
| 1 to 31 | **abandoned**: whole, but no lamps, no stall, fields are grass |
| 32 to 95 | roof courses are missing from the ridge down: `decay / 8` courses, each a whole course |
| 96 to 199 | no roof. Walls stand in **segments of 4 blocks**; a segment's height is `full * (255 - hash(key, segment) % decay) / 255`, a whole number of courses |
| 200 to 255 | the plinth's outline in the grass, and one segment in four a course high |

Decay is by course and by segment, never by single block, so `piece_solids` can say
exactly what `piece_cell` leaves (the first draft decayed block by block and cut the
solid at a mean). Besides:

- from decay 96, yards and floors lose `no_tree`, so the world's own trees
  stand in the rooms;
- a ruin's path is kept in stretches of 16 blocks along its line, each where `hash(hop
  or road, stretch) % 256 >= age`: a path that comes and goes, the same at every level;
- a bridge loses its middle span from 128;
- a living settlement's hops are whole; a hop between two ruins decays with the younger.

---

## 8. The player's world

### 8.1 Where settlements sit

Every row comes out of a rule named in the last column. Rows the first draft promised
without a rule are at the foot.

| Land (the owner's) | What stands there | From |
|---|---|---|
| a valley with a river | villages along the floor, every few kilometres, with the river through the village; a bridge | Valley; the site's water rule (§6.1) |
| where two valleys meet | a town with a wall | Confluence |
| *"een deltalandschap dat vlak is"* | the largest towns, many farms, thatch | Delta: `LAND.md`'s `delta_at` |
| the sea winding inland: bays, gulfs | fishing villages in bays, with the shore in the village | Coast; the site's water rule |
| a river that dried up | the ruin of the village that lived on it, on the dry bed | DryValley: always a ruin |
| desert | villages only on a river or at an oasis, with flat roofs | no setting without water where `h < 250`; Oasis (`BIOMES.md`'s); the palette |
| passes between ranges | a road or trail over the lowest saddle, a shelter on top, a cairn every 200 blocks above the tree line | links; the hop's shelter; `Form::OnGround` |
| old, gentle ranges and high benches | hamlets, away from the valleys' villages | Bench, its own contest |
| young, steep ranges | little: huts, cairns on summits, a ruined tower on a spur | small structures; no setting where `r > 96` |
| cold and high | ruins outnumber the living | §5.2 step 7 |
| a giant canyon | **nothing inside its box**, and no road across it: the realm cannot see the lift (§5.2) | the canyon rule; the full rule is §15 |

A village on a **lake** is a Coast on `LAND.md`'s lake, once lakes are in the maps (#575,
#577). Not in this design: anything about a **volcano** (no rule here mentions
one), a **lighthouse**, the mill, jetties and boats (each is an agent and a generator
added later, §11 step 12).

### 8.2 How often (dials, each one constant)

The measurement that matters (§12.3): **the land does not ration villages.** On three
seeds, 85% to 99% of land boxes of 128 blocks are at least a third level, also at 400 to
1,200 blocks of height. So how many there are is ours to set, and it is set by what the
owner said about the sea: *"zo kan je wel het idee hebben van echt lost [...] zijn, maar
ben je nooit echt lang op zoek naar iets zonder een mogelijk doel te hebben"*
(§12.22.1). On land that becomes: something built is never more than a few minutes away
in land people could live in, and the wild stays wild.

The first row is **measured with the rule as §5.2 states it** (§12.5); the rest are
targets, pinned by the census of §10 (T12) before step 3 starts.

| Thing | Value | Dials |
|---|---|---|
| any settlement | one per 7 to 11 km2 of land (measured: 7.5, 9.7, 10.6, 10.8 on four seeds) | `KEEP_WATER`, `KEEP_BENCH`, the 6-node contests |
| the nearest other settlement | 2.2 to 2.4 km at the median, 1.8 km for the nearest tenth, 2.6 to 3.3 km for the farthest tenth (measured): 6 to 11 minutes on foot | the same |
| of which hamlets on benches | 28% to 53%, by how high and dry the square is (measured on three seeds) | `KEEP_BENCH` |
| living against ruined | 3 in 4 living in temperate land; 1 in 2 between; 1 in 5 in harsh land; every DryValley a ruin (target) | `LIVING` |
| a town | at Delta and Confluence nodes only: one such node per 139 to 187 km2 of land, one settlement in 14 to 17 (measured on three seeds with `TOWN_DRAINS` at 100 km2; the site may still step a town down). If the 64 km census finds fewer than one per 1,000 km2, Confluence's relief bound is raised until towns exist (target) | the setting's rule |
| a small structure | one per square kilometre in habitable land, one per 4 km2 in harsh land: within 900 blocks (three minutes at 5 blocks a second) of nine places in ten (target) | one candidate a 256-cell, `SMALL_KEEP[zone]` |
| a road | at least 99% of settlements have one (measured: 0, 0 and 2 without, of 330, 266 and 398) | the link rule |

On the spawn: the world starts on temperate land (§12.16 item 7), where three in four
settlements live. A settlement is not placed at the spawn: nothing is guaranteed
(§12.22.5 item 7).

### 8.3 Roads, trails, bridges

A road is 3 wide, of the world's one path surface (§4.1), on the land as it is: its centre
line rises a block at a time (§5.4, the walk). A trail is 1 wide, and where the land
steps by more it builds its steps, by at most 2 blocks a column (§5.4, the ramps). With
no step-up in the game a rise is a jump; when slabs or stairs exist a road's rises take
them, which is one rule in the hop's blocks. No tree stands on a path (`no_tree`).
Bridges by span as in §5.4; their deck is level at the higher bank, their piers stand in
the river's bed and never block it (a pier is one column wide per 6 of span; the owner's
rule for islands, that nothing blocks a river, kept for bridges).

Inside a village **every door has a walk to a road**: a constraint of the plot agent
(§6.3), laid as yard (no tree, the land's own ground).

### 8.4 Ruins against living villages

One table says what an age means (§7.5). A living village: whole roofs, tilled fields,
paths, lamps, a well with water, stalls that trade. An abandoned one is whole but dark,
and does not trade. A ruin has no roofs, trees in the rooms, a path in pieces, chests.

### 8.5 The currency

The owner: emerald is *"a kind of currency, rare"* (§12.22.6), and need not be common.
The first draft made it common: a purse of 8 to 24 for every stall put 80 to 480
emeralds in one town on the first visit, and 32 planks bought one.

1. **The emerald is the coin.** One item, from #570's ore. It has no other use.
2. **It enters by trade more than by mining.** Its layer is rare and nothing guarantees
   one nearby; a player who never finds it can still earn emeralds by selling. So the
   ore is a windfall, not a gate.
3. **One purse per settlement**, shared by all its stalls: **hamlet 2, village 6, town
   12** emeralds, refilled by **one every 3 days** (the calendar of #367). What it has
   paid out is saved with the settlement's hall chunk.
4. **The trading stall** is a block in a living village's shops and at the hall: a block
   entity (P1 §3.6) with a short list of offers, a pure function of `(seed, settlement,
   stall)`. It works with no inhabitants, and when they exist one stands behind it.
   - It **buys only what takes work the village cannot do**: ingots, ore of a layer the
     village does not stand on, crops when the game has them. **Never raw wood, stone or
     planks**: logs are the first thing a player has.
   - It **sells** what its works make: a forge sells a steel tool for **about the
     village's whole purse** (5 to 6 emeralds), so the step the owner made large on
     purpose (§12.22.6) stays a week's trade wide; a delta village sells seeds and
     saplings; a town's hall sells a **map** (below).
5. **A stall cannot be carried off.** Broken, it drops planks and its offers are gone; it
   cannot be placed. The purse is the settlement's, so breaking stalls takes nothing out
   of it.
6. **A map** names the nearest town or ruin within **3 level-2 regions** of the hall
   (about 48 km; a search over realms and their sites, bounded); with none in reach the
   hall sells no map. It is an item with a screen of its own, which the game does not
   have: it is listed in step 11's needs, and the stall ships without it.
7. **Chests.** A ruin's hall or tower has a chest with 0 to 3 emeralds and ordinary
   goods, a pure function of `(seed, settlement, chest)`. A living hall has no chest.
8. **What does not exist yet.** `assets/items` has 16 items, none of them coal, copper,
   steel, emerald, seeds, saplings or a map. Every offer names items; an offer whose
   items are not registered is left out, so the stall grows with the game.
9. **Prices are data** (`assets/trades/*.ron`), every one PROVISIONAL. Three numbers
   decide whether emerald is rare, and are the owner's to change (§13): the purse, the
   refill, and what one emerald buys.

---

## 9. Budgets

One budget per thing. Where the first draft had two that contradicted each other (a
village chunk "under 50 µs" and "under 10% of a chunk", when a level-0 chunk is 50 to 70
µs, `BENCHMARKS.md`, the worldgen table), the stricter one stands.

| What | Budget | Now |
|---|---|---|
| a chunk with nothing built (nearly all), once its realm is made | one bit test | by construction; `BUILT:` measures it in step 2 |
| a chunk in a village | **under 10% of a chunk's generation on `--bench worldgen`, median and p99** (5 to 7 µs today) | 0.8 to 1.7 µs for plain houses written box by box (measured, §12.2). Asked a cell at a time it is 20 to 23 µs at the median and up to 107 (the critic's measurement), which is why §4.4 writes boxes. Full generators, palettes and decay: not measured; if they pass the budget, interiors are what gives |
| `ground_at` in a tile with nothing built | one `Option` test a tile | by construction |
| a lone column (physics) in a village | the scratch's last cell and plan: no lock, no making | `walking_makes_no_plan_on_the_tick` |
| a realm (one per 16 km region) | 10 ms and 8 kB, background, and up to eight neighbour regions of level 2 on a cold start (4.4 ms each on the M3) | estimated 3 to 8 ms; the node rules measured at not measured apart: 1.6 to 2.3 s for 12,544 to 92,416 nodes with every map region they read made in it, so the regions are nearly all of it with their regions |
| a site | 2 ms | estimated under 1 ms, with one river query of 512 x 512 |
| a hop | 10 ms, 1 kB | estimated 5 to 10 ms |
| the columns of a plan, by class | **hamlet (96 box) 50 ms; village (192) 250 ms; town (256) 500 ms**, background | 192: 4 to 86 ms, median median 27 ms, 58 at most; with the rock on up to median 132 ms, 242 at most. 256: median 45 ms, 62 at most; rock on median 222 ms, 423 at most (measured, §12.5) |
| the planning loop | 20 ms and 40,000 weighed candidates | 4.5 ms and about 10,000 at most (measured) |
| a plan | 4 kB packed; kept while held, 64 more by use (2.5 MB) | 0.25 to 2 kB (measured) |
| a frame | never waits for any of it | §4.4's stages |
| far solids | one instanced draw shared with the trees; at most 8 solids a building; a town of 100 buildings is 800 instances | the far trees draw 326,000 sites in view (§9.16) |
| the frame benches | no regression outside noise away from a village; `--bench flight` gains a line that passes a town | to measure in step 5 |

**The worst case is a town at a confluence with the rock layers on.** The first draft
gave a town a 384 box: 147,456 columns, measured by the critic at 409 ms median and 898
ms at most with the rock on. **A town's box is 256** (§6.4), which is median 222 ms, 423 at most.
The lever under all of these is the river rule per column (#561), not the planner.

Not at risk, by the critic's own sum: at the free-fly speed of 24 blocks a second with
towers drawn to 6.4 km, about 0.3 km2 of new ground enters the disc each second, 0.03
settlements, some milliseconds of one worker a second.

---

## 10. Tests, each with the defect it catches

Every one is seen red once before it lands, with the injected defect in the pull
request's table (`CLAUDE.md`).

| # | Test | Catches | Step |
|---|---|---|---|
| T1 | `a_chunk_with_a_building_is_the_same_alone_and_among_neighbours`: the four chunks a house spans in every order, and each alone in a fresh world | a piece that reads another column or another chunk; order dependence | 2 |
| T1b | `walking_asks_what_the_chunk_holds`: for every cell of a village chunk, `World::block_at`, `is_solid_at` and `is_water_with_trees` equal the chunk's block. Red with the piece pass left out of the single-block path | walking through walls; standing on the unlevelled land | 2, 4 |
| T1c | `a_lone_column_in_a_village_is_the_tiles` (the twin of `a_lone_column_is_the_one_its_own_lines_give`) | the lone path without the built step | 4 |
| T1d | `the_node_over_a_tower_is_not_sky`, and over a pad at a node's edge. Red with the bound as it is | a tower cut off at a chunk border | 2 |
| T1e | `walking_makes_no_plan_on_the_tick`: a walk and a flight through a village; `built_made_on_tick` is 0. `a_held_plan_is_never_evicted` | a plan made on the tick thread; the plan under a player dropped | 4 |
| T2 | `a_cold_cache_and_one_warmed_from_far_away_agree` for realm, site, hop and plan; `a_slow_plan_changes_no_block` | a cache that decides something (§3); timing that changes what is drawn | 1 to 4 |
| T3 | `a_settlement_near_a_region_border_is_one_settlement`; `a_road_across_a_region_border_is_one_road` and `..._across_a_corner`: the cover bits of the chunks on both sides, from cold caches warmed from each side | a rule that reads the region; a `BuiltCell` made from its own realm alone | 1, 6 |
| T4 | `the_realm_is_the_same_on_every_system`, `a_plan_is_the_same_on_every_system`: pinned fingerprints for three seeds; `no_float_reaches_a_realm_decision` (the architecture check's float rule widened to `built/realm.rs`) | a float or a hash-map order on the path to a decision | 1, 3 |
| T5 | `a_ruin_is_its_class_run_for_fewer_steps`: the plots a ruin has are the first plots of the living plan of its class, place and size | a draw that depends on the total. (The first draft's "a plan of 60 starts with the plan of 30" compared two runs of one class and no kinds; classes differ in more than steps) | 9 |
| T6 | `no_plot_touches_water_a_road_a_wall_or_another_plot`; `every_door_can_be_walked_to_from_the_road` (steps of at most 1, over path and yard cells only); `every_road_cell_is_reachable_from_the_centre`; over 200 real sites | a broken constraint; a door that faces along its road or away from it (a third of them in the first prototype) | 3 |
| T7 | `the_loop_is_bounded`: weighed candidates and search expansions under the budget on 200 real sites | an unbounded search | 3 |
| T8 | `a_floor_is_within_two_blocks_of_the_land`; `no_building_floats` at levels 0 to 3; `a_pad_opens_no_pit` (no pad, road or field within 2 of a column with a pit) | floating platforms; a cave opened in a yard | 4 |
| T9 | `the_column_record_agrees_at_every_level`: `lod_consistency` (§9.2) in a village and across a road; **every coarse cell and far quad of 8 a centre line crosses is path, and no other** | a road that is a dotted line at level 2 or 3 | 4 |
| T10 | `a_hut_swaps_nothing_where_the_voxels_end` (step 2, on the hut and the ruined tower: it decides the `Solid` type), then `a_village_...` (step 5): pixels drawn by one side only at the ring's edge, as for a wood (§9.16); and the line between quads of 16 and 32 across a road | solids that are not the blocks' outline: a smooth gable, a wall without its door, a ruin cut at a mean | 2, 5 |
| T11 | `a_hop_meets_the_next_at_its_waypoint`; `a_road_never_crosses_the_sea_or_a_canyons_box`; `a_bridge_blocks_no_river`; `a_road_can_be_walked_end_to_end` (the physics' own step rule, on 200 hops) | broken roads; a dammed river; a step of 2 that closes a road | 6 |
| T12 | `a_country_of_settlements` (ignored, with its numbers): on 8 seeds of 64 x 64 km, settlements per 100 km2 by setting and zone, the share on benches, living, linked, the nearest neighbour, towns per 1,000 km2, the class the site built against the realm's. **Run in step 1, before step 3 starts** | a dial that drifted; replaces §8.2's targets | 1 |
| T12b | `a_valley_village_has_its_river`, `a_coast_village_has_its_shore`: over 200 sites of a water setting, water in the middle half of the box | a site rule that moves a village off its water | 3 |
| T13 | `a_tree_stands_on_no_path_and_in_no_living_house`, `in_a_ruin_it_may`, at level 0 and for far trees | the two tree paths disagreeing | 4 |
| T14 | `a_palette_follows_the_place`: with a fixture of three rocks and two woods | a palette read at the wrong place or height | 7 |
| T15 | `a_ruin_is_its_village_decayed`: at decay 0 the blocks are the living village's; each course and wall segment the blocks lack, the solids lack | decay that changes the plan; two outlines | 9 |
| T15b | `a_village_of_40_has_12_outlines`: distinct sets of solids among its buildings | forty gabled boxes | 8 |
| T16 | `a_village_cannot_be_drained`: the purse is the settlement's; breaking a stall takes nothing out and gives no stall; reload keeps it | endless emeralds; a carried shop | 11 |
| T17 | `a_chest_is_filled_once` | loot made again | 11 |
| T18 | golden images: a village from its square, from 300, 1,000 and 3,000 blocks; a ruin; a bridge | the look, per commit | 5 on |
| T19 | `--bench worldgen` gains `BUILT:`. **In step 2**: an empty chunk, a chunk with a hut. Added as they land: a realm with its neighbour regions, a site, a hop, a village chunk, the plan of a village, **the plan of a town at a confluence with the rock on** | a cost that grew | 2 on |
| T20 | `a_world_made_with_the_switch_is_refused_without_it` | a save that turns generated houses into edits | 2 |
| T21 | `the_floor_of_a_house_is_shaded_and_bare`, `a_roof_turns_white_and_a_ruins_floor_too`, `built_top_is_the_highest_piece_block`, at levels 0 to 3 | the sun through a roof; snow on a floor (§4.6) | 4, with `LIGHT.md` 5 and `SEASONS.md` |
| T22 | `the_plan_reads_no_building`; the architecture check: nothing in `built/` calls `column()` or `ground_at` | a plan that reads its own result | 3 |
| T23 | `a_far_face_keeps_path_and_field` (ids 28 and 29 at the lowest and highest ground); the registry refuses a 33rd surface | the two surfaces run out of the 5 bits | 4 |

---

## 11. Build steps, one pull request each

| # | Step | Files | Needs | The player sees |
|---|---|---|---|---|
| 1 | **The realm, first and alone.** Settings, the two contests, classes, living or ruin, links, in node indices; the site (it decides the class that is built); `examples/realm_map` draws 64 km with settlements by class and state and the roads. T2 to T4, **T12 with its numbers** | `built/{mod,realm,site}.rs`, `map/maps.rs` (a cache slot), the architecture check's float rule | none | nothing in the game; **a picture for the owner of where villages and roads would be**, and §8.2's targets replaced by measurements before anything is built on them |
| 2 | **Pieces on every path.** `Piece`, `Solid` with `Gable` steps, `Openings` and `OnGround`, `Cell`, roles, templates; pieces written after the terrain over their own boxes (`Chunk::write_box`); the three single-block functions; the sky bound with `BuiltCell::top`; the holding rule for the server; small structures on 256-cells (a cairn, a hut, a ruined tower) behind a developer's switch that no save keeps; **far solids for those three**, so T10 decides the `Solid` type here; the `BUILT:` bench lines for an empty chunk and a chunk with a hut. T1, T1b, T1d, T10 (hut and tower), T19, T20 | `built/{piece,small,index}.rs`, `worldgen/mod.rs` (`block_at`, `is_solid_with_trees`, `is_water_with_trees`, `highest_generated_over`), `trees.rs`, `world.rs` (`land_under`, `is_sky_under`, `known_land`, `unedited_chunk`), `voxel/src/{chunk,template}.rs`, `world/src/far_trees.rs`, `render/src/far_trees.rs`, `far_trees.wgsl`, `app/src/{far_trees,bench}.rs`, `server/` (holding), `assets/templates/` | none | with the switch: cairns, huts and towers, the same from far and near, solid to walk into |
| 3 | **The plan.** The prototype's loop moved in, with the door walk, the water rule, cottage rows and contour farms; the hops' ends as given roads; `examples/settlement_map`. T6, T7, T12b, T22; bench lines for a site, a village's plan, a town's plan at a confluence with the rock on | `built/{plan,agents}.rs` | 1 | nothing; pictures of plans on real sites |
| 4 | **Ground and plain houses.** After #575, #577 and `BIOMES.md` step 4 (`SurfaceId` and its 5 bits in a far face). The surfaces `path` and `field` (ids 28 and 29 of 32; `PHASE3_ARCHITECTURE.md` §12.27.2's table changed with them); the `road_centre` bit; `ground_before_built`, `column_before_built` and the built step last; `built_top` in `land_top` (seen once `LIGHT.md` step 5 and `SEASONS.md` are in); `BuiltPatch` with the tile and the lone path's scratch; the centre-line rule at coarse levels; the waiting stages and `built_known`; trees kept off; cottages of cobble and oak. T1c, T1e, T8, T9, T13, T21, T23, `a_slow_plan_changes_no_block` | `worldgen/biome.rs` (`surface_at`'s last rule), `worldgen/mod.rs` (`Column::packed` and `unpacked` for the one bit, `top_pick`, `ground_at`, `carved_at`, `plane_at`, `lone_rivers`, `over_tile`, `surface_bound`), `columns.rs`, `built/{patch,house,top}.rs`, `world.rs` (`prepare_node`, `far::prepare`), the light's `land_top`, `assets/surfaces/{path,field}.ron`, `assets/blocks/{path,tilled}.ron`, `docs/PHASE3_ARCHITECTURE.md` §12.27.2 | 2, 3, #575, #577, `BIOMES.md` 4 | with the switch: a village of plain houses, paths and yards, at every voxel level, that can be walked |
| 5 | **Every distance.** Solids for whole settlements in the far terrain; the plan asked for by distance; no tint. T10 (village), T18, bench line through a town | `world/src/far_trees.rs`, `app/src/far_trees.rs` | 4 | the village from the next ridge, with no change walking in |
| 6 | **Ways.** Hops with the walk and the ramps, road and trail, bridges, the pass shelter, cairns; `BuiltCell` from the realms within 20 nodes. T3's roads, T11 | `built/{hop,bridge}.rs`, `built/index.rs` | 1, 4 | roads from village to village that can be walked end to end, bridges, a shelter on a pass |
| 7 | **Palettes.** Roles from rock, wood and climate (the delta from `delta_at`); `assets/palettes/`; roof forms. T14 | `built/palette.rs`, `voxel/src/palette.rs`, new blocks (§13) | 4; fully only after #570 and #364 | red villages under red rock, flat roofs in the desert |
| 8 | **Building kinds.** Houses from cells of solids, shop, works, barn, hall, tower, the town wall with its towers, gates and walk, the dozen templates, interiors. T15b | `built/kinds/*.rs`, `assets/structures/`, `assets/templates/` | 4, 7 | a village that reads as one, no two houses in a street alike: a hall, a square, workshops at the edge, strips of field on the slope |
| 9 | **Ruins.** The decay table, the abandoned state, overgrowth, dried valleys. T5, T15 | `built/decay.rs` | 5, 8 | ruins |
| 10 | **On in the game.** `WORLDGEN_VERSION` (the lead gives the number), the switch removed, pins, every changed golden with its reason, `BENCHMARKS.md` rows | `worldgen/mod.rs`, goldens | 1 to 9 | all of it, in a new world |
| 11 | **Emeralds.** Chest and loot; the trading stall, the settlement's purse, `assets/trades/`. T16, T17 | `world/src/block_entity.rs`, `sim/src/inventory.rs`, `server/`, `render/src/ui.rs` | 10; the emerald item of #570; the calendar of #367 for the refill; **the map needs an item and a screen of its own and ships later** | selling ingots for an emerald, saving up for a steel pick |
| 12 | **Names, the mill, jetties, the lighthouse.** One agent and one generator each | `built/kinds/`, `built/names.rs` | 10 | a name on a sign at the road |

**What changed against the first draft's steps.**

- **The realm is step 1 and lands alone**, with its picture and its census, because its
  rule is what failed when it was first run (§12.5): every number of §8.2 is measured
  before step 3 builds on it. The site moved into it, since it decides the class.
- **Step 2 (pieces) now carries everything a piece needs to be real**: the three
  single-block functions (walking), the sky bound, the holding rule, the box writer in
  `cubara-voxel`, the far solids for small structures with T10, the bench lines and the
  save's refusal. In the draft these were in steps 4, 5 and 10 or nowhere.
- **Step 4 lists its files**, lands after #575, #577 and `BIOMES.md` step 4, and
  carries the `ground_before_built` split, the lone path, the coarse centre-line rule,
  the waiting stages and the roof's top for light and snow. It adds **two surfaces and
  no kind of cover**, so the 80 places that match on the cover are not touched.
- **Step 5 lost the tint.** Step 6 gained the real-column walk, ramps and the
  cross-border index. Step 8 gained cells of solids, contour farms and the wall's
  towers, which the draft had "later". Step 11's offers changed and the map moved out.
  **The mine left the design** (§15).

Steps 1 and 3 change no generated block. Step 2 changes none without the switch. Step 4
is the first that touches `ground_at`, and is where the lead should look hardest.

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

- Two runs, and a run on a copy of the land, give the same plan on all 200 (asserted).
- Every plot the 60-step plan placed before step 30 is in the 30-step plan (67 of 106
  plots; one site checked, and of one class: it says a ruin is its village stopped
  early, and nothing about sizes).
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
   no lakes. The realm's settings were counted on 65 km squares after the critique
   (§12.5).
4. **Beside a river the planner builds less** (4 to 31 buildings against 40 to 77 on dry
   benches): the carved bank takes the level ground and the bridge agent is the only way
   across. That is right for a narrow valley and too timid for a wide one; the given
   through-road of §6.2, which the prototype lacks, crosses the river first.

### 12.4 What the prototype does badly, so the build does not copy it

- Farms are placed rarely (0 to 10 a village): 24 samples seldom find 12 x 16 level
  blocks beside a road. The build grows farms along the contour (§7.4) and lets them
  stand up to 24 blocks from a road.
- Its chunk pass reads the column's height for the plinth and the road, which the
  first draft's own rule forbade; the rule is now that a piece may read its own
  column's ground before any building (§4.1).
- The hall stands even with no walk from its door (§12.5).
- The economy turns too many plots into works (a third, at the edge): the weights of
  the differentiation are untuned.
- Plots are square to the axes while roads run in 16 directions: along a slanting street
  the fronts step. Kept: it is how a voxel street looks; the road agent already prefers
  the axes and diagonals.
- The wall is a hull with straight sides; the paper runs a search between the hull's
  points so the wall follows the ground (source). The build does that, with the hop's
  search.

### 12.5 After the critique: the rules as fixed, run (measured)

The critic ran the first draft's rules with a check program of its own
(`critic/src/bin/check.rs`, beside the prototype) and found that the realm rule missed
its targets, that sites lost their water and that a third of the doors had no road. The
rules of §5.2, §6.1 and §6.3 were then coded into a copy of that program
(`proto/src/bin/check.rs`, the critic's measurements unchanged in it, the fixed rules
under `FIXED=1`) and the planner (`proto/src/lib.rs`). Same machine, same build. Run
with `FIXED=1 cargo +1.98 run --release --offline --manifest-path
proto/Cargo.toml --bin check -- 64 [seed ...]` (`256` for the 65 km squares,
`REALM_ONLY=1` to stop after the realm, `TOWN_KM2=100` for the town bar, `ROCK=1` for
the rock layers). Outputs are kept in `proto/out/check-*.txt`.

**The realm** (`KEEP_WATER = 192`, `KEEP_BENCH = 48`, `TOWN_DRAINS` = 100 km2), on
squares of 256 x 256 level-2 nodes (65 km a side) round the start:

| Seed | Land | Settlements | Land per settlement | Nearest other, p10 / p50 / p90 | Delta / Confluence / Coast / Valley / DryValley / Bench | Links | With no link |
|---|---|---|---|---|---|---|---|
| 0x5d6eed052bd55fee | 3,196 km2 | 330 | 9.7 km2 | 1,810 / 2,290 / 2,896 | 0 / 23 / 16 / 197 / 0 / 94 | 462 | 0 |
| 1000 | 2,825 km2 | 266 | 10.6 km2 | 1,810 / 2,318 / 3,083 | 2 / 15 / 20 / 112 / 1 / 116 | 353 | 0 |
| 3000 | 4,295 km2 | 398 | 10.8 km2 | 1,864 / 2,290 / 2,919 | 0 / 23 / 0 / 165 / 1 / 209 | 560 | 2 |
| default (0x5eed0000c0ffee), before the town bar | 343 km2 | 46 | 7.5 km2 | 1,864 / 2,187 / 2,611 | 7 / 16 / 11 / 4 / 0 / 8 | 64 | 0 |

Against the first draft's rule run as it was written (the critic's run, 16 km squares):
9 and 24 settlements at the very most, 0 of 44 on a bench, and a keep that could only
make holes.

- **Land per settlement: 7 to 11 km2. The next settlement is 2.2 to 2.4 km away at the
  median**, 1.8 km for the nearest tenth and 2.6 to 3.3 km for the farthest tenth: 6 to
  11 minutes on foot. The first draft promised 3 to 3.5 km; the contests' reach of 6
  nodes does not give that, and §8.2 and §13 now say what was measured.
- **Benches are 28% to 53% of settlements**, by how much of the square is high and dry.
  The two keeps move the totals by a few percent only: with a contest of 6 nodes the
  land is nearly full at any keep over a half. **The dial that moves the spacing is the
  contest's reach**, not the keep (§13).
- **Towns.** With every confluence a town's setting, 121 of 413 settlements on seed
  3000 could be towns. With the river's size as a bar: at 25 km2 34, 27 and 50 a
  square; at **100 km2 23, 15 and 23, and 0 to 2 deltas: one town's setting per 139 to
  187 km2 of land**, one settlement in 14 to 17; at 250 km2 19, 12 and 17.
- **Links**: 0 to 2 settlements in a square of 266 to 398 have none.
- Not run: the canyon's box, the oasis, the lake shore, `delta_at` (a stand-in counted
  the deltas), the path search of a link (the link rule alone was run, in node indices).

**The site, the planner's doors, and the columns**, on 16 km squares (64 x 64 nodes),
sites of every water setting found and up to 8 benches each:

| | default seed | seed 1000 | default, rock on |
|---|---|---|---|
| sites planned (of a water setting) | 8 (8) | 15 (9) | 12 (8) |
| water sites that found no box with their water | 0 | 0 | 0 |
| wet real columns in the middle half of the box (of 9,216), first draft's rule | 0, 0, 0, 0, 0, 11, 22, 33 | 0, 0, 0, 0, 0, 15, 99, 137, 409 | 0, 0, 0, 0, 132, 141, 220, 292 |
| ... the fixed rule | 23, 39, 41, 60, 122, 133, 204, 364 | 33, 35, 36, 99, 112, 137, 147, 371, 409 | 0, 31, 44, 45, 132, 141, 220, 292 |
| water sites with no water in the middle half: before, after | 5 of 8, **0** | 5 of 9, **0** | 4 of 8, **1** |
| buildings a site, least / median / most | 10 / 41 / 47 | 15 / 52 / 69 | 19 / 58 / 79 |
| doors with no road straight out within 8 (the critic's metric; before: 33%, 36%) | 68 of 243 (28%) | 216 of 685 (32%) | 196 of 564 (35%) |
| **doors with no walk of single steps over yard and road to a road** | **1 of 243** | **3 of 685** | **2 of 564** |
| road columns with a step of 2 or more to the next | 0 of 11,055 | 0 of 21,666 | 0 of 17,482 |
| the columns of a 192 box, median / most | 27 / 31 ms | 27 / 58 ms | 132 / 242 ms |
| the columns of a 256 box (a town) | 46 / 49 ms | 45 / 62 ms | 222 / 423 ms |
| the columns of a 384 box (the first draft's town) | 93 / 103 ms | 93 / 145 ms | 487 / 875 ms |
| the chunk pass a cell at a time, p50 / p90 / most | 25 / 40 / 57 µs | 27 / 40 / 73 µs | 27 / 41 / 150 µs |

- **Water.** The first draft's site rule took the most level box; the fixed rule takes
  the most level box that has the water in it and in its middle half.
  Before, 14 of 25 water sites had not one wet column in the middle half of their box; after, 1 of 25 (with the rock on), and no site fell back to a box without water. But the rivers here are brooks (half-width under 3 blocks): 11 of 25 sites have fewer than 96 wet columns in the middle half, a brook across a corner of it. The middle-half share is `SITE_WATER_MID`, 1% in this run.
- **Doors.** The critic's metric (a road straight out of the door within 8 blocks)
  stays near a third, as it must: a door may now reach its road round a corner. The
  walk is what a player needs, and it fails for 6 of 1,492 doors (before: no such rule, and a third with no road at all). The build places no
  building without a walk, hall included, and T6 demands 0.
- **Columns.** A town's 256 box costs about half of the first draft's 384 box.
  The rock layers multiply every row by five; they are not on in the game.
- **The chunk pass a cell at a time** stays where the critic measured it (25 to 30 µs at
  the median), which is why §4.4 writes boxes.

---

## 13. Choices filled in

Only what a player would notice. Each is ours, filled in from what the owner decided,
else from the paper, else from the classic voxel game; his word replaces it, and each
value stands in one place. The three marked **his dial** decide a feel he described
himself (how lost one is; how rare emerald is), so they are the first to show him, with
step 1's picture.

| Question | What we build | Alternatives | Where the value stands |
|---|---|---|---|
| How far apart are settlements? **His dial** | One for every 7 to 11 km2 of land; the next is 2.2 to 2.4 km away, 7 to 8 minutes on foot, and 3.3 km at the far end (measured) | Twice as far (the contests at 12 nodes: the next village about 5 km, 17 minutes): lonelier, and half the roads. Closer (4 nodes, about 1.5 km): a village in sight of the next | `built/realm.rs`: `CONTEST`, `KEEP_WATER`, `KEEP_BENCH` |
| Are there villages away from water? | Yes, hamlets on level benches, three to five in ten of all settlements (measured) | Only on water: the high country is empty but for huts and ruins | `built/realm.rs`: `KEEP_BENCH` |
| How often is something small in reach? | Within three minutes' walk (900 blocks) of nine places in ten of habitable land: the owner's rule for the sea, on land | Nothing between villages; or only along roads | `built/small.rs`: `SMALL_KEEP` |
| Living or ruined? | Three in four living in temperate land, one in five in cold, high or dry land; a village on a dried river is always a ruin | All living; half and half everywhere | `built/realm.rs`: `LIVING` |
| How large is a settlement? | Hamlet about 6 buildings, village about 50, town larger with a wall, 256 blocks across at most | Towns of 400 blocks, as in the paper's samples: each costs a second or more to plan with the rock on | `built/plan.rs`: `Rules::{HAMLET, VILLAGE, TOWN}` |
| Where are towns? | Only on a delta or where valleys meet, on a river that drains at least 100 km2: one settlement in 14 to 17 (measured) | On any confluence (measured: up to three settlements in ten would be towns); anywhere level | `built/realm.rs`: `TOWN_DRAINS` |
| Do villages have people? | Not yet: the game has no creatures. Lamps, fields and stalls show that one is lived in | Wait with villages until creatures exist | none; `Plot` keeps beds and workplaces |
| What are houses made of? | The rock under the village and the wood round it; roofs by climate (steep in snow, flat in desert, thatch by water) | One style per climate zone, drawn by hand; one style everywhere | `assets/palettes/*.ron` |
| Does a village show which ore is near? | Yes, by the colour of its walls, as a cliff does. Nothing more | A sign that names the ore (too close to the tool he turned down); walls of one neutral stone everywhere | `built/palette.rs` |
| Is a road the colour of the village? | No: one path in the whole world | A path per rock kind: eleven, where the far terrain has three ground ids left | `assets/surfaces/path.ron` |
| Is a village square paved? | No: a square and a yard are the land's own grass or sand with no trees | Paved with the path: then every yard is a grey patch from afar | `built/plan.rs` |
| Does snow lie in a house? | On the roof, not on the floor; in a roofless ruin it lies in the rooms | none worth building | `built/top.rs`: `built_top` |
| Is there a village at an oasis? | Yes, a hamlet, where `BIOMES.md` puts an oasis | None: an oasis is always empty | `built/realm.rs` |
| Does the ground change under a village? | Floors are levelled by at most 2 blocks; a house stands on a plinth where the land falls away | Terraces cut deep into slopes; houses on stilts | `built/plan.rs`: `MAX_PAD_RELIEF` |
| Can every house be walked into? | Yes: a house is only built where a walk of single steps leads from its door to a road | Doors wherever the wall faces a street (a third had no way in) | `built/agents.rs`: `DOOR_WALK` |
| How steep is a road? | It can always be walked: single steps. Where the land steps higher, a trail builds its own steps | Roads that cut and fill to an even grade; roads that simply stop at a cliff | `built/hop.rs`: `ROAD_RISE`, `TRAIL_RISE`, `RAMP` |
| Which rivers get a bridge? | Up to 40 blocks wide; wider is a ford with a jetty on each bank | A ferry; no crossing, and the road ends | `built/bridge.rs`: `SPANS` |
| Does anything stand in a giant canyon? | No, and no road crosses one | A village on the canyon floor at its river; a bridge across (§15) | `built/realm.rs` |
| From how far is a village seen? | Its houses to about 2 km, its hall to 4, a tower to 6; beyond that the land is bare | A town as a patch of colour from 10 km and more (§15) | the far trees' `FULL_PX` |
| How is emerald earned? **His dial** | By selling a village what takes work: ingots, foreign ore, crops. Never logs, stone or planks. Rarely by mining its layer or from a ruin's chest | Only by mining; selling anything at all (logs make a coin common) | `assets/trades/*.ron` |
| How rare is emerald? **His dial** | A village can pay 6 and earns one back every 3 days; a town 12, a hamlet 2. A steel tool costs 5 to 6 | A purse per stall (hundreds in a town); no limit | `assets/trades/*.ron`: `purse`, `refill` |
| What does emerald buy? | What a village makes: steel tools at a forge, seeds and saplings in a delta, later a map at a town's hall | Anything at all; nothing but maps | `assets/trades/*.ron` |
| Can a player take a shop home? | No: a stall breaks to planks | It can be carried and placed (then it must stop paying) | `block_entity.rs` |
| Do broken villages repair themselves? | No. What a player breaks stays broken | Regrowth over days | none (P1 §7.4) |
| Is there a village at the start? | No guarantee; the start is on temperate land, where the nearest is usually 4 to 8 minutes away (estimated from the measured spacing) | One always in sight of the spawn | none |
| Does a village have a history to read? | Not yet. The plan keeps the order things were built in | A book in the hall that tells it, as the paper has (source) | `Plot::born` |
| New blocks this needs | Path, tilled soil, thatch, wood shingles, rock slabs for roofs, cobble per rock kind, fence, door, window, ladder, lamp, chest, trading stall | Fewer: everything of cobble, plank and log (what step 4 ships with) | `assets/blocks/` |

---

## 14. What the critic found, and how each was settled

The critic kept D1, D3 and D5, and found 4 things that block building, 13 that must be
fixed and 8 that can wait. None was answered with "the critic is wrong": each was
checked against the code or rerun, and each stood.

| # | Finding | Settled | Where |
|---|---|---|---|
| 1 | The built world reached only the tile path; physics, raycasts and the server's edits read lone columns; a plan could be evicted under a player | every path listed and wired; plans held while a chunk or a player needs them; a counter that must be 0 | §4.3; T1b, T1c, T1e |
| 2 | The sky bound is the trees' | `BuiltCell::top` enters `highest_generated_over`; unknown is not sky | §4.4; T1d |
| 3 | The realm rule was never run and missed its targets | rewritten (keep before the contest, a contest for benches, integers, no Pass or Oasis setting, DryValley, a town needs a large river), **run as written**, numbers replaced; the realm lands first | §5.2, §8.2, §12.5; step 1 |
| 4 | The site rule moved villages off their water | water must be in the box and its middle; the centre by the bank; rerun | §6.1, §12.5; T12b |
| 5 | Cover has 2 bits and no path block | no new cover at all: path and field are two of `BIOMES.md`'s surfaces, which name their own blocks; one bit for the centre line | §4.1; step 4 |
| 6 | A road is a dotted line at coarse levels | the centre-line rule beside `top_pick`, to quads of 8 | §4.1; T9 |
| 7 | Solids were not the blocks' outline | stepped gables, openings and decay by one rule for both; a plinth always; T10 in the pieces' own step | §4.1, §4.5, §7.5 |
| 8 | No piece could follow the ground | `Form::OnGround`; a piece may read its own column's ground before the built layer | §4.1 |
| 9 | The far tint needed plans to 262 km | no tint; three distances, each with its end | §4.5 |
| 10 | No waiting rule | the stages, `built_known`, the realm's cold cost named | §4.4; T2 |
| 11 | Two chunk budgets; a cell-at-a-time pass costs 20 to 23 µs | one budget; boxes written after the terrain; the bench lines in step 2 | §4.4, §9 |
| 12 | `ground_at` would read the ground it makes | `ground_before_built` | §4.3 |
| 13 | A town's 384 box: 409 ms median, 898 at most with rock | a town is 256; budgets by class; the plan is its own job | §6.4, §9, §12.5 |
| 14 | Canyons, lakes, volcanoes, dried rivers had no rule | DryValley; nothing in a canyon's box; the lake is `LAND.md`'s; the volcano row struck | §5.2, §8.1 |
| 15 | Hops could not be walked; a third of doors had no road | the hop's walk on real columns and its ramps; the door walk, rerun | §5.4, §6.3, §12.5; T6, T11 |
| 16 | Less varied than the paper; "anytime" misattributed | cells of solids, more small agents, contour farms and wall towers in step 8; the claim is now this design's own, tested | §6.3, §7.2; T15b |
| 17 | Emerald was common | one purse a settlement, no raw goods bought, a tool costs a purse, stalls cannot be carried, the map bounded and later | §8.5; T16 |

**From the check against the other nine designs**, four more:

| | Point | Settled | Where |
|---|---|---|---|
| A | Roads, squares and fields are surfaces, within the far face's 32 | two surfaces, `path` and `field`: 29 of 32 in use; a yard is no surface; nothing asked of word 2 | §4.1, §4.5; T23 |
| B | The plan must read the land before any building | `column_before_built`, forbidden to call anything else; no plot, pad, road or field at a pit or within 2 of it | §4.3, §6.2; T22, T8 |
| C | No second delta, lake or oasis | Delta is `LAND.md`'s `delta_at`, the lake its pan, the oasis `BIOMES.md`'s; none stands in before they exist | §5.2 |
| D | A roof is cover | `built_top` in `land_top`, exact from the solids, at levels 0 to 3; snow on far roofs in the solids' shader | §4.6; T21 |

**What stays open after it**, in the order it will bite:

1. `ground_at` gains a reader on the hottest path of the generator. "One `Option` test a
   tile where nothing is built" is by construction until step 4's bench line.
2. Full generators with palettes and decay have no measured chunk cost (§9).
3. The realm scores level 2; a level-2 node off a river is not the level-3 ground. The
   site absorbs it (a box was found for every one of 35 sites) and may step the class
   down; how often it does is T12's last column.
4. On the three squares measured, a site's river is narrow (half-width under 3 blocks):
   a "village on its river" has a brook through it. Wide rivers, deltas and coasts were
   counted by the realm (§12.5) but no plan was run on a delta.
5. Dependencies not built: rock kinds (#570), species (#364), the calendar (#367),
   lakes and deltas (`LAND.md`, #575), the oasis and the surfaces (`BIOMES.md`), light and snow (`LIGHT.md`, `SEASONS.md`), a light block, slabs and stairs, creatures, a map item. Each has a
   fallback named above; steps 1 to 6, 9 and 10 need none of them but #575, #577 and
   `BIOMES.md` step 4 before step 4.

---

## 15. Found by the critic, and can wait

Each with what it would take, so that none is lost.

| # | Finding | What we do now | Later |
|---|---|---|---|
| 18 | The developer's switch against saves | the switch is never written to a save and a world made with it is refused without it (§4.6, T20) | nothing more |
| 19 | The prefix test proved nothing about sizes | the claim "three sizes for free" is dropped; T5 is the ruin's, of one class | nothing more |
| 20 | Two decay rules disagreed, and `abandoned` had no age | one table (§7.5) | tune the bands on step 9's goldens |
| 21 | Bench reaches to relief 96, where a hamlet barely fits | kept: the site steps the class down to a hut where the box is under a third level | lower `r` for Bench if T12 shows more than one hamlet in five stepping down |
| 22 | The paper's runtimes beside ours read as a comparison | the line under §12.2's table is gone; §6.6 says the two are not compared | nothing more |
| 23 | The mine needs volume queries and #570 | out of this design (§7.3) | a design of its own after #570: an adit along a layer, the sky bound and `known_land` below ground |
| 24 | A pad may open a pit into a cave | no pad on a column with a pit, and T8's `a_pad_opens_no_pit` | nothing more |
| 25 | §13 missed choices and had alternatives nobody would pick | §13 rewritten: 28 rows, his dials marked | he reads it with step 1's picture |
| 14 (part) | The full canyon rule: a settlement on a canyon's floor, a road down its wall, a bridge across | nothing stands in a canyon's box and no link crosses one | a rule that reads the canyon's own floor and river (§12.21.3), once the canyon is on in the game |
| 9 (part) | A town seen from 10 km | nothing is drawn past the solids' distance | a tint from the site alone (class and box), which needs no plan |

---
