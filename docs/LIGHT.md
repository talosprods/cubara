# The light engine

**Status: the design to build from.** The owner asked for a light engine on 23 December 2026 and wants the open gaps filled logically,
not asked (`PHASE3_ARCHITECTURE.md` §12.22.8 and §12.22.9). So nothing here waits for an answer. A value he did not give is marked
**PROVISIONAL**, stands in one place in the code, and is in the table of §13. He sees the result, and his word replaces ours.

`ROADMAP.md` still lists "shadows, light sources" under *Not in phase 3*. The first PR that builds one of them (step 3) changes that line,
and quotes him.

**Labels on numbers.** [M] measured for this design with a small stand-alone program, on a laptop that was busy.
[R] from this repository, with the place. [S] from a source, with the link. [C] calculated from the others.
[E] estimated: nobody has measured it. "The M3" is the Apple M3 laptop, the machine with the least room.

## 1. What the owner said

- 2026-12-23: *"een light engine en goede fluid simulation voor het water zouden nice zijn"*.
- Time (`PROPOSAL_CLIMATE.md` §0): a day of 40 to 60 minutes, *"met een kwart van die tijd echt donker"*.
- Night: *"schaduwen en contouren zijn gaaf, maar het moet niet welkom voelen om naar buiten te gaan"*.
- Shadows: *"schaduwen komen op een gegeven moment wel"*.
- Coal is fuel (§12.22.6). A volcano is *"gewoon vooral een donkere berg met lava"*, in the world from the start (§12.22.4).
- The game is under the ground: *"het idee is dat de speler de grond in verdwijnt"* (§12.22.5). So caves without a lamp must stay playable.
- Pipelines (`BENCHMARKS.md` ⁶¹): no table of light prepared at start-up, and nothing that stutters.
- Where he said "as in the classic voxel game", that game's rule is used.
- 2026-12-23, on this design: *"voor licht: kijk vooral wat goed werkt qua performance ook. we hoeven niet ray tracing opnieuw uit te vinden. lijkt me ook goed om het op te splisten in twee modi."*
  The one: *"de klassieke [classic voxel game] modus, met een lichtniveau per blok die relatief makkelijk te berekenen is"*. The other: *"de shaders/ray tracing optie die meer performance kost, maar er wel
  uitziet als een moderne game. afhankelijk van de gpu kan je dan een modus kiezen (of wellicht een halve modus ertussen)."* So: §1.1.

### 1.1 Three modes, and this document is the first

| Mode | What it is | Where it is designed |
|---|---|---|
| **Classic** | One level a block, sky and lamps: everything in this document. The gate and the M3 are measured in it | here, steps 1 to 11 and 14 to 16 |
| **In between** | Classic, with real shadows from the sun | `LIGHT_MODERN.md`, built first after classic, since modern needs the same shadows |
| **Modern** | For a strong GPU: those shadows, water that reflects, softer indirect light, and ray tracing where the card has it | `LIGHT_MODERN.md`: known techniques only, measured before one is chosen |

In every mode:
- **The rules read the level a block** (§4), never the picture. Two players in different modes play in one and the same world.
- **One scene path** (`ARCHITECTURE.md` rule 5). A mode turns passes on, it is not a second renderer.
- **A mode that is off costs nothing**: no extra vertex input, no texture, no pipeline built.
- The game picks the mode that suits the GPU; the player can change it in the settings.

## 2. What the player gets

1. **The sun moves.** Morning, day, dusk, a dark blue night with ridges in moonlight, on near land, far land, water, trees and players at once.
2. **Caves are dark.** Daylight fades from the mouth over 14 blocks. Dig a hole in the roof and light falls in.
3. **Shade** under trees, roofs and overhangs.
4. **Lamps.** A burning furnace glows. A torch lights a room, softly, round corners. Lava glows, also on a mountain far away.
5. **A sun, a moon and stars** in the sky.
6. **Mountains throw shadows** over the valley in the evening, if the M3 can pay for it. Last of all, the lights of a base from afar.

A chunk is never drawn with half its light, and the hour never makes the game stutter.

## 3. The decisions in one table

| Question | Decision | What settled it |
|---|---|---|
| What is light? | Two integers a cell, sky and block, 0 to 15, a pure function of the blocks. Not saved, not sent (§4) | A proof that there is one answer; 27.6 and 37 million cells compared, 0 differ [M] |
| How is it solved? | From nothing, per chunk, with bit operations. No "take light away" step (§5) | 0.11 ms a channel [M]: cheap enough never to patch |
| How does the hour reach the shaders? | **One uniform, written each frame, read in the vertex stage.** No pipeline is ever built for the hour (§7.2) | A rebuild makes four pipelines at 38 to 451 ms each the first time [R], some 330 times in one sunset [C]. The vertex stage reads that uniform already |
| How does light reach the pixel? | Sun, ambient and haze in the three flat words the face's normal uses today. Sky light in the smooth corner shade that is there (§6.3, §7.2) | Reading `mesh.wgsl`: the same number of inputs, less work a pixel |
| Where is a corner's light kept? | In the 16-byte vertex, in bits that can be worked out from others (§6.2) | Reading `quad_corners`, `push_latent_riser`, `watertight.rs`: 22 bits are redundant; the tile rule tried on 2.2 million corners, 0 wrong [M] |
| Lamps? | A second pipeline, only for nodes a lamp reaches (§6.4) | `arena.rs` already draws a second list that way for dissolves |
| "Noon is today's light" or "60 degrees at noon"? | Neither. Today's light is **late morning**, 10:04; the sun tops out at 73.3 degrees (§7.1) | Arithmetic: today's sun leans east, a symmetric path has no lean at noon |
| Shade from a moving sun? | Straight down first. Mountains later, from a small texture (§8) | A window of sun per point was wrong for 4 to 14% of the points among trees [M], and it fixes one sun path for ever |
| Tops of columns far above the player? | One small message for each column somebody changed (§9.1) | Natural tops are a function the client has; only edits beyond its reach are unknown |
| Water? | Takes one level a block. Near and far use the same sum (§9.2) | The classic game's rule [S] |
| Running water against "relight = remesh"? | Water in place of air changes light **only** if it moves the top of its column (§9.3) | The rule in §4: air and water cost the same step |
| Torches beyond the finest level? | Faded out by 128 blocks. Later, points of light take over in the same band (§9.4) | `world.rs` `node_at`: coarse nodes never see edits |

## 4. What light is

### 4.1 The rule

```rust
// crates/voxel/src/registry.rs
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
pub enum LightPass { Clear, Dim, Opaque }

pub struct Material {
    /* ... */
    /// Absent: Opaque for a solid block, Clear for one that is not.
    #[serde(default)] pub light: Option<LightPass>,
    /// 0..=15. More is a load error.
    #[serde(default)] pub emits: u8,
}
```

Shipped: `water` and `oak_leaves` say `light: Some(Dim)`. Flowing water's blocks (#345) say the same. Everything else keeps its default.

```
sky_top(x, z) = the highest y whose block is not Clear

source_sky(p)   = 15 if p.y > sky_top(p.x, p.z), else 0
source_block(p) = emits(block at p)

L(p) = source(p)                                               if p is Opaque
L(p) = max(source(p), max over the 6 neighbours n of L(n) - 1, 0)    otherwise
```

So `Dim` and `Clear` differ in one thing: a `Dim` block ends the free fall of daylight. From there each block costs one.
That is the classic game's rule for water and leaves (the classic game's wiki, page Light [S]).

**There is exactly one answer.** Say `A` and `B` both obey the rule and differ. Take the differing cell with the highest value,
in `A`. It is above its source, so it came from a neighbour one higher. There `A` and `B` agree, so `B` has it too. Contradiction.
The proof needs every step to cost at least 1. "15 falls down for free" as a *step* breaks it: a closed shaft of 15s feeds itself.
That is where stuck light comes from. Here the free fall is a *source*, so it cannot happen.

Two things follow. Order, threads and history cannot matter (`ARCHITECTURE.md` Rule 1). And light is checked without a
second solver: it is right if and only if every cell obeys its own line.

Light belongs to a world. A later world may have no sky: then `source_sky` is 0 and it has no `Sky`. Neither may be a global.

### 4.2 What is simulation and what is picture

| Simulation: integers, no GPU | Picture: client only, `f32` |
|---|---|
| `sky_top`, sky light, block light, `light_at` | sun, moon, colours, the brightness curve |
| the calendar (#367) | corner smoothing, haze, mountain shadow |

```rust
// crates/world/src/light.rs
pub struct Light { pub sky: u8, pub block: u8 }
impl Light {
    /// What a rule compares with. `night_loss`: 0 by day, 11 at midnight.
    pub fn level(self, night_loss: u8) -> u8 { self.block.max(self.sky.saturating_sub(night_loss)) }
}
```

15 counts as 4 at midnight in the classic game (the classic game's wiki, page Light [S]), so the loss is 11.
**The server solves no light until a rule asks.** Nothing asks today: no monsters, no crops.
So the two new fields stay out of the registry's fingerprint, which hashes names only and says why (`fingerprint.rs` [R]).

### 4.3 Lamp levels

Torch 14 ([S: the classic game's wiki, page Torch]), burning furnace 13 ([S: the classic game's wiki, page Furnace]), lava 15
([S: the classic game's wiki, page Lava]). One lamp colour for all; coloured light is left out (§12).

## 5. Working it out

### 5.1 `sky_top`, with no ceiling and no floor

```rust
// crates/world/src/light.rs
/// The tops of one chunk column, 1 KB. A pure function of the snapshot, worked out by whoever asks.
pub struct SkyTops([i32; 256]);
pub fn sky_tops(world: &WorldSnapshot, land: &FactsCache, column: [i32; 2]) -> SkyTops;
pub fn sky_top(world: &WorldSnapshot, land: &FactsCache, x: i32, z: i32) -> i32;
```

For each column of the 16 x 16:

```
y = told(x, z)                                  if the server has told this client one (§9.1), and stop
y = max(land_top(x, z), the highest edit in the column that is not Clear)
while the block at y is Clear: y = y - 1        // only where an edit took the top away
```

- `land_top`: the highest of the ground the sky sees (`Column::top`, the pit's floor under an open pit), the water's top (under a generated fall the lip's row, `fall_top`: `WATER_FLOW.md` §6.8) and the leaves
  above it (`trees_near`). `pit_floor` gives up after 256 blocks (`worldgen/mod.rs:220` [R]); the last line goes on from there.
- `land_top` is kept a chunk column at a time, beside the facts of §5.2, and where nobody dug or built it is the answer.
- Elsewhere the 256 columns go down together, a chunk at a time: to the next one with an edit in it, or the one the land begins in under a column, whichever is higher. It is over when daylight has met
  something in every column, so what is built or dug below costs nothing.
- Under a top that was dug away that is every chunk down to the bottom of the shaft, from the land's facts (§5.2) with the edits laid on top: one block asked of the land costs 36 us, a chunk about 50. It
  is as long as the shaft somebody dug, off the main thread.
- A roof 500 blocks up shades the ground; light comes in from the sides. Deep down there is no source, so 0.
- **`World::set_block` does not change.** It stays one map insert. Keeping tops up to date in it would ask the land for every block the server
  changes: 4,096 cold columns at 36 us are 148 ms in one fluid step, and a tick has 16.7 [C from `BENCHMARKS.md` ¹³⁹].

### 5.2 What a chunk is to light

```rust
/// One *generated* chunk, without edits: a pure function of seed and place, so an entry is never stale.
enum LightFacts {
    Uniform(LightPass, u8),
    Mixed { opaque: Box<ChunkRows>, dim: Option<Box<ChunkRows>>, lamps: Vec<(u8 /* level */, ChunkRows)> },   // ChunkRows: 512 B
}
/// Of one world: its blocks and what each does to light, the facts of at most 12,288 chunks, the tops of at most 1,024 chunk columns.
pub struct FactsCache { /* private */ }
```

Edits are laid on top at use, from the snapshot. A chunk wholly above every top is `Uniform` without being generated and is not stored; one of rock is, since only generating it
tells whether a cave runs through it. The least recently asked goes first: the cache knows no eye, so the server can have one too.
An accelerator by the cache rule (`PHASE3` §3): switched off, every result is the same.

Level 0 is up to 6,480 chunks, with the shell round it 9,040 [C from the selection's rules], so 1.40 times; the shell is generated only where a flood is needed.
Without the cache one solve would generate 26 chunks, 1.3 ms at 0.05 ms each [C from ¹³⁶].

### 5.3 The solver

Light goes at most 14 steps. A face reads one cell past its chunk. So a chunk needs 15 cells round it: 46. **Take the 27 chunks as they are,
48 x 48 x 48**, so a row is three `u16` side by side in one `u64`, with no shifting across chunks.

```rust
// crates/voxel/src/light.rs -- no world, no GPU
pub const BOX: usize = 48;
pub type Rows = [u64; BOX * BOX];                 // row [y * 48 + z], bit x

/// The box one chunk is solved in: which cells are open, which the sky lights, and the lamps by level. Filled chunk by chunk (`add_opaque`, `add_lamps`),
/// then edit by edit (`set_cell`), then `set_tops`.
pub struct LightInput { /* open: Rows, sky: Rows, lamps: Vec<(u8, Rows)> */ }

/// The chunk and one cell round it: 18^3, cells from -1 to 16. It speaks of open cells only, and holds 0 in the others.
pub enum Channel { Uniform(u8), Cells(Box<[u8; 18 * 18 * 18]>) }
pub struct ChunkLight { pub sky: Channel, pub block: Channel }

pub fn solve(open: &Rows, sources: impl Fn(u8) -> Option<&Rows>, work: &mut Work) -> Channel;
```

`P` is the set of cells with light `l` or more. From 15 down to 1:

```
P = sources of 15 or more
for l in 15, 14 .. 1:
    the open cells of the 18^3 that are in P and were not before: their light is l
    stop if all of them have their light, or if P stands still and no source is left
    S = P<<1 | P>>1 | P[z-1] | P[z+1] | P[y-1] | P[y+1]
    P = P | (S & open) | sources of l - 1
```

`open` = not `Opaque`. An opaque lamp (the furnace) is a source although it is not open. A row at the box's `z` edge touches the next layer's
first row by accident. That is 15 steps from what is read, so it adds 0. A round only steps the rows from which light can still come to the 18^3 in the rounds that are left: 14,364 rows in all
instead of 34,560 [C].

**Skipped, decided before any neighbour is generated.** Light is seen for 14 steps, so only sources that near count:
1. Every cell of the 18^3 is above its `sky_top`: sky is `Uniform(15)`.
2. The lowest cell the sky lights itself is more than 14 steps off in every column: sky is `Uniform(0)`.
3. No block of the land is a lamp, and no lamp somebody put down is in reach: block is `Uniform(0)`.

A channel is `Uniform` whenever all its open cells hold one level, solved or skipped, so equal light is an equal value (§5.5 compares it). It says nothing about rock, where a solved channel holds 0.
So tests compare open cells only.

| [M] | Result |
|---|---|
| Bit solver, 48^3, one channel | 113 to 116 us mean, 159 to 178 worst |
| Bit solver, 46^3, another program | 48 to 52 us median, 76 to 102 at p99 |
| A queue flood on the same boxes | 61 to 819 us median: it has a bad case, the bits do not |
| Cells that differ from a queue flood | 0 of 27.6 million, 0 of 37 million |
| Chunks with faces that need a flood | hills with caves 130 of 308; steep 209 of 530; no caves 10 of 150 |
| The solver as it was built (step 3), GitHub's machine, two runs | a torch 16 and 28 us, daylight in a cave 7 and 13 us |
| A chunk's light with the land's facts at hand (step 5), the same machine | 6 to 14 us in the mean, 55 at p99 |

The first two bit solvers differ by a factor of two and nobody has found out why; the budget uses the slow one. The third does less: it stops when every cell has its light, and steps no row light cannot come from.

### 5.4 Coarse levels: a formula, not a solve

A coarse cell is `w = 2^level` blocks wide and one block high. `T` is its drawn top, `W` its water's top (`Column::water_top`), or `T` where there is none.

```
fall(cell, y)     = 15                    if y > T and y > W
                  = max(0, 14 - (W - y))  if y > T and y <= W       // in the water: 14, 13, 12 ...
                  = 0                     if y <= T
side(cell, y)     = max over cells n with w * steps(cell, n) <= 14 of fall(n, y) - w * steps(cell, n), at least 0
coarse_sky(cell, y) = max over k >= 0 of side(cell, y + k) - k, while the cell is open from y to y + k
coarse_block      = 0; a face of a block that emits keeps its own light (§6.4)
```

`steps` counts cells sideways, along x plus along z. For a cell above its own drawn top `fall` is the answer and no neighbour is read.

```rust
// crates/world/src/coarse_light.rs
pub struct CellTop { pub ground: i32, pub water: Option<i32> }      // T, and W where there is any; made from a `CellGround`
impl CellTop { pub fn fall(self, y: i32) -> u8 }
/// `top` is that of the cell so many cells along x and z, `open` whether this cell is open at a row over `y`.
pub fn coarse_sky(w: i32, y: i32, top: impl Fn([i32; 2]) -> CellTop, open: impl Fn(i32) -> bool) -> u8;
```

It tries no `k` one by one. For a cell `n` the climb that counts is the one to just over its ground, `T(n) + 1 - y`: higher up it makes no difference whether light climbs in `n`'s water or in this cell, a
level a block either way. So `n` gives `15 - max(0, max(T(n), W(n)) + 1 - y) - w * steps`, if this cell is open that far up. That is 113 cells to look at where they are 2 wide, 25 at 4 and 5 at 8.

**Who asks.** Only what is open under a drawn top: cave mouths, overhangs, and the caves a coarse node draws under the ground. Of the faces of the 27 nodes round dry land, a flank, a pit and a canyon's wall
that is 1 to 25% [M], and in a node with a cave in it up to two thirds. This page first reckoned with 5%, and nothing hangs on it: a job works out the tops of three rings of cells round its node for the
morph, which is as far as light goes at levels 2 and 3, and at level 1 about 20 more are asked for in a node with a cave. **All of it together is under 1% of the jobs' time** [M, GitHub's machine: 87 us in the
mean on the flank at level 1, where a job takes 12.7 ms; 0.7 ms in the worst node]. The budget is 10%.

**It is a guess at a real solve, wrong in both directions.** Too bright behind a rock in a cave mouth. Too dark where a way in bends down more than once.
Held to a flood through what coarse nodes draw, at a coast and at places with caves [M]: over the ground it *is* the flood, in the water too. Under it, of 3,428 cells none is four levels too dark or more, 55
are as much too bright, and the mean is 0.2 of a level off. In made-up tunnels it does worse: of 2,251 cells 75 are four levels too dark, and 393 without the `k` [M]. The test of step 6 holds the error to a
bound: one cell in a hundred four levels too dark, one in twenty as much too bright, half a level in the mean. In the game no cave is drawn from afar
([`CAVES.md`](CAVES.md) §8.6), so the bound is held on the land of the pictures' tests, and there is no such cell to see. With the caves drawn, the land with mountains (#357) had 1,547 of 7,886 cells four levels too bright
at level 1 (1.7 levels in the mean), 884 of 7,199 at level 2 (1.1) and none at level 3 [M]: more caves lie behind a steep hillside there, and the formula lights them through it. **That needs a mend before caves are drawn from afar again (#610).** *If the picture shows it:* solve inside the node only, with the tops of the ring round it as
sources; no neighbour is generated for that.

**Trees are left out of the ground's light:** ground in the shade of a wood brightens over level 0's band, 96 to 128 blocks. The lever is a loss per tree in `fall`.

### 5.5 An edit

```rust
/// Chunks whose light can differ. Ascending, no doubles.
pub fn chunks_lit_by_edit(old: (LightPass, u8), new: (LightPass, u8), pos: [i32; 3], tops: (i32, i32)) -> Vec<ChunkCoord>
```

1. Whether it is `Opaque` changed, or `emits` changed: chunks within 14 steps of `pos` and one cell more for the corners. At most 15 of the 27 [M, every position tried].
2. `sky_top` moved from `a` to `b`: chunks within 14 steps sideways of the column, for the rows from `min(a, b) - 15` to `max(a, b) + 15`. Light goes on falling below the lower end:
   a hole over a lake lights the water under its surface. At most 7 a layer [M], and only those that stand at level 0.
3. Otherwise none.

Naming them, with `sky_top` before the edit and after, is 5 us [M] where the land's facts are known, as they are round a player. Where they are not, a chunk column and a chunk or two are generated first:
milliseconds, so for an edit far from everybody a worker does it.

`chunks_affected_by_edit` is asked for first, as today. The rest follow as *relight* jobs, nearest first:

```rust
pub struct MeshJob { /* ... */ pub shown_light: Option<u64> }   // None: mesh whatever comes out
```

The job works out the light, hashes the 18^3 of both channels to 64 bits, and compares. Equal: it answers "unchanged", with no mesh and no
upload. Else it meshes as always. The client keeps 8 bytes a level-0 node. The old mesh stays drawn until the new one is there.

**`None` is sticky.** `Streaming::invalidate` cancels a node's job and asks again (`streaming.rs:2200` [R]). A relight that replaces a job still in flight with
`None` is itself `None`. Else a block broken in the dark, followed a tick later by a torch behind rock, stays on the screen: the light did not change, but the blocks did.

| Edit | Cells that change [M] | Chunks that look different [M] | Worker time [C] |
|---|---|---|---|
| Break or place a block on open ground | 1 | 1 | 1 job, as today |
| Torch on the ground | 1,932 | 10 | 15 jobs, about 20 ms, 4 ms on five workers |
| Hole in the roof of a hall 101 high | 42,522 | 28 | between the lines above and below |
| Worst: a shaft opened down all of level 0 | | up to 133 | 175 ms, 35 ms on five workers |

From 0.9 to 1.2 ms a level-0 job (the **M3**, in a test beside other work, `PHASE3` §12.21.7 [R]; the slowest laptop has no number yet) and 0.11 ms a channel.
Never on the main thread. A torch's light may reach neighbouring chunks a few milliseconds apart. Nobody sees that, so there is no all-at-once commit.

**As built (step 7): a batch is asked about once, not once a block.** A server sends a chunk's blocks a layer at a time, and sends them again when a player
comes back to chunks the replica still holds. Asking `sky_top` before and after each block worked the tops of all 256 columns out twice a block, each time from
every edit of the chunk column: about N^2 for N blocks of one chunk, for a layer that changes nothing. `light::EditLight` notes each edit before it is made
and names the chunks when the batch is: nothing for a block that stays what it was to light, no top for one that changes but not whether daylight falls
through it (a stone for a furnace), and for the rest the chunk column's tops once before the batch and once after. The tops of before and after the *batch*
are enough: daylight changed in the rows between those two and in no other, wherever a top stood in between, and each block that begins or ends to stop
light is still named from its own place. `FactsCache::edit_walks` counts the walks, and the tests hold the count: 0 for a layer that changes nothing, 2 for a
layer into the air. And `Streaming::invalidate` asks for no mesh of a chunk that is neither drawn nor selected (most of what an edit's light names is rock
or sky): it only forgets what was in flight for it.
A batch is every edit the server has said since the last frame, whatever chunks they are in, so what running water changes in one tick is one batch.

## 6. From a cell to the pixel

### 6.1 The light of a corner

At each corner of a face four cells touch on the air side: the front cell `f`, two sides `a` and `b`, the diagonal `c`.

```
use f always; a and b if not Opaque; c if not Opaque and not (a and b both Opaque)
corner = the mean of those used, rounded half up to a whole level
```

These are the cells `vertex_ao` already reads. `MaskCell` gains `sky`, `parent_sky` and `block`, each `[u8; 4]`, so faces merge only where the light is equal, by
the same `==` that keeps shade apart. Whole levels merge better than finer ones: +7.9% quads against +12.5% on the same land [M].
`push_quad` cuts a quad along the diagonal its **shade times light** asks for, not the shade alone, or a round pool of light looks like a pinwheel.

**As built (step 7): a face whose front cell is rock.** There is one on a node's border only: the neighbour of its own level covers it, and it is drawn for a neighbour
at another level of detail that draws its ground lower there (`cubara_world::mesh`, "a face is dropped only when the outside is solid for *every* neighbour"). It is seen at
a change of level and where the land is still loading. It has no `f` to read, and counted as dark it was a black wall at the edge of what is loaded. So it is lit **as that
neighbour would show it**: 15 at the top of the bare land and one level less for each block under it (`NodeLight::covered`), with `a`, `b` and `c` counted as for any face.
The top is the lowest that any of them draws there: its own level's, the level above's and, where they touch the node, the level below's. With its own level's alone it was
right on gentle land, where they lie a block or two apart. On a cliff they lie tens of blocks apart, and a wall in the open air was a black strip a block wide (#357). Pictures of it are in
`docs/images/357/`: a canyon's wall before and after.
The side of a block of the surface is in daylight; a face 15 blocks under the land is dark, cave or not. Where a wood stands up as squares of leaves
their side is in daylight, and the land under them begins at the shade of the crowns (`BIOMES.md` §8.3). Two things it gets wrong, both only while a neighbour is at another
level: in a cave less than 15 blocks under the land such a face is lit by its depth and not by the cave; and a node with daylight in every open cell answers 15 at any depth,
because asking cell by cell for these faces alone would take the short way from most nodes (§5.3).

What it does to level 0's quads, on two made-up lands with one kind of rock: **+1.8% to +2.9%** in one, **+7.9%** in the other, with far more caves and trees [M].
With torches everywhere +10 to +26%. The game's own land, with rivers, canyons and rock layers, is not measured: step 7 does that before any shader reads the light.

### 6.2 The vertex: 22 bits that can be worked out

All 128 bits are used today (`crates/voxel/src/mesh.rs:183` [R]). Two things in it are redundant.

- **`u` and `v`, 16 bits.** One tile is one block and the sampler repeats. So a tile coordinate is a position with a sign, up to a whole number of tiles:

| Face | u | v |
|---|---|---|
| +x | -z | -y |
| -x | +z | -y |
| +z | +x | -y |
| -z | -x | -y |
| +y, -y | +z | +x |

  Checked over all quads of a 16 x 16 slice, six faces and five cell sizes: 2,219,520 corners, 0 wrong [M]. The position is the one **before** the morph, as today.
  And as built (step 4), against the tile each vertex still stored, on nodes of all four levels of the game's own land: 37,676 corners, 1,354 latent risers and 346 vertices the watertight pass put on an edge, 0 wrong [M, GitHub's machine].
  One exception: a **latent riser** (all four corners in one row until the morph opens it) has `v = -(y + morph_delta)`, a whole number there.
  The watertight pass puts vertices on whole positions only, so the rule holds for them.
- **Positions, 6 bits.** They run from 0 to 128 and take 10 bits each. 8 are enough.

```text
word 0:  x:8  y:8  z:8  sky:4  parent_sky:4
word 1:  tex_layer:12  face:3  latent:1  ao:2  block:4  glow:1  free:9
word 2:  as today (water: node_index, speed, drop, flow_dir)
word 3:  as today (water: how it looks where it runs, `WATER_FLOW.md` 7.3)
```

The one table of who has which bits, a block's vertex beside water's, is at `cubara_voxel::Vertex`.

- `sky`, `block`: 0..=15. `glow`: this face is of a block that emits, and `block` is its own light (§6.4).
- **`parent_sky`: what the parent level shows here, for every vertex**, worked out by `coarse_sky` one level up. It needs no parent *face*. That matters: a column with a tree, a cave
  mouth or a placed block on it, and the eight round it, do not morph and have no parent look (`morph.rs:22` [R]); neither has a cave's floor, wall or ceiling. Those are the places where light varies.
  - The row it is asked at: `y`, but at least the parent's drawn top + 1 where the face's front cell stands above its own column's ground. Else level ground beside a tree would be asked for *inside* the parent's hill.
  - Between the parent's corners the parent draws a straight line of *curve values*. So take that line's value and store **the level whose curve value is nearest**, not the mean level:
    half way between 15 and 11 the mean level is 34% too dark, the nearest one 7% too bright [M]. The same for vertices the watertight pass inserts.
    As built: `face_light::level_between`, from a table of the shader's curve so that it is the same level on every machine; `watertight::inserted` gives
    it to `sky` and to `parent_sky`. (Until a reviewer found it, an inserted vertex stayed at 15 and 15: a bright fan on every dark wall of levels 1 to 3.)
  - Level 3 has no parent level: it repeats `sky`.
  - **As built (step 7), simpler, and weaker under the ground.** At level 0 `parent_sky` is 15 for a cell over the bare land's top (its ground or its water, with no trees and no edits) and the cell's own
    `sky` at or under it. Over the land that *is* what the level above shows: it draws neither a tree's shade on the ground nor anything a player built, so the shade under a wood and the dark inside a house
    fade out over level 0's band and nothing changes at the swap. Under the land the level above shows `coarse_sky`, its guess at the same solve, and here a vertex keeps its own level to the end of the band:
    the swap shows the difference between the two, 0.2 of a level in the mean and four or more in one cell of sixty (§5.4's count). The rows above, the line of curve values between the parent's corners and
    the tops of the level above are **not built**: they cost more than the rest of the job (step 7's text) for a difference that was not seen in the pictures. Coarse levels repeat `sky`.
    *If a cave's floor is seen to jump where the levels meet below the player:* this bullet's rule for cells under the land, with the tops kept a chunk column at a time.
  - **The band is the rings', not the morph's** (as built, on top of #492). Where a swap dissolves, every level stands at its own heights and no vertex has a morph factor: a light that turned by that factor would never turn, and the shade
    under a wood would stand whole at the ring's edge and dissolve into daylight in 0.4 s. `light_turned` (`morph.wgsl`) takes level 0's band from the ring schedule whatever is drawn (`LateBands::light`), so both kinds of swap find
    the two levels lit alike. A node that is drawn again in other light is no swap and dissolves nothing.
- **`morph_level` is stamped on every vertex**, also on faces that do not move. Today those hold 0 and would read level 0's band on a level-1 node.
- **Water** uses the same words 0 and 1. Of water that stands its light is one value a face, from the front cell, and is in `WaterCell`'s merge key. Of water that runs it is the corner's: §9.2.
- **`CoverVertex`** builds its words through `Vertex::new` today, with the face's *extent* in the tile fields. It gets a packer of its own, which keeps today's bits. Its rise needs 10 of 16, so its sky goes in the 6 left over.

**9 bits stay free.** The seasons (#371) asked for 13 and lost their place before (`PHASE3` §5 [R]). Light does not take what they need: there were 0 free bits before it.
#371 decides: fewer bits, a table a node, or the fifth word.

**Why not the others:**

| | Fifth vertex word | 3D light texture a node, read per pixel | **Freed bits** |
|---|---|---|---|
| The M3's tightest eyes | 4 more bytes on every coarse vertex. The step from 12 to 16 read 0 to -0.5% [R `mesh.rs`] | 0.04 to 0.06 ms [E] | same bytes, same inputs |
| GPU memory, on a machine with 8 GB | +25% of the vertex arena | about 60 MB [C] | 0 |
| Coarse cells, `2^L` wide and one high | fine | do not fit a cube of texels | fine |
| If it is wrong | one PR | a subsystem to remove | one PR: move the light to a fifth word |

**The fifth word is the fallback**: if #371 needs more than 9 bits, light moves there. Nothing in the simulation or the shader's sums changes.

### 6.3 The shader: sky light in the slot that is there

The level of a corner is a share of the light the hour lays on its face (§7.2). It is never less than **the dark**:

```wgsl
// light.wgsl. 0.8 of the brightness on screen a level: 0.8^2.2 in the linear light the shader works in.
fn sky_curve(level: f32) -> f32 { return select(exp2(-0.70823 * (15.0 - level)), 1.0, level >= 15.0); }
fn seen_light(sky: f32, hour: vec3<f32>) -> vec3<f32> {
    let share = mix(sky, sqrt(sky), frame.ambient.w);   // .w: how much of the night it is, as the stars show it
    return max(hour * share, min(hour, frame.dark.rgb));
}

// mesh.wgsl, vs_main, after `lit_ao`; `turned` is how far the corner is through the rings' band (§6.2)
let sky = mix(sky_curve(own_sky), sky_curve(parent_sky), turned);
out.light = seen_light(sky, block_light(face)) * lit_ao;
out.haze_blend.x = max(haze * sky, moving_fog);     // or a black cave wall glows blue; the moving edge fog and the under-water branch stay as they are
```

- **One rule for all that has a level**: the land, water (`water_light(face)`) and the things on the floor (`face_light(normal)`) ask `seen_light`, and `check-architecture.sh` lets no other shader read the dark.
- **Nothing is added per pixel, and the words between the stages stay eleven.** The light was two flat words (three half floats) and one smooth one, the shade; it is three smooth ones with the shade in them, and the pixel does no unpacking. About 20 operations a vertex
  are added. On the quiet M3 an extra compare, select and multiply in this very vertex stage read -0.1 and -0.2% (¹²⁸), a test per node -0.3 to -0.4% (¹²⁶ [R]). So budget 0.004 ms for this step and for step 4 each, and measure them apart (§11.3).
- With all levels 15 a face has the hour's light and nothing else, to the bit: `sky` is 1 there, and what is taken from the dark is no more than that light. The far terrain is always 15 and does not change.
- **By night the share is nearer its square root.** Under leaves (level 12) the share is 0.23, and of a night's light that left a closed wood as black as a cave: 85% of a picture in the rainforest under 8 of 255, and no telling a trunk from a gap. By night it is 0.48. The dark itself does not move, so the end of a cave is what it was, and level 15 is 1 either way, so under the open sky nothing changes. Higher levels in a cave's mouth are lighter by night than they were, and never lighter than the open. PROVISIONAL. (*Rejected: lifting the dark with the level*, `dark * (1 + 8.7 * share)`: the pictures hardly moved.)
- `0.8 a level` is the classic game's old rule ([S: the classic game's wiki, page Light]), read as brightness on screen.
- **The dark has no side** (`sky.rs`'s `dark`). Until the land answered the sky (§7.1) the dark was a share of the face's own light, one number for its three colours, and that was enough: the light of an hour had one colour. Now a wall that looks to the
  sunset is gold and one that looks away is blue, and a share of that is a sunset shining into a cave through the whole mountain. So the dark is a colour a frame, the same on every face: a share of the shade on the side away from the sun, no
  colour of which counts for more than a night's (`NIGHT_SHADE`). From sunrise to sunset that is one grey.
- **By night a cave does not glow.** The dark has the blue of that shade then, (0.0013, 0.0019, 0.005), and the shade itself is (0.007, 0.0105, 0.028): seen from outside, a cave, a room without a lamp and the ground under a wood are darker than the side of a
  hill that looks away from the moon. At 2.9 times the hill's a cave could be read at midnight as it can by day, and it shone blue out of a black hillside [M: both drawn]. And no face is lighter in the dark than under the open sky (the `min`).
- `CAVE_FLOOR`: **0.005**, the brightest of the dark's three colours at every hour, so a cave is as deep by day as by night: grey by day, blue by night. A texture of 0.5 shows at 8 of 255, and at 3 in a corner [M]: one can tell that there is a wall, and to see by
  it takes a torch. It was 0.028 until there was a torch to make (step 10): 31 of 255, 23 for a texture of 0.3 and 13 for one of 0.15 [C], where the rock could just be told from the ore, which is how one dug in the dark. And before that 0.08 (56, 43 and 29): a flat
  grey, more like dusk than like a cave, and nearly three times the night outside. It is a factor on the shade, so to move it moves no colour.
- `water.wgsl`: its light is whole for a face, so all of this goes into the flat `light` in the vertex stage. No input is added.

**Trees too.** Level 0 draws a tree as blocks, levels 1 and up as a model with its own shade (`PHASE3` §9.7). With light on the blocks only, each trunk would be 2.7 times brighter beyond level 0: a lone oak's trunk
sides get 0.375 of the light, the undersides of its leaves 0.69, their sides 0.98 [M]. So the light is solved once on the model's own lattice, a tree on level ground, and baked in: `TreeVertex.open` becomes `shade = mix(ao_floor, 1, open) * sky_curve(sky)`,
in `trees.rs`, and the same for the silhouette's and the far trees' mean colours (`tree_open` in `far.wgsl`, `far_trees.wgsl`). No new input. The tree check of `lod_consistency` reads the light on both sides.

### 6.4 Lamps, and things that glow

A lamp must stay bright when the sun is gone, so it cannot ride in a factor of the sun. It needs one more smooth value. One such value once cost the M3
from 1,708–1,749 to 1,390–1,408 FPS (⁶⁰ [R], an old, lighter scene). So only those pay who have a lamp:

- `mesh.wgsl` gets a second pair of entry points, `vs_lamp` and `fs_lamp`. Position and everything else come from the same function; `clip_pos` is `@invariant`.
- A node with block light in a corner, or with a face of a block that emits, is marked `lamp`. `arena.prepare` puts it in a third list, beside `visible` and `dissolving`, and
  `encode_draws` draws each list with its pipeline. No lamp: an empty list, no draw, no pipeline bound.
- The under-water pipeline is always built with the lamp: no gate eye is under water. Dissolving nodes need none: lamps have faded out where swaps happen (§9.4).

```wgsl
// vs_lamp. Lamps add what daylight leaves room for: nothing at noon, all of it at night and in caves.
let room  = 1.0 - clamp(hour * seen, 0.0, 1.0);
let level = sky_curve(block) * select(0.0, 1.0, block > 0.0);
out.lamp  = room * select(level * lit_ao * (1.0 - morph), level, glow);
// fs_lamp
let lit = tex.rgb * (in.light + LAMP_COLOUR * in.lamp);
```

**A block that emits is drawn at least as bright as its own light, at every level** (`glow`). Lava in a volcano is land, not an edit: it is there at every distance, and a coarse node of it is in the lamp list. The slope round it
gets no light from it beyond level 0; nobody will miss that at first. In the far terrain lava is **face kind 13** of `FarFace`; the rocks use 2 to 12 (`PHASE3_ARCHITECTURE.md` §12.27.2). `far.wgsl` works out colours per vertex already, so there it costs nothing.

`LAMP_COLOUR`, what a lamp lights, is `(2.32, 1.55, 0.80)`: the colour of fire, half as bright again as noon on level ground, so that one torch makes a piece of a cave readable while the rest stays dark. `FLAME_COLOUR`, a face that gives the light itself, is
`(1.45, 1.04, 0.61)`, as bright as noon: any brighter, and the orange of a flame burns out to yellow. Cost where lamps are: that one value, on those nodes. Reported at an extra eye, not a gate.

**As built (step 9).**

- **The lamp's shader is another module, made from `mesh.wgsl`'s text**, not a second pair of entry points in it: `haze.rs`'s `lamp_wgsl` is `MESH_WGSL` with one
  edit, which adds the lamp's light to the light of a corner, and `lamp.wgsl` after it, as the dissolve's shader is made (`dissolve_wgsl`). The edit must find its
  line exactly once, and a test says so. The reason is the one this section starts with: only those pay who have a lamp. `@invariant` on `clip_pos` would be on
  the pipeline every node is drawn with, and what it costs on Metal has no number; this way that pipeline's source is byte for byte what it was, and "no lamp
  costs nothing" holds by construction. Both pipelines run the same position code on the same vertex words, so a node a lamp lights meets its neighbour as two
  nodes of one pipeline do.
- **No value more is handed to the pixel.** A corner's light is a smooth colour since step 7 (§6.3), and the lamp's is added to it there. The one smooth value
  this section is careful about is not spent, also not where there is a lamp.
- **The lists.** `prepare` lists the nodes a lamp lights after the others and before the dissolving ones, in the one indirect buffer; `encode_lamps` draws them.
  A node is marked when it is uploaded: any vertex with lamp light, which a face that gives light has too.
- **A node a lamp lights that is dissolving is drawn by the dissolve, without the lamp's light**, for the quarter of a second of its swap. A fourth pipeline for
  that is not worth its build.
- **Water** (`water.wgsl`): a lamp's light in each corner of its surface, as the daylight there (§9.2), so a pond by a fire is lit from corner to corner and not in
  squares; with no shade, and fading over level 0's band. One pipeline as before; with no lamp near it adds exactly 0. Water is split into faces by the brighter
  of the two lights.
- **The furnace** (§4.3) is two blocks, `furnace` and `furnace_lit` (and the blast furnace's two), alike in all but light and look; the server swaps them where
  it ticks the furnace, and what is in it stays where it is, by its position. It goes out when there was no fire before the tick and none after: the fire is 0
  for one tick between two logs, and the room would blink. Its top is a texture of its own with the same pixels, since a top names the sides under it
  (`late_cover.rs`).
- **Things on the floor** and a torch in the hand take it since step 10 (§9.6). Figures: step 14, with their daylight's easing.

## 7. The sun, the moon, the sky

### 7.1 One table and one path

```rust
// crates/render/src/sky.rs
pub struct Sky;
impl Sky {
    /// `t`: the share of the day, 0..1, 0 = midnight.
    pub fn at(t: f32) -> Lighting;
    /// 10:04 in the morning: where today's fixed sun stands on the path.
    pub const REFERENCE: f32 = 0.419_931_6;
    /// What the hour does to a colour of the water that is written down for daylight (its haze): a factor a channel, exactly 1 for `Lighting::default()`.
    pub fn over_daylight(now: &Lighting) -> Vec3;      // water_light(up, now) / water_light(up, default)
}
```

`Sky::at` takes a plain number, because `cubara-render` may not know `cubara-sim` (Rule 3).

**The path.** The sun rises at +x and sets at -x, at an even speed, over a half circle that leans to +z by `atan(0.3)` = 16.7 degrees:

```
RISE = 0.15625                         // the middle of #367's morning twilight
a    = PI * (t - RISE) / (1 - 2*RISE)                 while the sun is up: RISE <= t <= 1 - RISE
a    = PI * ((t or t + 1) - (1 - RISE)) / (2*RISE)    for the moon, the rest of the day
direction = (cos a, sin a * cos(lean), sin a * sin(lean))
```

Its top is **73.3 degrees** at noon. At `REFERENCE` the sun is 63.4 degrees up, at `(0.358, 0.894, 0.268)`: today's sun, to 1e-4 [M].

**The table.** One row a moment; the afternoon is its mirror (`t` and `1 - t` have the same row). The light's own colour and strength go in straight lines between the rows, the shade and the haze in a straight line on *screen* brightness (sRGB). In linear light the sky
jumps at dusk. All numbers PROVISIONAL.

| Clock | Light | Its colour (linear) | Strength | Shade, looking up | To the sun's side | To the other side | Looking down | Haze where the sky is one colour |
|---|---|---|---|---|---|---|---|---|
| 00:00 | moon | (0.36, 0.52, 1.00) | 0.105 | (0.010, 0.014, 0.040) | (0.007, 0.0105, 0.028) | the same | (0.004, 0.0055, 0.014) | (0.008, 0.024, 0.084) |
| 02:15, 21:45 | moon | the same | 0.105 | the same | the same | the same | the same | the same |
| 03:15, 20:45 | moon | the same | 0.03 | (0.09, 0.064, 0.09) | (0.17, 0.07, 0.08) | (0.026, 0.032, 0.08) | (0.03, 0.02, 0.03) | (0.028, 0.055, 0.158) |
| 03:45, 20:15 | none | moon before, (1.00, 0.40, 0.14) after | 0 | (0.34, 0.22, 0.15) | (0.62, 0.22, 0.12) | (0.085, 0.08, 0.19) | (0.14, 0.07, 0.06) | (0.099, 0.156, 0.391) |
| 04:30, 19:30 | sun | (1.00, 0.56, 0.24) | 0.90 | (0.95, 0.52, 0.28) | (0.60, 0.33, 0.20) | (0.17, 0.165, 0.30) | (0.22, 0.15, 0.14) | (0.620, 0.380, 0.300) |
| 05:15, 18:45 | sun | (1.00, 0.78, 0.50) | 0.95 | (0.80, 0.50, 0.30) | (0.46, 0.36, 0.28) | (0.23, 0.25, 0.36) | (0.27, 0.23, 0.21) | (0.540, 0.560, 0.620) |
| 06:30, 17:30 | sun | (1.00, 0.93, 0.80) | 0.80 | (0.56, 0.42, 0.34) | (0.53, 0.51, 0.49) | (0.44, 0.47, 0.56) | (0.28, 0.27, 0.27) | (0.45, 0.62, 0.80) |
| 08:00 to 16:00 | sun | white | 0.75 | 0.42 | 0.50 | 0.50 | 0.28 | (0.45, 0.62, 0.80) |

**The land answers the sky.** The shade was one colour with a floor and a ceiling, so under a golden evening every wall was the same blue grey and the grass stayed dull green. Now a face has the light of that part of the sky it looks at:

- **A wall** that looks to the sun's side is warm, one that looks away is blue violet, and one between them is between them. (*Rejected: one between that leans to the warm side.* The green strip on the side of a grass block is 12 to 16 degrees of hue less teal beside its golden top then, but the narrow sides of a stepped cliff become bright lines: 3.6 times the red light of the broad ones where it is 2.7.) Their hue is what the sky's colours (§7.3) give over all that such a wall sees, against the same at noon; made stronger toward a low sun, as those are.
- **The top of the land** gets more of a low sun than its angle would give a flat board: grass and soil are rough and stand up into it. That turns the grass golden at 19:15, and no further: at (1.32, 0.46, 0.13), ten times more red than blue and most of the light on flat ground, grass was mustard, sand traffic-cone orange, and the evening as bright as noon. Now the gold is on the faces that look at the sun, grass stays within 20 degrees of hue of its noon colour (OKLab) at every minute, no ground gets more than 1.6 times as strong in colour, and flat ground only darkens from 17:00 to 21:00 (`a_low_sun_leaves_each_land_its_colour`). PROVISIONAL.
- **The side of a step** had 0.35 of sky light under a top of 1.14, so every gentle slope was hatched in dark lines. By day it has 0.50 (and 06:30's walls in the same measure): the top is 2.3 times the side in shade, where it was 3.3, and a canyon's wall in shade stays in shade (`the_side_of_a_step_is_in_shade_and_not_in_the_dark`). PROVISIONAL.
- **Water is smooth**, and gets the mean of all sides instead (`Shade`'s `water`, from the walls before the day's are lifted). Gilded as the grass it was mud.
- By day nothing has a side: from 08:00 to 16:00 the walls are one number, and the top and the underside are the old ones.

**The night is dark and cold.** Of three nights the bluest was chosen first (2026-12-23), because it showed the outlines best. The owner, on that night: *"schaduwen en contouren zijn gaaf, maar het moet niet welkom voelen om naar buiten te gaan"*. So what the moon reaches keeps its light, a colder one, and what it does not reach is next to black:
the outlines come from the contrast now and not from a glow that was everywhere. On the screen a stone wall in the shade is (4, 7, 19) at midnight, where it was (14, 26, 47), and grass under the moon (10, 37, 34), where it was (11, 46, 45) [C].

So it is really dark for a quarter of the day and twilight for a sixteenth on each side, as #367 says. The direction jumps from moon to sun at 0.15625, where both have strength 0, so nobody sees it.
With a day of 50 minutes no channel changes by more than **2 of 255** in one second, over the sky in seven directions, the sun's disc, water and six mid-grey faces (`the_sky_changes_smoothly`).

**Three sentences of #368 and #366 change, in the PR of step 1:**
- *"Noon is today's light"* and *"60 degrees at noon"* cannot both hold: a path from +x to -x has no lean to the east at its top, and today's sun leans east. New: late morning is today's light, noon stands at 73.3. Rejected: turning the path until its
  top is today's sun (it would rise 53 degrees off +x), and 60 degrees with every golden made anew.
- *The A/B between constants and a uniform, and the rebuild at every half degree*: gone (§7.2).
- *"No channel more than 2 of 255 between two minutes"*: between two **seconds**. A night that falls in three minutes cannot meet the old one.

The rest of #368 holds, also "the sun is below the horizon in the dark and in the lower half of twilight".

### 7.2 How the hour reaches the shaders

**By the frame's uniform, read in the vertex stage.** `set_camera` writes the whole uniform every frame already. No pipeline is built, ever, because time passes. The light glides; nothing can stutter or lag.

```wgsl
struct VsOut {                                       // today                      new
    @location(0) light: vec3<f32>,                           // normal: vec3<f32>          the light at this corner, its shade in it (§6.3)
    @location(1) haze_blend: vec2<f32>,                      // ao_haze: vec3<f32>         the same without the shade
    @location(2) uv: vec2<f32>,                              // the same
    @location(3) @interpolate(flat) layers: u32,             // the same
    @location(5) haze_color: vec3<f32>,                      // nothing                    the sky's colour behind this corner (4 is the dissolve's)
}
// vs_main
out.light = seen_light(sky, block_light(face)) * lit_ao;  // light.wgsl, face.wgsl
out.haze_color = haze_colour(frame.eye.xyz, world_pos);   // sky_colour.wgsl
// fs_main
let lit = tex.rgb * in.light;
return vec4(mix(lit, in.haze_color, fog_amount), 1.0);
```

- **Eleven words where there were nine**: the haze's colour is three more, for it differs with the direction, and the shade went into the light. The pixel loses `face_brightness`. It still cannot see a uniform: that alone once cost the M3 a third of its frames (⁶⁰ [R]), and the group stays visible to the vertex stage only (`render.rs:2491` [R]).
  The vertex gains one read of the frame's uniform; budget 0.004 ms (§11.3).
- **Shade has a colour and a side** (§7.1). One formula, in `face.wgsl`, twinned by `aggregate::light_on`:

```wgsl
fn face_light(n: vec3<f32>) -> vec3<f32> {
    let to_the_sun = 0.5 + 0.5 * dot(n.xz, frame.ambient.xy);           // the level direction toward the sun
    let wall = mix(frame.shade[3].rgb, frame.shade[2].rgb, to_the_sun);
    let level = select(frame.shade[1].rgb, frame.shade[0].rgb, n.y > 0.0);
    return mix(wall, level, abs(n.y)) + frame.sun_color.rgb * (max(dot(n, frame.sun_dir.xyz), 0.0) * frame.sun_color.w);
}
fn block_light(face: u32) -> vec3<f32> { return frame.faces[face].rgb; }          // the same on one of a block's six faces
fn water_light(face: u32) -> vec3<f32> { return frame.faces[face + 6u].rgb; }     // and on water's
```

  **A block's six faces have it from the CPU**, once a frame (`FrameUniform::faces`): a wide view has close to a million corners, and they all asked for the same twelve sums. Only what turns, and a tree at its corners, works it out itself (`trees.wgsl`, `figure.wgsl`). A pixel pays nothing for it.
  **Water keeps less of its light in the dark** (`sky.rs`'s `water_share`): no more than leaves it as bright as the sky straight up. Lit as the land is, a lake stood out as if lit from below. `water.wgsl` and the water of `far.wgsl` ask `water_light`; `mesh.wgsl`, `cover.wgsl`, `far_trees.wgsl` and the rest of `far.wgsl` ask `block_light`.
- **One `struct Frame`**, in a new `frame.wgsl` put in front of every scene shader by `haze.rs`. Today it is declared seven times. The shade's four, the faces' twelve and the sky's seven go last, so no offset moves.
- **The haze's colour is the sky's colour behind what it covers** (`sky_colour.wgsl`, one function; `Lighting::sky_in` on the CPU). `sky.wgsl` paints the sky with it, and every scene shader hazes with it, so land in full haze is gone at every height and on both sides of a low sun. With the horizon's one colour for all haze a dull band lay between the glow and the land, and a hill five degrees up stood 46 of 255 off its sky. Without a gradient it is `frame.fog_color`.
- `encode_scene` replaces `frame.fog_color` under water (and with it the gradient's switch), so the mix of the two water colours in the pixel stage goes. That colour is multiplied by `Sky::over_daylight`, or the sea glows at night, and so is the tint laid over the screen (as its pass's blend constant): with the haze alone the sea kept half its daylight brightness at midnight.
- **The cracks of a block being mined** are drawn by the figures' pipeline, so they take the hour with the face under them. Their colour is halved, so that by day they look as they did.
- The clear colour is the frame's haze colour, unless a measurement asked for another (`set_clear_color`).
- **What stays a constant:** the fog's range, depth, viewport, aspect, `ao_floor`, the under-water switch, the water's layer. So `rebuild_needed` compares the fog's range and `ao_floor` only.

**Rejected: constants, with new pipelines for each new hour** (the first draft, and what #368 leaned to). One change is four pipelines. The first use of a set took the M3 38 to 398 ms (⁶⁰ [R]), and one resize in the real window 451 ms (`BENCHMARKS.md:3625` [R]). A sunset needs
some 330 changes of the sky by 1 of 255 [C], and D3D12 is not measured. *It is the fallback*, if step 1 loses on the M3 (§11.3): then the hours come from **one fixed table of 512 moments, the same every day**. The next moment's four pipelines
are built on the thread that exists, while the present one is shown; each set is new to a machine once; nothing is built at start-up.

### 7.3 Things in the sky

- **The sun and the moon are two square quads at the far plane, the stars 2,400 small ones over the whole sphere** (`sky_pass.rs`, `sky.wgsl`), their directions a hash of their number in whole numbers, so every graphics card has the same stars.
  They go round the axis the sun and the moon go round, once a day. By day none is drawn. Sun 8 degrees across, moon 6, a star three pixels at 1080p: a smaller one blinks as the view turns. What is under the horizon is not drawn, also where the
  land ends before the horizon does. An eye in water sees none of it, and a picture without an hour has none: `Lighting::default()` has no sky, so no golden from before moves.
- **The sky has the air's colours, by height and by side** (`air.rs`; on unless `--sky flat`). For each of eight moments between midnight and noon there are seven: straight up; some way up and at the horizon, each on the sun's side and on the other;
  and the glow round the sun, with its share. `up` is the sine of the height, `side` runs from 0 across from the sun to 1 under it, and `near` is the cosine of the angle to the sun:

```
colour = zenith + (middle - zenith) * exp(-2.8 up) + (low - middle) * exp(-8.5 up)      // middle and low mixed by side
colour = mix(colour, glow, share * near^8)
```

  *Why so.* One colour at the horizon, one overhead and a glow left the sky across from a sunset as pink as the sunset. What makes a dusk deep is that the sides differ: gold and then red under the sun, a band of rose over the land's own blue shadow
  across from it, blue overhead, and after that an hour of blue. Two exponentials end nowhere, so no line shows where one colour stops. The colours are chosen, by the ones that one scattering in air with haze and ozone gives for a sun from 73 to -9 degrees
  [M, a sketch outside the game], made stronger toward a low sun. The scattering itself is not worked out in the game: that is a march a pixel, or a table made anew every hour, and a row of numbers can be judged by a picture and changed.
  *Its own table*, beside §7.1's: the land's light has done with the dusk at 21:00, and the last light leaves the west at 21:45. The largest change in one second is 1.4 of 255 [C].
- **Close round the sun there is a halo**, the sky's alone and not the haze's: before a low sun the land stands dark against it.
- **No bands of colour**: where the sky is bare it is moved by up to half a step of the screen's 256, by an even noise of the place. A night sky goes from one step to the next over some forty rows of pixels, and the edges of those showed.
- **What it costs.** A pixel of sky is one sample of a finished picture (§7.4). A corner that carries haze works its colour out: the two exponentials only over the horizon, where hardly any land is, and without an hour nothing at all. The gradient before this one worked its colour out in
  every pixel, and at every corner also without an hour: 0.010 to 0.015 ms and up to another 0.02 on the Windows laptop [M] (`BENCHMARKS.md` ¹⁴¹).
- **The sun keeps its own colours** while the moon has the land's light: its upper half is still up for 48 seconds then.
- **The outline of the aimed-at block** is black by day and paler than the ground once black would not show on it (`sky.rs`'s `outline_colour`): a contrast of at least 2 on the top of grass and of soil at every minute.
- Drawn after all that is opaque and before the water, in the one scene path (`check-single-render-path.sh`).

### 7.4 The clouds

The owner, on a canyon under a bare sky: a sky with clouds, *"dan heb je iets om naar te kijken in de lucht"*, and he named the skies of games known for them. So the sky is painted anew by the game itself, with the light it has at that hour (`clouds.rs`).

**What there is.** Low **heaps**, flat under and round above, in groups with open sky between, and thin **veils** 3.6 times as high: patches of fibres that run one way. Both reach the horizon in perspective and sink into the haze there. They stand as far off as the stars: walking does not move them.

**What they are follows from the world's seed and its clock**, `Clouds { seed, days }`, by a pure function: how much of the sky they take, where the wind has carried them, how far they have grown into others.
Every player sees the same ones, and nothing of them is saved, sent or known to the simulation. Three times a day the sky is on its way to another amount: over many worlds a fifth of the time next to nothing, two fifths about half, one hour in sixteen heavy, never shut.
No rain, and no rule asks about them: nobody decided that.

**Their light.** The map (below) holds four *shares* and no colour: how much of the light shows on the heaps, how much of their shade, and how much veils and heaps cover. The colours are a row of numbers an hour (`COLOURS`), as the air's are, so they glide in every frame. What makes them look lit:
- **A low sun lights them from a little below itself**, 8 degrees when it stands on the horizon. From the sun's own place the land saw only their dark undersides at dusk; from 14 degrees below they are red all over, and lose their shape.
- **Their light has a side**, as the air's has: orange round a low sun and rose far from it, silver round the moon and next to nothing elsewhere. With one colour for the whole sky everything overhead was orange at 20:15, and all clouds were one grey blue at 23:00. When the light goes over from the sun to the moon (21:20) nothing of it has a side, so nobody sees it.
- **They shine toward the light**: a cloud sends most of what falls on it on nearly the same way, so before a low sun its edge burns, and the moon gives one an edge. Close round the light also a thin edge does. At night the moon has a blue halo of its own (`sky.wgsl`'s `halo`), or its light on the clouds came from nowhere.
- **A slope that rises away from the light is lit, one that rises toward it is not** (`RELIEF`). That shows the lumps of a base the light only grazes; without it a base over a setting sun is one even red.
- **What is brighter than the screen keeps its colour** (`gentle`): past three quarters it grows ever slower. Cut off at 1, a veil before a sun of 17:30 was a white patch without a shape.
- **A cloud hides the stars** as soon as it covers an eighth, and all of them from six tenths on: a star is a point, and shone through the soft half of every heap. The sun's and the moon's faces go from three tenths to three quarters: a cloud far off is thin on the map, for the haze before it, and their squares showed through it.

**How they are drawn.** A cloud with a lit side and a dark one has to be looked through in steps, 135 to 460 samples of noise a ray [C, by how much cloud there is]. A pixel cannot pay that, but clouds hardly change in a second, so a few of those rays go out a frame, in a compute shader:

| | What | How much |
|---|---|---|
| The noise | A block that repeats on every side, once, at the start (`cloud_noise.wgsl`) | 96³ texels of 4 bytes, 4 layers a frame for 24 frames |
| A map | The whole dome laid flat as half an octahedron, 0.14 degrees a texel (`cloud_map.wgsl`, `dome.wgsl`) | 1,024² texels of 4 bytes, three of them |
| A tile | What is drawn at a time | 32² texels. A map is 1,024 tiles and takes 4 s. They are saved up until there are 16, for starting a pass costs a fast machine more than a tile in it: so one frame in 62 draws any at 1,000 a second, and one in four at 60 |
| The finished sky | The air, the light round the sun and the moon, and the clouds of two maps, the one going over into the next, each carried on by the wind since its moment (`sky.wgsl`, `cs_sky`) | 1,024² texels of 4 bytes, two of them. One is drawn in quarters, in 0.3 s of the game's clock |
| A pixel of sky | The finished one, carried on by the wind | 1 sample |
| Memory | | 24 MB; without clouds 8 |

A third map is drawn while two show: the clouds of the moment at which it will have taken over whole. So nothing jumps when the maps change places.
**The first map comes up out of the clear sky**, as it would out of a map without clouds: 88 frames after the clouds are switched on, and in 4 s. **After a jump of the clock** (a night slept through) the clouds that show stay where they are, as if that time had not been, and go over into the new moment's in the same way; the air has the new hour's colours at once.
While one sky goes over into another like that, the finished one is drawn four times as often: at its usual pace the clouds would come up in some 15 steps [C].
With the clock standing still the first map is there at once, and nothing is drawn after it. A picture (`--screenshot`, a golden) draws the whole map of its moment first.

**Under the horizon** the map has nothing of its own: it would repeat its edge, and run the light round a low sun straight down in a column. A pixel there takes the haze's colour instead, over the same 0.03 the light round the sun ends in. It works that colour out itself; land covers nearly all of those pixels.

**Why a finished picture.** Every pixel that looks one way sees the same sky, and it changes slowly. Worked out in each pixel, the air's colours took 0.027 ms of a frame on the M3 at 1920x1080 and the clouds 0.031 more, over a sky of one colour; from the finished picture the air takes 0.010 to 0.013 and both together 0.012 to 0.019 [M, the haze on the land with it, the peak's eye at Low, in turn within one run, beside other work].
The sky is drawn as the octahedron its map is laid flat from, so the place on the map runs evenly over each face and reaches a pixel by itself. The stars are worked out as seldom, into a buffer (`cs_stars`): where each stands, and how much of it the clouds leave.

**The wind's way starts again** after 32 lengths of the noise, and every part of the shape is made to come round in that length. Without it the numbers grow with the world's age, and the clouds of an old world would step instead of glide.

**Rejected.** *Looking through the clouds in every pixel*: some 250 samples where 1 does. *A painted sky, or a few*: one sun, one hour, and the same clouds every day. *Flat pictures that slide by*: no lit side and no dark one, and smeared at the horizon. *The whole map in one frame*: 250 million samples at once, every 4 s, is a stutter.
*Flat blocks, as the classic game has, and the same clouds in large pixels*: both were made and laid beside this one, and the owner's words point here.

**The setting** is the sky's (`[S]` among the options; `--sky flat|clear|clouds` asks for one until that key makes another choice, and is never saved): flat is the haze's one colour behind the sun, the moon and the stars, clear is all of §7.3, and clouds is all of it.
**Until somebody chooses it goes with the far terrain's quality: clouds from Medium up, clear below** (`SkyDetail::of`). Low is what a machine gets that has nothing to spare. The gate stands there on the M3, its tightest eye 1 to 2% over 1,000 frames a second [R ¹⁴³], and its sky has to cost what it cost before there were clouds.
It is one sky all the same: without clouds the same shaders are built with the clouds' part left out, and no map of them is made.

**Left out:** their shadows on the land, which every scene shader would pay for at every corner, and their picture in water, which classic water does not have (`LIGHT_MODERN.md`).

## 8. Shade from the sun

**First: straight down.** Under a roof or a tree the sky level is lower, at every hour, as in the classic game.

**Later, mountains (step 13):** a texture that says how high the skyline stands to the east and to the west.

```rust
// crates/world/src/horizon.rs: three nested squares round the eye, 256 x 256 texels of 16, 64 and 256 blocks
struct HorizonTexel { east: u8, west: u8, east_dist: u8, west_dist: u8 }   // angles, 0..90 degrees in 255 steps; log2 of blocks
struct GroundTexel(f16);                                                   // the ground's height, relative to the square's base
```

- **Angles, not "the hour the sun appears".** Hours would bake today's path in. With angles a lower winter sun is only another number to compare with.
- **Made on a worker,** row by row along x, from the far terrain's own heights. One sweep each way keeps the hull of what is behind, so a row costs its length
  ([method](https://diglib.eg.org/handle/10.2312/CGF.v29i2pp723-731) [S]). A pure function of the seed; edits are not in it. 65,536 heights at 0.41 to 0.62 us [R ¹³⁶ ¹³⁹, cached]: 27 to 41 ms a square, then only new rows [C].
- **Read per vertex** by every scene shader, before the light is packed:

```
sun     = atan2(s.y, |s.x|)                              // the sun's height seen along x
skyline = atan(tan(angle) - (y - ground) / distance)     // so the top of a cliff is lit while its foot is dark
shade   = smoothstep(-1 deg, +1 deg, sun - skyline)      // times the sun's part of face_light
```

- The light of a block face is flat, so there the shade goes in the smooth `ao` slot, as the share it leaves of the whole light. The same sample tells how much sky is open, which can darken a canyon's floor.
- **Its limits:** the sun leans sideways while the texture looks along x, so a shadow's direction is off by up to 17 degrees at 45 degrees of sun. A merged face has light at its corners only, so an
  edge smears over a big flat quad. It is for ridges, not for houses.
- **Its price:** two texture reads a vertex, 0.02 to 0.05 ms [E]. More than the tightest eye has, so it waits for step 12.

**Not built: a "window of sun" per point** (from which angle to which angle the sun is seen). Among trees 4 to 14% of the points were wrong [M], since leaves have gaps; it needs more bits a corner; and it holds for one path only.
**A shadow map belongs to the other modes (§1.1), not to classic.** Sharp shadows need a position and a sample a pixel, the very thing ⁶⁰ warns for on the M3. Where such shadows are on, they take the place of this section's ridges near the player.

## 9. The awkward places

### 9.1 What a client must be told of far tops

A client gets edits within 64 chunks sideways and 8 up and down (`crates/server/src/view.rs` [R]). Natural tops it works out itself. Unknown to it is only this: somebody built a roof, or dug a shaft, 200 blocks above. So:

```rust
Effect::SkyTop { x: i32, z: i32, y: i32 }        // 12 bytes and the tag
```

- **On entering:** when a chunk column comes into a player's view, one for **every column in it that holds an edit**, in order of (x, z), *also when its top is the land's again*. `EditMap` never forgets a position, so a roof that went
  while he was away is told too. Leaving out the equal ones would leave him in its shade for ever.
- **On a change:** the server marks the chunk column of an edit dirty: one insert in a set. Once every 15 ticks a worker takes the dirty columns and one snapshot, works out `sky_tops`, and compares with what it said last. What differs is sent.
  It keeps the land's part of a chunk column's tops, 2 KB (with its trees, and bare: step 7's `parent_sky` asks the second), so 4,096 changed cells in known columns cost at most 1.8 ms of a worker [C from ¹³⁹], and none of the tick.
- **On the client:** `told: HashMap<[i32; 2], i32>`. An edit the client applies moves its own entry by §5.1's rule at once: something not Clear above the top raises it, Clear at the top walks down. So light reacts the moment he digs; the server's next value corrects it.
- It is no part of the simulation, so when it arrives may differ from run to run. The hash does not see it.
- `VIEW_VERTICAL` goes from 8 to **10**: level 0 reaches 9 chunks up or down from the eye's own [C from `node.rs` `select_nodes`], and one more for a lamp just outside. A `const` assertion ties it to the schedule.

### 9.2 Water

- Sky and lamps lose one level a block of water, as the classic game: a bed 15 blocks down gets none. Today a bed is lit to the bottom.
- Near and far agree: `15 - depth` is what the solver gives under open water and what `fall` gives (§5.4).
- A level-0 chunk with a sea bed in it is not skipped by §5.3: it takes a solve, 0.11 ms. If a wide lake shows in the cold start, the lever is `15 - depth` by row where all the columns of the box have open water and no roof.
- Water's own surface: one level a face, 15 in the open. So a wide sea stays one quad a node. An underground lake is dark.
- As built (step 7): water's vertex carries `parent_sky` as the land's does, and `water.wgsl` goes from `sky` to it over level 0's band: a pond in a tree's shade fades into the open water of the level above instead of jumping at the swap.
- **Water that runs** (as built, when it became one sheet, `WATER_FLOW.md` §7) has a light at each corner, as the ground beside it has: the mean of the open cells round the corner in the row over the water there (`stream.rs`, `Cells::lit`).
  Whoever has a corner says the same of its light, as of its height and its foam, so a brook that comes out of a cave grows lighter without an edge on each block's border.
  - Water in that row is not asked. It is Dim, so a brook in the open would be a level darker beside a fall than the lake it comes from.
  - Where rock lies on all of it the water has the light it has inside. Light does not come to a corner between two rocks, as on the land (`corner_light`).
- What is seen of it is `seen_light` of that and of the hour's light (`water.wgsl`), of a lake, a sheet's top, its wall and a fall alike. Foam and streaks are colours of the water and are multiplied by the same light, so foam in a cave is as dark as the cave, and in the open all of it is what it was before there was light.
- A lake still goes in steps of a block where the shade on it changes. To make that even too, `WaterCell` takes the four corners' light as a block's face does.
- Not built: the cover a late node stands on (`cover.wgsl`, `PHASE3` §9.25) draws its tops in full daylight, so a bed under water is too bright for the moments its node is late. Its vertex has a layout of its own, with no room given to light yet.
- From step 14 the haze under water is also multiplied by `sky_curve` of the eye's own cell.

### 9.3 Running water

The fluid design wants flow every 15 ticks and at most 256 moving cells a tick (`WATER_FLOW.md` §6.8 and §8; #345 and #346 had 4,096). The fear: each step relights everything round it. It does not:

- **`Clear` and `Dim` cost the same step.** So water in place of air changes light only through `sky_top`. If the column's top does not move, nothing changes, and
  `chunks_lit_by_edit` returns nothing. All water under a roof, in a cave or under the sea's surface is in this case. This is exact, not a guess.
- In the open the top moves by a block or a few. The chunk itself is remeshed by the flow anyway. Its neighbours are solved and nearly all answer "unchanged".
- Edits are gathered by the light's own clock, since a fluid step's cells are spread over its 15 ticks (`WATER_FLOW.md` §6.8): a chunk is lit at most once per `FLUID_TICK`, 4 times a second.
- A flow over 40 chunks with 80 round them: 80 x 0.25 ms four times a second, 80 ms a second, 8% of one worker [E].
- **For the fluid design:** all flowing ids carry the same `light` class. A flow that dries up again and again at a column's top is the bad case; the fluid's own budget bounds it.
- An edit beside running water has two reasons to name a chunk: its light reaches it, and its sheet reads the block (`chunks_whose_water_reads`). `Game::apply_effects` names each chunk once.
- The server's tick does not get a look-up more (§5.1, §9.1).

### 9.4 Lamps far away

Coarse levels draw no edits. The torch's light fades over 96 to 128 blocks, level 0's morph band (`morph.rs`), and is 0 when level 1 takes over. A house itself is still drawn a little farther, to 160 blocks, without the lamp's light: that is the price of one
band for everything, and step 16 fills it: each lamp the client knows of, up to 1,024 blocks away, as a point of light in one draw, fading in over the same band.

As built (step 10): the model of a torch goes with its light. Nothing of the pipeline that draws it can be half see-through, so it shrinks to nothing over the same band.

### 9.5 Players, items, the hand

They take the light of the cell they are in: `light_at` for the client, run as a job of the mesh pool, kept for the few chunks that hold figures, eased over 0.1 s. `figure.wgsl` gets two values a vertex, sky and lamp. Only figures pay.

**As built (step 7): things on the floor take daylight already.** They came into the game while step 7 was built, and a thing that is drawn in full daylight glows on the floor of a cave. So `FloorItem` carries the daylight of the
block it lies in, `floor.wgsl` draws it as `mesh.wgsl` draws a face in that light (the same `seen_light`, no haze in the dark), and under the open sky the picture is what it was.
`Game::light_on_the_floor` reads it from the light its chunk is meshed in (`light::chunk_light`): one solve for a chunk, kept for all that lies in it, and done again when an edit names the chunk, so a roof built over a thing darkens
it though it does not move. It runs where the effects are applied, not in the mesh pool, and nothing is eased: a thing is small, a level is a fifth of its brightness, and the solve is the one the chunk's mesh job has done
already with the land's facts kept. Since step 10 it is both lights: at the last value of the dark a thing that fell beside a torch would be black. Left for step 14: the figures and the hand, and the job in the pool if a frame ever shows the solve.

### 9.6 The torch

**What it is.** `cubara:torch`, light 14, not solid, dug with a hand and a blink. One file, `assets/blocks/torch.ron` (`shapes: [Torch]`), makes five blocks: the one on a floor and `_east`, `_south`, `_west` and `_north`, named by the side of the block that holds it.
The five are one item.

- **Where it goes**: on the face one looks at, the top of a block or one of its sides, if that block is solid and there is air before it. Under a ceiling, against another torch and in water the click does nothing and spends nothing. And nothing else goes where a torch
  stands: one can look past it at the wall behind, and the block one puts there would be in its place.
- **It comes off when its block goes** (`growth.rs`, `after_edit`), whoever or whatever takes that away, and lies there as the item. Not when the block becomes another solid one: a furnace that starts to burn keeps the torch on its side.
- **Water does not come in where it stands**, and does not wash it away: `WATER_FLOW.md`, row 25.
- **It fills a part of its block only** (`voxel/src/torch.rs`, `aim_box`): the ray that aims (`raycast`) stops where it meets that part and goes past otherwise, or in a passage one block wide each blow at the rock ahead would take the torch off. The frame drawn round
  what one aims at is round that part. The box is written out and not worked out of the lean, since the simulation reads it and a sine is not one number on every machine; a test holds the model to it.
- **Its light is a lamp's like any other** (§5.3, §6.4): nothing in the solver, the wire or the save knows a torch. A client that joins later is told its block and works out the light. An edit's re-mesh does not dissolve (`fades.arrive`), so nothing blinks when it is put down.

**How it is drawn.** By the pipeline of the things on the floor (`render/src/floor.rs`), not by that of the props: that one is the figures', which knows neither daylight nor lamps before step 14, and this one is made for small things with a picture, placed one by one.
So there is no new pipeline, and every torch in sight is in **one draw**: the ones that stand, the ones that lie about as an item (the same model at half the size) and the one in the hand. No torch in sight, no draw.

- The level-0 job of a chunk lists its torches with the daylight each stands in (`Mesh::torches`); the arena keeps the list beside the node's faces, so it comes, goes and is veiled with them. A coarse level shows no block a player put (§9.4) and lists none.
- The model (`render/src/torch.rs`) is three boxes and a tip, in texels of the block's own size: a stick, a wrap of charred cloth and a flame, 13 of 16 high; against a wall it leans out by 23 degrees. The flame is as bright as its light at any hour. The rest is lit by the
  light of its own block, 14. **No flicker and no glow round it**: the light is what falls on the floor.
- **No strip hangs from a cave's roof.** A step of the roof on a chunk's border had a skirt under it (`PHASE1_ARCHITECTURE.md` §6.4), a slab in the open air, and a torch showed it as a dark square. A chunk lays none over its own air now (`mesh.rs`, `lit_mesh.rs`).
- **In the hand** it is low on the right, the same by day and by night, and gives no light: it lights what stands round it when it is put down, as in the classic game. It is nearer the eye than a wall can be, so it goes into none. Nothing else one holds is drawn yet, and
  another player's figure holds nothing.

**Made of**: one coal or one charcoal over one stick gives four. **Charcoal** is a log from the furnace, one for one in 200 ticks, and burns as long as coal, 1,600 ticks (`ORES_AND_TOOLS.md` §7.5).

## 10. Budgets, saves, tests

### 10.1 Frame time on the M3

**What we know** [R ¹⁴³]. The gate's eyes are valley, pass, peak and flight. The M3 has run them on the new land, on a quiet machine, before the land answered the sky and before the clouds. The gate is met at Low at all four. At Medium the peak misses.

| Eye, at Low | FPS at noon | FPS at midnight |
|---|---|---|
| valley | 1,533 to 1,541 | 1,509 to 1,513 |
| pass | 1,045 to 1,046 | 1,035 to 1,036 |
| peak at (-16384, 448) | 1,015 to 1,017 | 1,009 |
| flight | 4,148 to 4,197 | 4,007 to 4,011 |

The budgets below were written before these numbers, against the older eyes hill and ground (`--old-eyes`, ¹³⁰ ¹³¹).

| Step | Per pixel | Per vertex | More vertices | Budget |
|---|---|---|---|---|
| 1 the hour | less than today | one read of the uniform | 0 | 0.004 ms, *likely a gain* [E] |
| 4 bits | 0 | the tile from the position | 0 | 0.004 ms |
| 7 dark caves | 0 | about 20 operations | level 0: +2 to +8% [M, made-up land] | 0.004 ms, and the vertices, below |
| 9 lamps | 0 without one | 0 without one | 0 | 0 at the gate's eyes: an empty list draws nothing |
| 11 sun, moon, stars | 0 | 0 | a few quads | counted |
| gradient, mountains | yes | yes | 0 | **not known: step 12** |

**What +7.9% on level 0 costs** [C]. The old ground eye has 591,866 triangles there (`PHASE3:1532` [R]), so 94,700 vertices more. A vertex off screen costs 0.4 ns; a triangle on screen 1.6 to 2.2 ns (`PHASE3:2320` [R]). About a fifth of what can be reached is in view (`BENCHMARKS.md:127` [R]).

| Eye | All of it in view | A fifth in view | To spare |
|---|---|---|---|
| ground (old) | 0.075 to 0.103 ms | 0.015 to 0.021 ms | 0.029 ms |
| the tour's peak at (-960, 244, -3335), 610,010 triangles | 0.077 to 0.106 ms | 0.015 to 0.021 ms | not measured there |

So it fits in the likely case and takes most of the room. That is why step 7 counts first. **More than +3% on level 0 of the game's own land: faces merge on light in steps of two levels**, in the same PR.

### 10.2 The rest

| What | Budget |
|---|---|
| A level-0 mesh job | 0.03 ms a channel that needs a solve [M]; while a view loads 0.08 to 0.2 ms a chunk [M], nearly all of it the land's facts; budget +20% on the mean job, measured in step 7 on the slowest laptop too |
| A coarse mesh job | +10% at most, with what the light does to the mesh; the light itself is under 1% [M] (§5.4) |
| Cold start | +10%, measured with `node_burst_report` and the flight's first load |
| `FactsCache` | at most 12,288 chunks: 6 MB, and 1,024 chunk columns of tops: 2 MB [C] |
| Solver's work space | the box and two planes of 18 KB, 80 KB a worker, and 18 KB for each level of lamp in reach [C], used again |
| GPU memory | 0 extra bytes a vertex; mountains 1.2 MB [C] |
| Saved for light | nothing. The date, a lit furnace and a torch are saved, as data and blocks |
| Sent for light | `SkyTop`, 12 bytes an edited column |
| The server's tick | one insert in a set an edit |

### 10.3 Tests, and the mistake each one catches

Each is seen red once, with the defect beside it put in, in the PR that brings it (`CLAUDE.md`).

| Test | Goes red when |
|---|---|
| `reference_is_todays_light` (`Sky::at(REFERENCE)` against the default, 1e-4) | the table or the path drifted |
| `the_sky_changes_smoothly` (every second of a 50-minute day: the sky and six grey faces, 2 of 255) | a jump from sun to moon; the haze in linear light |
| `the_sun_is_down_exactly_in_the_dark` (#368) | the path and #367's shares do not fit |
| `the_sky_is_the_hazes_colour_in_every_direction` (eight hours, three views, every pixel but those round the sun, 2 of 255) | the sky and the haze drift apart, in the shader or on the CPU; a colour in bands |
| `the_nights_sky_has_no_bands` (how much of a row is one value) | every pixel rounded alike |
| `the_clouds_by_day_at_sunset_and_by_the_moon` (goldens) | their shape, or the side the light is on |
| `the_same_world_and_clock_have_the_same_clouds` | something of them comes from the machine, the frame or the player |
| `the_clouds_stand_before_the_stars_and_behind_the_land` | stars shine through them; clouds under the horizon |
| `a_frame_draws_little_of_the_clouds`, `a_map_is_drawn_evenly_and_turns_unseen` | a frame that draws a whole map; a jump where maps change places; work with the clock standing still |
| `the_wind_carries_the_clouds_on_between_two_maps` (a clock of a quarter of a second a frame, against the picture of that very moment) | the clouds stand still between two maps, and jump at each new one |
| `the_finished_sky_is_drawn_in_step_with_the_clock` | a frame that draws a whole sky; one drawn anew with the clock standing still, or with the noise of every map |
| `a_jump_of_the_clock_shows_no_old_sky`, `a_jump_of_the_clock_shows_the_picture_of_the_new_moment` (noon, midnight, evening, morning) | the evening's sky over a morning that was slept to; a night with the stars of noon, which are none |
| `the_wind_carries_the_finished_sky_on` (against the picture of that very moment) | the sky stands still between two finished ones |
| `no_gap_is_left_between_the_sky_and_the_lands_end` (heights, distances and lenses) | the sky's walls end over the land's end, and the cleared colour shows |
| `a_moment_shows_the_sky_that_was_asked_for`, `a_view_has_the_sky_of_its_quality` | clouds at Low that nobody chose; a choice the quality overrules; a benchmark with another sky than the game's |
| `a_cloud_far_off_hides_the_suns_face` | the sun's square shows through a thick cloud |
| `a_low_sun_gilds_the_clouds_on_its_own_side` | the clouds are as gold over against the sun as round it |
| `the_winds_way_starts_again_unseen` | a part of the noise that has not come round when the wind's way starts again |
| `some_days_are_clear_and_few_are_heavy`, `the_colours_change_smoothly`, `the_light_changes_sides_in_the_dark` | the weather's shares; a jump of colour; the moon's side seen in the sun's light |
| `the_shade_has_the_colour_of_the_sky_it_looks_at`, `a_low_sun_gilds_the_land_and_the_night_is_cold` | the shade's colours drift from the sky's; grass that stays green under a golden sky; a warm night |
| `a_face_has_the_light_of_the_side_of_the_sky_it_looks_to` (five faces of one stone), `a_body_has_the_light_...` (four sides of a player, whose light the shader works out) | the sun's side turned round; two faces changed over; the shader's sum is not the CPU's |
| `a_new_hour_builds_no_pipeline` (a day in 100 frames; counts pipelines) | a colour went back into a constant |
| `every_scene_shader_shows_one_hour` (white voxel, far face, tree, cover, figure, water in one picture, at noon, dusk, midnight) | one shader keeps a formula or a colour of its own |
| `night_is_dark_but_readable`, `dusk_at_the_valley_eye` (goldens; ridge edges above a bound, red without the moon) | night is black, or grey |
| `the_sea_does_not_glow_at_night` (golden, eye under water) | the haze keeps its day colour |
| `the_client_follows_the_servers_clock` (a client that joins at tick 100,000; no message for a second) | the tick is thrown away, or stands still between messages |
| `every_cell_obeys_its_own_line` (open cells, §4.1, random boxes) | a shift, a carry or an edge row is wrong |
| `the_solver_is_the_flood_fill` (a queue flood kept in the test) | the line and the solver share one mistake |
| `light_forgets_history` (1,000 random edits; equal to a world given the end state) | a removed torch leaves light behind |
| `neighbours_agree_on_shared_cells` (open cells) | the box is one cell too small |
| `light_is_the_rule_whatever_is_dug_and_built` (the rule of §4.1 applied cell by cell until nothing changes; in the air and on the land) | an edit, a cave, a tree, a lamp or the water is left out of a chunk's light |
| `what_is_skipped_is_decided_to_the_block` | a chunk is told dark or wholly lit a block too early, or solved for nothing |
| `a_cold_and_a_warm_cache_give_one_light`, `the_order_of_the_jobs_changes_no_vertex` (step 7: forward, backward, warm, and each node alone) | an edited chunk got into `FactsCache`; anything depends on order |
| `tops_are_the_highest_blocks_that_are_not_clear` (shafts through caves, what stands in them) | the walk down stops early, or misses an edit or the land between two |
| `a_roof_far_above_shades_and_a_hole_in_it_lights`, `tops_after_loading_are_the_tops_before` | `sky_tops` misses an edit, or never comes down |
| `an_edit_names_every_chunk_whose_light_changed`, `an_edit_of_the_land_...`, `a_hole_over_a_lake_names_the_chunks_under_its_water` (all chunks, before and after) | the reach is short, above all along a column |
| `an_edit_names_no_more_than_its_light_can_reach` (every place in a chunk) | the reach is long: jobs for nothing |
| `water_under_a_roof_and_stone_for_cobble_relight_nothing` | every flow relights 27 chunks |
| `a_relight_that_changes_nothing_uploads_nothing` (not built: step 7's relight is a plain re-mesh) | the hash misses or is never compared |
| `an_edit_survives_the_relight_that_replaces_its_job` (not built, and not needed while a relight is a plain re-mesh) | the block stays on the screen after it is broken |
| `an_edit_names_the_chunks_its_light_reaches` (app) | the game re-meshes only the chunks whose blocks an edit touches |
| `the_tile_is_the_tile_it_was` (derived against the old stored one, every vertex of nodes of four levels, latent risers and inserted vertices too) | a sign is wrong; a texture lies on its side |
| `every_shader_unpacks_what_the_cpu_packs` (extends the test beside `own_openness`) | one shader still reads the old bits |
| `without_light_and_in_the_open_a_mesh_is_the_mesh_it_was` (world), `a_level_of_daylight_is_four_fifths_of_the_brightness`, and every golden of open land, unblessed (the design's `full_light_is_todays_picture`) | the curve is not exactly 1 at 15; light splits a quad or turns a diagonal in the open |
| `a_tunnel_dims_a_level_a_block_from_its_mouth`, `every_corner_is_the_mean_of_the_open_cells_that_touch_it` (world, no GPU: a dug tunnel through two chunk borders; every corner round a pit and under a tree against the world's own light) | a corner reads a wrong cell, light comes through rock or round two walls, a node and its neighbour disagree on their border |
| `a_cave_is_dark_and_its_mouth_is_not` (four goldens of a dug tunnel), `a_dark_wall_takes_no_haze`, `a_house_is_lit_by_its_window` (two goldens: with the window, and bricked up) | light leaks through rock, or the haze lights the wall |
| `no_hour_shines_into_the_dark` (the ground, a wall to the west, one to the east, a ceiling and water, at five levels, at noon, dusk and midnight), `the_dark_has_nothing_of_a_low_sun_in_it` (every minute) | the dark is a share of the light on a face, or has a side; it is let into the open; a cave glows in the night, or is darker at its mouth than in its depth; water ignores its level |
| `coarse_light_is_near_a_solve` (coarse nodes **with caves**; a bound for too dark and one for too bright) | a term or a step width is wrong |
| `the_formula_is_its_three_lines` (random tops, water and roofs; and how many cells it asks for) | a term or the climb is off by one; a cell over its own ground asks round for nothing |
| `the_bed_is_one_brightness_near_and_far` | near and far count depth from another block |
| `a_level_swap_changes_no_light` (in `lod_consistency`; day, night, a wood, a cave mouth, a lake, **a house of placed blocks with a torch**). **Not built in step 7**: under the land the swap does change light (§6.2, as built). Over it, `every_corner_is_the_mean_of_the_open_cells_that_touch_it` holds every corner none of whose cells is under the bare land to turning into daylight (13,072 of them, round a pit and under a tree), and `a_tunnel_dims_a_level_a_block_from_its_mouth` does on a dug floor | the parent's light is missing where nothing morphs |
| `a_covered_face_shows_the_light_it_is_given`, `a_face_its_neighbour_covers_takes_the_light_it_is_told` (voxel), and the 454 corners of such faces in `every_corner_is_the_mean_of_the_open_cells_that_touch_it` (§6.1, as built) | a wall at the edge of what is loaded is black, or is asked of the wrong cell |
| `a_tree_is_the_same_tree_at_every_distance` (exists; now reads light) | a model's shade differs from its blocks' |
| `a_torch_lights_all_eight_chunks_that_meet_by_it` (world: every cell of a room round the corner, and every corner of its floor), `a_torch_taken_away_leaves_no_light` (every chunk whose light changed is named, both times), `a_torch_behind_rock_lights_nothing` | a chunk across an edge or a corner is dark; the light of a torch that is gone stays on the screen; light goes through a wall |
| `a_torch_fades_before_the_swap` (from past the band not one pixel is another than without a torch) | the light or the model pops at 128 blocks |
| `a_torch_goes_on_the_face_one_looks_at`, `a_torch_comes_off_when_its_block_goes`, `four_torches_from_coal_or_from_charcoal` (server, on the shipped assets) | a torch under a ceiling, in water or in place of another; one that hangs on nothing, or falls because the block beside it went; a click that spends one for nothing |
| `one_aims_past_a_torch_and_at_it`, `the_node_a_torch_stands_in_lists_it` (world) | a torch in a passage is in the way of every blow; a torch on the next chunk's wall is not drawn |
| `a_client_that_joins_later_stands_in_the_same_light` (app) | a torch from before one came is not told, and the room is dark for one player |
| `no_torch_in_sight_no_draw` (counts draws: none, behind the eye, in a node that is veiled or gone, in the hand) | everybody pays for torches; a torch stays when its node goes |
| `a_torch_lights_a_gallery`, `a_torch_in_a_house_lights_its_window`, `a_torch_in_a_mouth_is_seen_from_the_canyon`, `a_torch_is_the_same_in_the_hand_by_day_and_by_night` (five goldens) | the light is not warm, or is where it should not be; the model is a dark bar |
| `no_lamp_no_second_draw` (counts draws and pipelines at the gate's eyes) | everybody pays for lamps |
| `lava_glows_at_every_level` (levels 0 to 3 and the far kind, at midnight) | a volcano is black at night |
| `a_client_under_a_far_roof_sees_the_servers_tops` (enter; dig; **the roof goes while he is away**) | `SkyTop` is not sent, or only where it differs from the land |
| `a_furnace_that_burned_in_an_old_save_glows`, `a_furnace_keeps_its_goods_when_it_lights` | the block follows the event, not the state; swapping it drops what is in it |
| `the_skyline_is_the_ray_march`, `a_ridge_shades_at_dusk_not_at_noon` | the hull is wrong, or east and west are swapped |

New checks in `check-architecture.sh`, each with a fixture: a scene shader that works out a face's brightness without `face_light`; a second `struct Frame`; `sky_curve` written twice; a simulation crate that names `Sky` or `Lighting`.

## 11. Building it

```
render:        1 the hour ------ 11 sun, moon, stars -----------------.
sim:           2 calendar                                              |
voxel, world:  3 solver --- 5 tops and facts --- 8 tops far above      +--> 12 M3 session --> 13 mountains
voxel, render: 4 free the bits ------------+                           |
world:         6 coarse light (after 3) ---+--> 7 dark caves --> 9 lamps --> 10 torch --> 16 points of light
                                                      '--> 14 figures     '--> 15 lava
```

Each step is one PR and adds its rows to `BENCHMARKS.md`.

### 11.1 Two machines

| | One machine: what is drawn | The other: what is worked out |
|---|---|---|
| First | 1 the hour | 3 solver, then 5 tops and facts |
| Then | 4 free the bits | 6 coarse light, 2 calendar |
| Then | 7 dark caves | 8 tops far above, the torch's block, recipe and model |
| Then | 9 lamps, 10 torch | 11 sun, moon and stars (they meet in `scene.rs`: 11 lands second), 14 figures |

1 and 4 both change `mesh.wgsl` and `water.wgsl`, so they are not built at the same time. 2 changes one function of 1.

### 11.2 The steps

**Step 1. The hour.** *The first thing he sees. Nothing has to be there before it.*
- **Sees:** the day going by. Dusk, a dark blue night with moonlit ridges, dawn; near land, far land, water, trees and players together.
- **`crates/render/src/sky.rs`** (new): §7.1, with the table as `const DAY: [SkyRow; 8]`. `Lighting` gains `ambient_color` (`shade` since the land answers the sky); its unused field `time_of_day` goes.
- **Shaders:** §7.2. `frame.wgsl` (new), `face.wgsl`, `mesh`, `water`, `far`, `trees`, `far_trees`, `cover`, `figure`. `haze.rs` joins them. `render.rs`, `scene.rs`, `water.rs`, `aggregate.rs` follow.
- **`Renderer::set_hour(t: f32)`**: keeps `Sky::at(t)`; the frame's `Lighting` is that with the fog's range laid on top (`render.rs:2254`, where `..Default::default()` stands). Never called: `Lighting::default()`.
- **`crates/app/src/day.rs`** (new), until step 2 replaces it:

```rust
pub const DAY_TICKS: u64 = 180_000;          // 50 minutes, #367's default
/// Tick 0 is the end of the first morning's twilight, 04:30 (#367), not midnight.
pub const START_TICKS: u64 = 33_750;
/// `seconds`: how long a day takes; 3000 unless `--day-seconds` says otherwise.
pub fn share_of_day(tick: f64, seconds: f64) -> f32;   // (START_TICKS / DAY_TICKS + tick / 60 / seconds) mod 1
```

- **The client keeps the server's tick.** `game.rs:1183` throws `ServerMessage::Tick` away. Keep it, and run on by the frame's time until the next one.
- **Flags:** `--time <0..1 or HH:MM>` stops the clock there, in the window, `--screenshot` and `--bench`. `--day-seconds <n>` in the window: `120` shows a whole day in two minutes. Without `--time`, screenshots, benchmarks (one in the window too) and tests use `Lighting::default()`.
- **What stands and what changes in the tests:**
  - All goldens stand (they use the default, where the sum is today's) **except `three_players`**, since the figure takes the blocks' light, and its sides were lit from the wrong way round: their direction pointed into the body. The PR says so and shows both.
  - `lighting_default_matches…`, `face_light_is_the_mesh_shaders_lighting`, the four `rebuild_tests` and `the_dissolve_shader_is_mesh_wgsl_with_its_five_edits` stand; the first also pins the shade without a colour.
  - `mesh_pipeline_constants_carry…` keeps only what is still a constant; `the_water_shader_declares…` stands and both its lists shrink; `frame_uniform_packs…` grows by 16 bytes at the end; `the_far_terrain_and_the_voxels_are_lit_by_one_function` asks for
    `face_light(` in all seven shaders; `the_water_haze_goes_from…` keeps the two colours only: no shader reads the depth scale any more.
  - Test pictures that ask for a black sun to get a black world (`golden.rs:5518`) set the shade to zero too.
  - New: the first eight rows of §10.3.
- **Before it:** the three sentences of §7.1 in #368 and #366. **Beside it:** 2, 3, 5, 6.
- **Costs:** §10.1. Measure on a laptop: the gate before and after, and a walk with `--day-seconds 60`, p99 against a still hour. Pictures at 04:30, 10:04, 19:30 and midnight for the owner; they do not hold the PR (#368).

**Step 2. The calendar** (#367, unchanged). Sees: `/time set night`, a date that survives a restart. Files: `sim/src/{calendar,save,hash,lib}.rs`, `server/src/{lib,wire}.rs`, `day.rs` becomes a call. After: nothing; if 1 is not there, `/time` only tells the hour. Costs: 8 bytes a client on change. If the saved date raises `FORMAT_VERSION`, it takes the next free number on the day the pull request goes on (`PHASE3_ARCHITECTURE.md` §12.27.4: flowing water and the seasons raise it too).

**Step 3. The solver and the two block fields.** Sees: nothing. Files: `voxel/src/light.rs` (new), `voxel/src/registry.rs`, `assets/blocks/{water,oak_leaves}.ron`, the line in `ROADMAP.md`. Costs: nothing calls it.

**Step 4. Free the bits.** Sees: nothing, and that is the test: no golden moves.
- The tile from the position before the morph; positions in 8 bits; `ao` and `latent` moved; the light fields packed as full; `CoverVertex`'s own packer.
- Files: `voxel/src/{mesh,voxel,watertight,late_cover}.rs`, `render/src/trees.rs`, `shaders/{vertex_decode,mesh,water,cover}.wgsl`. After 1. Costs: 0 bytes. Useful alone: #371 gets room.
- What a test's hand-made mesh can no longer ask for: a tile of its own choosing (one texel drawn over a whole quad, a texture upside down) and a place past 255.
  A quad wider than that is fewer cells at a larger node scale; its texture is then a tile a cell.

**Step 5. Tops and facts.** Sees: nothing. `sky_tops`, `chunk_light`, `FactsCache`, `light_at`, `chunks_lit_by_edit`. Files: `world/src/light.rs` (new), `world/src/keep.rs` (the store of the canyons' records, now for both),
`world/src/world.rs` (the edits of a box of chunks), `world/src/worldgen/trees.rs` (how high a tree stands over a column). After 3. Costs: nothing calls it; `set_block` is not touched.

**Step 6. Light of the coarse levels.** Sees: nothing. `fall`, `side`, `coarse_sky`, and the test against a true solve. Files: `world/src/coarse_light.rs` (new). After 3.

**Step 7. Caves are dark.** *The biggest change to how the game feels.*
- Sees: dark caves at every distance, shade under trees and roofs, light falling in through a hole, deep water going dark.
- **First commit: count.** Light in `MaskCell`, and `geometry_census` on the game's own land: valley, pass, peak, a river, a canyon, a cave country, with a switch for the merge key. No GPU needed. More than +3%: §10.1's lever.
- Then corner light, the diagonal, `parent_sky` and the morph level on every vertex, §6.3's shader lines, the light in the tree models, the relight jobs.
- A level-0 job gives the chunk it generated, before the edits, to `FactsCache`. Without that the land is generated once for its blocks and once for its light.
  **Not built**: counted first, the whole of the light costs a level-0 job 1 to 11% with a cold cache (below), inside the 20% this would have bought room in.
- `parent_sky` asks for the tops of the level above as far as light goes: 484 cells two blocks wide round a level-0 chunk, of which its job knows a hundred. Worked out for one chunk alone they take 0.3 to 0.6 ms on
  ordinary land and 3.4 ms on a steep flank [M, GitHub's machine], more than the rest of the job. So they are kept as the land's tops are, a chunk column at a time: 64 cells, once for all who ask.
  **Not built**: §6.2's "as built" says what `parent_sky` is instead, and what that gives up.
- **The count, as built** [M, GitHub's Linux machine, `CENSUS_LIGHT=1 cargo run --release -p cubara-world --example geometry_census`: the 567 level-0 and 175 level-1 nodes round each place, light in the
  merge key against light out of it]:

  | Place | Quads, level 0 | Quads, level 1 | Job, level 0 (cold cache, warm) | Job, level 1 |
  |---|---|---|---|---|
  | valley | +1.6% | +0.7% | -3%, -7% | +10%, +10% |
  | pass | +1.1% | +1.2% | +4%, +3% | +8%, +8% |
  | peak | +1.2% | +0.6% | +11%, +5% | +14%, +13% |
  | river | +0.7% | +0.6% | +3%, +1% | +7%, +7% |
  | canyon | +0.8% | +0.9% | +2%, 0% | +2%, +2% |
  | cave country | +1.6% | +1.2% | +3%, +2% | +7%, +8% |

  Quads stay under the 3% at which §10.1's lever (merging on light in steps of two levels) would have been pulled, so light is in the merge key whole. Level 0 is inside its 20%. **Level 1 is over its 10% at
  the peak and on it in the valley**, on one run each on a shared machine whose runs differ by several percent (the valley's level 0 came out faster with light than without). What it pays for is the top of
  each of its cells, asked of the land a second time after the job made them for its blocks; handing the job's own tops to the light is the lever, and is not built.
- **Trees' models keep their own shade**, and no light is baked into them: a tree's blocks at level 0 turn to daylight over the band as the ground under them does (§6.2), which is the tree the model draws.
  §6.3's "Trees too" waits for the day the shade under a wood is wanted at every distance.
- **An edit's relight is a plain re-mesh**: the game names `chunks_lit_by_edit`'s chunks after `chunks_affected_by_edit`'s and each is meshed again and uploaded. §5.5's `shown_light` and its "unchanged" answer
  are not built, so nothing has to be sticky; what it would save is the upload of a chunk whose light an edit could have changed and did not.
- **The late cover is drawn in full daylight**, as it was: it lies on the tops of the land, which the level it covers for shows in daylight too.
- Files: `voxel/src/{voxel,parent,watertight,late_cover}.rs`, `world/src/mesh.rs`, `shaders/{light (new),mesh,water,cover,trees,far,far_trees}.wgsl`, `render/src/{trees,far_trees}.rs`, `app/src/{game,streaming,arena_capacity}.rs`.
- A flag `--light off` (level 15 everywhere, light out of the merge key) stays in the build, so one build can be measured against itself.
- After 4, 5, 6. Costs: §10.1 and §10.2; the arena must still hold the worst selection. Goldens with caves, trees or lakes change; the PR lists each and says why the new one is right.

**Step 8. Tops far above** (§9.1). Sees: a friend's roof 200 blocks up shades the ground below, on every screen. Files: `server/src/{lib,view,wire,join}.rs`, `app/src/game.rs`. After 5; seen after 7.

**Step 9. The furnace glows, and what glows shines.** Sees: warm light round a burning furnace, on walls and ground, at night and in a cave.
- §6.4: the lamp's pipeline, its list, `glow`. `cubara:furnace_lit` (13). For every furnace that ticks, the block follows `burning > 0`, so one that burned in an old save glows too. Its goods stay by position; it breaks and drops as a furnace.
  Lighting up is now an edit, so the world's hash moves: a replay with a furnace gets a new pinned hash, said in the PR.
- Files: `assets/blocks/furnace_lit.ron` and a texture, `server/src/lib.rs`, `render/src/{arena,scene,render}.rs`, `mesh.wgsl`, `water.wgsl`. After 7. Costs: 0 without a lamp; with one, a smooth value on the nodes it reaches.
- Built, in one pull request with step 10: §6.4, "As built".

**Step 10. The torch.** Sees: it in his hand and on the wall. `CAVE_FLOOR` goes to its last value in this PR.
- Level 14, not solid, on a floor or one of four walls: five ids. It falls when its support goes. Recipe: one coal or one charcoal above one stick gives four, as the classic game ([S: the classic game's wiki, page Torch]). Coal comes with #570. Charcoal is a log
  smelted in the furnace. This step takes charcoal, so it does not wait for #570: steps 7, 9 and 10 follow each other with nothing between them. Wood as the only fuel (`PHASE2` §7) is over since §12.22.6.
- Drawn as a small instanced model, since the packed vertex knows whole blocks only: `render/src/props.rs` (new). A level-0 job lists its torches.
- Files: those, `assets/{blocks,items,recipes,textures}`, `world/src/raycast.rs`, `server/src/lib.rs`. After 9; block, recipe and model can start any time. Costs: one draw, only with a torch in sight.
- Built: §9.6. By `render/src/{torch,floor}.rs` and not `props.rs`, which was made for the saplings in the meantime and draws in full daylight.

**Step 11. Sun, moon and stars** (§7.3). Files: `render/src/sky_pass.rs`, `shaders/sky.wgsl` (new), `scene.rs`. After 1, and built right behind it: a sky of one flat colour looked like a wall behind the hill. The gradient comes with it. Costs: quads only.

**Step 12. The M3 session** for the forms nobody can argue safe: a sky gradient, the horizon texture. §11.3.

**Step 13. Mountains throw shadows** (§8). Sees: the evening shadow crossing the valley. Files: `world/src/horizon.rs`, `app/src/horizon_stream.rs`, `render/src/horizon.rs` (new), the scene shaders. After 12.

**Step 14. Figures, items, the hand, and the haze under water, in local light** (§9.5, §9.2). Sees: a friend in a dark cave is dark. Files: `render/src/{figure,water}.rs`, `figure.wgsl`, `app/src/game.rs`. After 7; the lamp's value after 9.

**Step 15. Lava.** With whichever brings the block, the volcano or the fluid: `emits: 15`, `glow` at every level, far kind 13. After 9.

**Step 16. Points of light from afar** (§9.4). Files: `render/src/far_lamps.rs` (new), `app/src/game.rs`. After 10.

**Not a step here:** sharp shadows from the sun; they come with the mode in between, after step 10 (§1.1). `light_at` on the server, the day monsters or crops ask.

**Where one can stop:** after 1 and 2 there is a real night. After 7 caves are worth being afraid of. After 10 there is a reason to make light. Each is whole.

### 11.3 The M3, and the rules written before the numbers

A session on the M3 may measure whenever `CLAUDE.md`'s conditions hold: the machine idle, on mains, nothing compiled for five minutes, no agents. Nothing in steps 1 to 11 waits for it; the PR says "M3: not measured" and the row follows.

**First of all: `--bench gate` on plain `main`, at the new eyes and with `--old-eyes`.** Without it there is nothing to compare with.

Three runs of each side, taken in turns, all written down. **Loses** = the mean of three is lower by more than 0.5%, or an eye that held 1,000 no longer does.
Each step is compared with the commit just before it, or with its own switch. Never `main` of today with `main` of weeks ago: the land changes in between.

| Compare | Does not lose | Loses |
|---|---|---|
| Step 1 with the commit before it | keep it | the fallback of §7.2: constants from 512 fixed moments a day |
| Step 1: a dusk with `--day-seconds 120`, p99 against a still hour | keep it | it must be something else than light, since nothing is built: find it |
| Step 4 with the commit before it | keep it | stored tiles come back and light goes in a fifth word, measured in the same session. If that loses too: whichever loses less, and the report says so |
| Step 7, `--light on` with `off` | keep it | merge on light in steps of two levels; then no corner shade where all is dark (§12). If neither helps: the report, with what it costs, and the gate is the owner's |
| A sky gradient, and clouds | on | the sky's setting one lower at the qualities where it loses. *Done for the clouds at Low* (§7.4) |
| The horizon texture, read by all levels | build step 13 | try levels 2, 3 and the far land only; then one sample. If both lose: a setting, off on that machine |

An eye that is under the gate before light may not get lower, by the same 0.5%. Light does not repair it and must not hide it.
**If nobody can measure for weeks:** steps 1 to 11 and 14 to 16 go on; the gradient and step 13 wait.

## 12. Left out of the classic mode, and why

| Left out | Why |
|---|---|
| Light stored in chunks, saves or messages | 0.11 ms makes it again. A stored value can be stale |
| Queues that add and take away light | faster for one lamp, slower for a roof, and the source of light bugs. See a well-known open light engine's notes [S] |
| Coloured lamps | three times the solve and more broken merges. All lamps here are fire |
| No corner shade where all four corners are dark | -16.5% quads on one land with one kind of rock [M], but while caves stay readable the missing shade is seen. The second lever, not the first |
| A true solve for coarse cave mouths | a few pixels beyond 128 blocks for 26 more chunks a node |
| Lava's light on the slopes beyond level 0 | the lava itself shines; the glow round it is a few pixels |
| Shadow maps, soft shadow edges, bounced light, reflections, rays | each costs pixels: they are the other two modes (§1.1) |
| Glare, an eye that adapts, flickering torches | not asked, and each costs pixels |
| All chunks of one edit on one frame | a few milliseconds nobody sees |

## 13. Gaps filled

He left these open and asked for them to be filled logically. All PROVISIONAL. The rows can go into `PHASE3` §12.22.9 as they are.

| What he left open | What we build | Why | Where to change it |
|---|---|---|---|
| When | Day and night first, then caves, lamps, the torch, mountain shadows | He asked for the light engine; the first step shows something within a day | §11 |
| How the day looks | §7.1's table | His words on the night; #368's moon; pictures decide | `DAY` in `sky.rs` |
| How the sky looks | §7.3's colours: gold, red, rose and an hour of blue | He asked for something to look at up there, and named the skies of a well-known maker of open worlds | `AIR` in `air.rs` |
| Which clouds, and how many | Heaps and veils; some of a day's sky, now and then most of it; no rain | §7.4; he judges them by pictures | `COLOURS`, `Clouds::weather` in `clouds.rs`; the shape in `cloud_map.wgsl` |
| Clouds at Low quality | None: clouds from Medium up, clear below, until somebody chooses | The gate stands at Low with nothing to spare on the M3 (¹⁴³) | `SkyDetail::of` |
| Where the sun stands at noon | 73.3 degrees; today's light is 10:04 | The only even path through the sun he knows | `LEAN`, `RISE` in `sky.rs` |
| Length of a day | 50 minutes | The middle of his 40 to 60; #367 | `day_ticks` (`DAY_TICKS` until step 2) |
| The hour a new world starts | 04:30, first daylight | He starts with a whole day before him; #367 | `START_TICKS` |
| How dark a cave is without a lamp | Nearly black, by day and by night: one can tell that there is a wall | There is a torch to make; nothing out there may look like a lamp, and it should not feel welcome | `CAVE_FLOOR` in `sky.rs` |
| The colour of the dark | Grey on every side by day, the night's own blue by night | A sunset must not shine through a mountain | `dark` in `sky.rs` |
| How fast light fades | 0.8 a level on screen, 15 levels | The classic game | `sky_curve` in `light.wgsl` and its CPU twin |
| Deep water | One level darker a block, black at 15 | The classic game | `light: Dim` in `water.ron` |
| Strength of lamps | Torch 14, burning furnace 13, lava 15 | The classic game | `emits` in each block's file |
| Colour and strength of lamps | One warm colour: (2.32, 1.55, 0.80) on what they light, half as bright again as noon on level ground; (1.45, 1.04, 0.61) on the flame itself, as bright as noon | All lamps are fire. With noon's light a cave with a torch in it was still a dark place, and at two thirds of it more so; the shade is the warmer of two [M: all drawn]. A flame in that light is yellow and not orange | `LAMP_COLOUR` and `FLAME_COLOUR` in `lamp.wgsl` |
| What a torch is made of | One coal or charcoal and one stick give four | §12.22.6: coal is fuel; the classic game | `assets/recipes/torch.ron`, `torch_from_charcoal.ron` |
| Where charcoal comes from, and how long it burns | A log in the furnace, 200 ticks; as long as coal, 1,600 | The classic game; so that nobody has to find coal before he can make light | `assets/smelting/charcoal.ron`, `assets/items/charcoal.ron` |
| Where a torch stands | On the floor or a wall, in air; comes off without support | The classic game | `place_held_as` in `server/src/lib.rs` |
| What a torch looks like | A stick, a wrap of charred cloth, a flame of two boxes that stands still; no glow round it (§9.6) | Even light and no tricks | `PARTS` in `render/src/torch.rs`, `texture_art.rs` |
| The torch in the hand | Seen low on the right; gives no light until it is put down | The classic game; a light that walks is a relight each step | `in_hand` in `render/src/torch.rs` |
| How much a night takes off the sky's light, for rules | 11 levels | The classic game | `NIGHT_LOSS`, when a rule asks |
| Which shadows | In classic under things, mountains later; sharp ones in the other modes | *"op een gegeven moment"*; the M3's room | step 13, §1.1 |
| Lamps from afar | Yes, as points of light, last | A base at night is something to walk home to | step 16 |
| Lava from afar | Glows at every distance | His volcano is a dark mountain with lava | far kind 13 |
| Other worlds | A world may have no sky | §12.22.6: the code may not assume one world | `source_sky` |

## 14. Where this design is weakest

1. **Step 1 on the M3 is an argument, not a number.** Same inputs, less work a pixel. But paper has been wrong on that machine before. There is a rule for it.
2. **Quad counts come from made-up land**, and the two differ by a factor of four. Step 7 counts first.
3. **Under the land a level swap shows the coarse formula's error** (§6.2, as built): a cave floor far below the player may change by a level or more where level 0 ends, and nothing tests that it does not.
4. **The coarse formula** has no trees, and is wrong both ways inside bent cave mouths. `a_level_swap_changes_no_light` tests the swap, not the slope of the band.
5. **Nine bits for the seasons** are fewer than the thirteen #371 wanted.
6. **Rounded light.** Between two parent corners the blend can still be 11% too dark or 7% too bright, and 20% off in the worst corner [C]. The swap test holds that bound; nobody has seen it on a screen.
7. **Relight = remesh** is counted for running water, not tried. The fluid design should be laid beside §9.3 before either is built.
8. **The table's dusk colours** are written by reason, not by eye. The pictures of step 1 will change them.
