# Phase 3 — Architecture (started)

The design [`ROADMAP.md`](../ROADMAP.md)'s phase-3 blocks implement. Same role
[`PHASE1_ARCHITECTURE.md`](PHASE1_ARCHITECTURE.md) and
[`PHASE2_ARCHITECTURE.md`](PHASE2_ARCHITECTURE.md) play for phases 1 and 2: not
a summary of the block list — the decisions the block list executes, with the
reasons, so no issue has to re-open one.

## Scope of this document

This is a **start**, not the full design. It carries over only the decisions
that already span more than one block, recorded in [#337](../../issues/337)
(the phase-3 block plan, written 2026-11-10 from the phase 3 the owner designed
on 2026-11-09), before the first world block (3.1, water) lands. They are
engineering decisions inside his design, each made in the issue named with it;
what is his to decide is listed as open questions in #337, not settled here. Each later block's PR adds its
own section here, the same way phases 1 and 2 grew theirs one block at a time;
this file is not finished until block 3.10 closes.

The feature set itself — what worldgen contains, in what order — is
`ROADMAP.md`'s phase-3 section and
[`docs/PROPOSAL_CLIMATE.md`](PROPOSAL_CLIMATE.md); this document does not
repeat it. What follows is the engineering machinery every block is built on.

---

## §1 Sea level

```rust
/// Blocks 3.1+ (`crates/world`). Altitude for every climate, hydrology and
/// biome calculation is `y - SEA_LEVEL`, never raw `y` -- so a change to one
/// constant moves the whole world's water line consistently instead of
/// requiring every consumer to know where "sea" is.
pub const SEA_LEVEL: i32 = 20;
```

Decided in [#340](../../issues/340) (block 3.1b). Everywhere altitude matters —
the lapse rate, the tree line, snow lines, river mouths, biome bands — reads
`y - SEA_LEVEL`, not `y`, so the sea can only move by changing this one
constant.

## §2 The column record — one source, two consumers

**One function answers "what is here", read by the voxels and the far terrain
alike**, so the far terrain at 262 km can keep agreeing with what the voxels
draw underfoot ([`PROPOSAL_FAR_VIEW.md`](PROPOSAL_FAR_VIEW.md)'s join
requirement) without a second implementation (`ARCHITECTURE.md` Rule 5).

```rust
/// `crates/world`. The exact per-block answer, used by chunk generation.
fn column(x: i32, z: i32) -> Column;

/// The same column as a far-footprint mean at quality `q`, used by the far
/// terrain and by anything averaging over an area rather than a single block.
fn column_lod(x: i32, z: i32, q: Quality) -> Column;
```

Every world feature from block 3.1 onward — water, rivers, lakes, biomes,
seasons — is a field of `Column` or a pure function of one, never a second
code path that happens to agree today. Decided in
[#340](../../issues/340)/[#350](../../issues/350) (blocks 3.1b, 3.3b); the exact
field list grows with each block that adds one, recorded in that block's own
section below.

## §3 Purity and the cache rule

**Everything is a pure function of seed and position** (and tick, for
seasons) — the same keystone `PROPOSAL_CLIMATE.md` §2 states for climate,
extended to every later system. Consequences:

- A region cache (rivers, lakes, biomes) is an **accelerator only**. It may be
  empty, cold, or rebuilt from scratch on any machine, at any time, and the
  result must be bit-identical either way. A cache is never consulted for a
  decision a pure function could not also make; it exists purely so the
  decision is not re-paid on every read.
- The standing test shape this produces, wired per feature as it lands: **a
  cold-cache run and a cache warmed from far away agree, bit for bit.**
  `ROADMAP.md`'s exit gate item 2 ("no seams") is this property, measured.

Decided in [#353](../../issues/353)/[#354](../../issues/354) (blocks 3.4a,
3.4b), stated as the general rule here because 3.6's biome cache and 3.8's
seasonal cache both lean on it rather than re-deciding it.

## §4 Integer climate

**Climate, seasons and year anomalies are integers after one quantisation
step**, so every machine's gameplay decisions built on them — ice forming,
growth windows opening — agree exactly, with no float-rounding divergence
between a Windows runner and the M3.

This sits inside the wider float rule `PROPOSAL_LOD_TRANSITIONS.md` and
[#349](../../issues/349) already state for worldgen generally (floats only as
`+ − × /`, `sqrt`, `floor`; the architecture check extends to ban the rest) —
climate narrows it further: temperature, humidity and the year's anomaly are
computed once as floats from the noise fields, then quantised to integers at
the boundary, and every decision downstream of that boundary (does it snow
here this tick, is this the growing season) reads only the integer.

Decided in [#361](../../issues/361) (climate fields), carried into
[#370](../../issues/370)/[#372](../../issues/372) (seasonal windows, year
anomalies).

## §5 Seasonal windows

**A year is 64 steps, and a season is a window of them** — the
same numbers read by the simulation (ice, growth) and by the shader (the
seasonal look), so the two cannot disagree about what season it is.

The vertex format's 13 spare bits (`PHASE1_ARCHITECTURE.md` §5) carry the
season window directly; this is why a later per-vertex need — a climate tint
for grass, say — would cost a fourth vertex word rather than fitting in what
seasons leave over ([#337](../../issues/337) risk 7: "the vertex bit budget is
used up by seasons").

**The bit budget.** Opaque and water vertices are two disjoint meshes
(`NodeMesh { opaque, water }`, #341 decision 1), never the same vertex, so
the same bit range carries a different, non-conflicting meaning in each. As
built on the head block 3.1c ([#341](../../issues/341)) lands on:

| bits              | opaque-vertex owner                                                        | water-vertex owner                  | issue             |
|-------------------|-----------------------------------------------------------------------------|--------------------------------------|-------------------|
| word 0 bits 24–31 | `sky`, `parent_sky`: daylight, the face's own and the level above's, 4 each   | the same                             | #366              |
| word 1 bit 15     | `latent`: a riser with no height until the morph opens it                    | unused                               | #380              |
| word 1 bits 18–22 | `block_light` 4 and `glow`: lamps                                            | `block_light`                        | #366              |
| word 2 bits 16–17 | `corner_u`, `corner_v`: which corner of its quad this is (R1's shade)        | unused                               | #327              |
| word 2 bits 18–19 | `ao_width_log2`: the cell's width the shade is scaled by                     | `speed`, 0–3                         | #327 / `WATER_FLOW.md` L2 |
| word 2 bits 20–21 | `morph_level`: the level whose band moves this vertex                        | `drop_16ths` bits 0–1 (of bits 20–23)| #380 / #341 d2    |
| word 2 bits 22–23 | `morph_delta` bits 0–1 (of bits 22–31, signed, quarter blocks)              | `drop_16ths` bits 2–3                | #380 / #341 d2    |
| word 2 bits 24–27 | `morph_delta` bits 2–5                                                       | `flow_dir`, 0–13                     | #380 / #347 d2, `WATER_FLOW.md` L2 |
| word 2 bits 28–31 | `morph_delta` bits 6–9                                                       | unused                               | #380              |
| word 3            | the parent's `tex_layer` and light, the face's own, `rest_flip`              | `foam` 4, `shift_x` 5, `shift_z` 5, `sheet` 2, `run` or `lane` 4, `beside` 8, `thin` 4, from bit 0 up | §9.6 / `WATER_FLOW.md` 7.3 |

**Amended by the light by the block ([#366](../../issues/366)).** A vertex holds
no place on its tile any more: it follows from where the vertex is
(`LIGHT.md` §6.2). That gave the light its bits in words 0 and 1, moved `latent` to
bit 15 and left bits 23–31 of word 1 free. The whole table, with every bit in it, is
at `cubara_voxel::Vertex`, and `what_a_water_vertex_carries_does_not_overlap`
holds water's column.

**Amended in block 3.1c ([#341](../../issues/341)).** This table was written
on 2026-11-10 for the season window of [#371](../../issues/371): its kind in
word 1 bit 31, `on:6` in word 2 bits 20–25 and `len:6` in bits 26–31 of an
opaque vertex, "the 13 spare bits" named above. Before any of that was
built, the distance morph ([#380](../../issues/380); §9.6, §9.17) took all
thirteen, as the table now says (`Vertex::with_morph`, `Vertex::with_latent`;
`mesh.wgsl` reads them). Two things follow.

- **For #341: nothing breaks, but its decision 2 is out of date.** It says
  "opaque vertices keep these bits 0" of word 2 bits 20–23. They do not:
  those are an opaque vertex's `morph_level` and the low bits of its
  `morph_delta`. The drop is safe there all the same, for the reason the two
  columns exist: only a water vertex is ever given a drop
  (`Vertex::with_drop`, called by the water half of the mesher alone), a
  water vertex takes no part in the distance morph, and the two meshes go to
  two arenas and two shaders, each reading its own meaning.
  `the_drop_is_in_the_bits_an_opaque_vertex_morphs_with` pins that the two
  share the range on purpose, so a change to either field is seen. How a
  water face runs (`WATER_FLOW.md` §7.3) went the same way, into bits 18–19
  and 24–27 and into word 3, where an opaque vertex has its parent;
  `what_a_water_vertex_carries_does_not_overlap` holds the fields of a water
  vertex apart.
- **For #371: the season window has no home in word 2 any more.** The
  vertex has grown a fourth word since (the colour morph, §9.6), of which
  `mesh.wgsl` reads bits 0–29. Where the window goes is #371's to decide
  again; it is not decided here.

The ice window is a separate case, unchanged: the top water face's
`tex_layer` field (word 1, 12 bits — unused for water because water has one
texture, a pipeline constant: `water.wgsl`'s `water_layer`) carries it as
`on:6`/`len:6` instead (#371 decision 2). Opaque vertices keep using
`tex_layer` for its original purpose, the texture array layer.

Decided in [#370](../../issues/370)/[#371](../../issues/371) (blocks 3.8a,
3.8b).

## §6 Cost budgets per issue

**Every block that touches generation measures its own cost against a baseline
taken before the terrain changes**, so a regression is caught at the block
that caused it rather than discovered later as "gate item 0 or 1 went red,
somewhere".

- `--bench worldgen` (added in [#349](../../issues/349), block 3.3a): per-column,
  per-chunk and per-far-patch generation cost.
- `--bench gate` / `--bench flight`: the existing frame-level budgets
  (`ROADMAP.md` exit gate items 0 and 1), which every block's `BENCHMARKS.md`
  row is measured against.

A block that regresses either number reports the delta in its PR rather than
shipping silently faster-or-slower; `ARCHITECTURE.md` Rule 7 applies to
worldgen exactly as it does to rendering.

---

## Later blocks (filled in as each lands)

Each block's PR adds its own `## §N <block>` section here, as phases 1 and 2
did. Block 3.1 (water) is the next world block; 3.0c below is the engine
carry-over that lands before it.

## §7 3.0c — Camera-relative rendering

**Nothing absolute reaches the GPU.** Every position the renderer uploads is
relative to a *render anchor* (`crates/render/src/anchor.rs`), an integer
block `[i32; 3]` snapped to a 4,096-block grid, so what is drawn does not
depend on how far the eye is from the world origin. Decided in
[#379](../../issues/379); the test is the frame itself: a synthetic scene
rendered at the origin and again shifted by (2^20, 0, 2^20) is byte-identical
(`golden.rs`, `a_scene_moved_by_a_grid_multiple_renders_byte_identically`),
and with the anchor forced to the origin — `origin/main`'s arithmetic — 47%
of its pixels move.

Why this had to come before the continents (`ROADMAP.md` 3.0 (c),
`PROPOSAL_FAR_VIEW.md`): the simulation is exact (`FixedVec3`, `i64` in
1/65536 of a block) but an `f32` at 50,000 blocks steps in 1/256 of a block,
and phase 3 puts coasts an hour's walk away. Standing there, a block one
block from the eye jittered by several pixels.

The decisions, as built:

- **Integers subtract exactly.** Node origins (`NodeKey::world_origin`,
  carried as `[i32; 3]` through `NodeGeometry` → `MeshedNode` →
  `ChunkArena::insert`), far tile origins (`PatchKey::origin`, `[i64; 2]`)
  and the voxels' hole are integers; `origin - anchor` is an `i64`
  subtraction and then a small `f32`. The eye is `f64` (`CameraPose::eye:
  DVec3`, from `FixedVec3::to_f64`, which is exact); `eye - anchor` is under
  2,048 + 256 blocks, so its `f32` error is at most 1/4,096 of a block.
  `view_proj` is built from that difference. Streaming keeps its `[f32; 3]`
  eye: it is chunk-granular.
- **One space for drawing and culling** (Rule 5). Both arenas and the far
  terrain store a `NodeBox` — integer origin plus bounds local to it — and
  the CPU frustum, built from the same anchor-relative `view_proj`, tests
  the box re-expressed through the one function `NodeBox::relative_to`.
  `Frustum::eye` is therefore the relative eye, and `faces_facing`'s 0.05
  margin is meaningful again at any distance. The local bounds come from
  the mesher as such (`cubara_voxel::build_mesh_bounded` returns node-local
  bounds, `NodeGeometry::local_aabb`, `MeshedNode::local_aabb`): no
  absolute `f32` box is ever formed and subtracted from again, so the cull
  is as exact at 2^30 blocks as at the origin. Every frame hands the anchor
  it draws against to the one scene pass explicitly (`SceneFrame::anchor`),
  which checks it against the arena's, the far terrain's and the tree
  arena's in debug builds — the anchor is held in four places and this is
  what fails when they disagree.
- **The one buffer that stays absolute.** The far terrain's heights are
  absolute world heights (a rebase never touches them), so `far.wgsl` takes
  `Frame.anchor.y` off every vertex and `PlacedPatch::aabb` off every cull
  box. Found in review (B1) and by the gate's flight eye at y = 3,000, where
  the anchor's y is 4,096 and the far terrain drew a grid step too high;
  pinned by `a_scene_moved_up_a_grid_step_renders_byte_identically`.
- **Rebase rarely, and cheaply** (decision 2, amended after review finding
  F16). The anchor moves only when the eye is more than 2,304 blocks from
  it on some axis — `anchor::next_anchor`, a pure function with its own
  tests: a boundary wobble never rebases, a `/tp` rebases on its first
  frame. A rebase rewrites one `vec4` per resident node from a CPU mirror
  of the origins buffer in a single `write_buffer`, the far tiles' 16-byte
  records in one bounded 64 KiB write (not spread over frames: a tile drawn
  against the old anchor while the eye is measured from the new one would
  be 4,096 blocks off — the very thing the anchor prevents; and not
  deferred to each tile's next upload, which for the horizon may be
  minutes away), the culling boxes, and the frame uniform. **Tree instances
  are node-relative** (`TreeInstance` carries a position relative to its
  node plus the node's slot in `node_origins`; `trees.wgsl` adds the origin
  from the same storage buffer `mesh.wgsl` reads), so a rebase touches no
  instance. Between rebases the cost per frame is zero: the check is three
  subtractions, and the clock is only read on the frame that rebases. What
  node-relative instances cost instead: `TreeInstance` is 16 bytes rather
  than 12, `trees.wgsl` reads one `vec4` from `node_origins` per tree
  vertex, and the tree pipeline binds a third bind group — the arena's
  origins, shared with `mesh.wgsl`.
  `anchor::rebase_if_needed` is the one place a rebase touches everything;
  the window and `--bench` both call it. A tree instance indexes its node's
  slot, so the slot and the trees are freed together — also when an edit's
  re-insert frees the slot and then fails on a full arena
  (`ArenaSink::try_insert`; review finding S1, pinned by
  `a_failed_reinsert_takes_the_nodes_trees_with_its_freed_slot`). The
  arena's CPU mirror of `node_origins` is the truth for the buffer: #380's
  R6 lift of `node_origins[i].y` must live in `NodeSlot` and go through an
  arena method that `insert` and `rebase` both apply, never a
  `write_buffer` from outside. Measured by `Renderer::last_rebase` through
  the ignored `rebase_cost_report` in `tests/offscreen.rs`
  (`cargo test -p cubara-render --release --test offscreen -- --ignored
  --nocapture rebase_cost_report`): 781 resident nodes (216 with trees) plus
  the far terrain's full 4,096 patches rewritten in **0.09–0.10 ms** on a GTX
  1060 (0.13 µs per node, so about 0.25 ms at the gate's ~1,940 nodes),
  against the 1 ms the decision allows. The lead's quiet-machine `--bench
  gate` A/B is the number of record in `BENCHMARKS.md`.
- **Absolute height where a shader needs it** (decision 4). The frame
  uniform carries the anchor; `haze.wgsl` adds its `y` back to the relative
  eye for the extinction's absolute height. Fog distance is relative
  already.
- **Goldens unchanged** (decision 6). Near the origin the anchor is
  `(0, 0, 0)` and every subtraction is the identity; the 18 reference
  images rendered byte-identically before and after on the same machine.

Out of scope, as the issue says: far terrain *generation* at huge
coordinates (worldgen noise precision) is its own question if it shows;
physics and the network were already fixed-point.

did. Block 3.1 (water) is next.

## §8 The world snapshot a mesh job holds (block 3.0c, [#387](../../issues/387))

An engine carry-over from the critical review of 2026-11-10 (F4), landed
before [#346](../../issues/346) because the flood step there would have paid
for it on every tick.

**What was wrong.** `World` was `derive(Clone)` and owned every edit; a mesh
job held an `Arc<World>`; `Server::tick_sim_all` and the client's `predict`
call `Arc::make_mut(&mut world)` every tick. While a job was in flight the
`Arc` was shared, so the tick copied every edit ever made. Measured
(`--bench edits`, 10,000 edits, a job requested every tick, as streaming
does while the player moves): 60 clones/s, 8.4 MB/s, the tick 7–8× the
empty world's.

**The design, binding on what follows.**

1. A mesh job holds a **`WorldSnapshot`** (`World::snapshot()`): the seed and
   the edit overlay by reference. Not block entities, not chunk states, not
   the `FluidQueue` #346 adds -- nothing that meshes reads them. One
   snapshot per request batch (`NodeStreaming::follow_visibility`,
   `invalidate`), shared by its jobs.
2. **Edits are filed by region and by chunk behind `Arc`s** (`EditMap`:
   save/load's 32-chunk region as the key, each region a `BTreeMap` of its
   edited chunks, each chunk's edits a sorted list; every region and every
   chunk behind its own `Arc`). `set_block` does `Arc::make_mut` on the outer
   map, on the one region and on the one chunk it lands in. So an edit while a
   snapshot is held copies one entry per edited region, one per edited chunk of
   that region, and that chunk's edits, never the whole set; with no snapshot
   held it copies nothing. (Until flowing water a region's edits were one map.
   One flood puts 100,000 of them in a region, and each step of the water
   copied them all: `docs/WATER_FLOW.md` §6.5.)
3. `World` **derefs to** `WorldSnapshot`: every read of terrain and edits is
   the snapshot's, once (Rule 5). `World` adds what only the simulation owns.
4. **Nothing holds an `Arc<World>` across a tick.** `World::clone_generation`
   counts the clones; `--bench flight`, `--bench walk` and `--bench edits`
   print them, and `crates/server/tests/mesh_snapshot.rs` asserts the tick
   leaves every region map's pointer where it was.

**For #346.** The `FluidQueue` lives on `World` beside the edits (its decision
1 is unchanged) but is not part of `WorldSnapshot`, so a held mesh snapshot
never copies it; a flood step edits through `set_block` and so touches only
its own chunks' edits. #346's PR kept `a_held_mesh_snapshot_does_not_make_the_tick_clone_the_edits`
green and added its own variant with the queue populated
(`a_held_mesh_snapshot_does_not_make_the_tick_clone_a_flood`).

Iteration order over the edits is still total and fixed by the contents
(Rule 1) -- regions ascending, chunks within each, cells within each -- but no
longer plain position order; nothing depended on that (`dirty_chunks` sorts, the hash
reads chunks, a client applies a snapshot's edits in any order), and the
cross-platform fixture hashes are unchanged.

## §9 Render consistency: one ground for every level (block 3.0b, [#423](../../issues/423))

> **Since 2026-12-30:** §13 replaces parts of this section, block by block (3.0f1 and 3.0f3 to
> 3.0f6). The PR of such a block marks here what it replaced; until then this section describes
> the code.

The owner's play-test of 2026-11-14: approaching a mountain, it changes --
*"from afar it is mostly stone; right in front of it, much more grass"*, and
*"the shape of the mountain is really different"*. Three renderers draw the
same ground (level-0 blocks, the coarse voxel levels 1-3, the far terrain),
and each derived it its own way. This section is the audit of those ways,
the measurement that defines "the same ground", and the one rule that
replaces them. Written with PR 1 (the harness and the API, no behaviour
change); PR 2 (the voxels on the rule) and #422 (the far terrain on it) add
their measured results below.

### 9.1 Audit: how each representation derived the ground (main at `4fe57c4`)

| | height and shape | material per face | light, AO, texture |
|---|---|---|---|
| **Level 0** (`WorldGen::block_at`, `Chunk`, `mesh.wgsl`) | `surface_height(x, z)` per column | by depth below **that column's** surface: grass, `SOIL_DEPTH` of soil, stone (`material_at`) | `face_light` per face; AO baked per block corner (`face_ao`); one tile per block |
| **Voxel levels 1-3** (`generate_aniso`, same mesher and shader) | `cell_surface_height`: the mean of four columns of the cell, rounded down; at level 3 rounded again to rows of 4 | `material_at` by depth below the **cell's** surface at the row's own `y` (`probe`), the top cell forced to grass (`top_cell`, #296) | the same light; top-face AO scaled by the cell's width (R1c), wall AO not; one tile per cell, so stretched 2^L times |
| **Far terrain** (`far::generate`, `aggregate.rs`, `far.wgsl`) | per vertex, the mean of up to 4 x 4 columns over a quad-wide square; drawn smooth | per vertex: `riser_colour` of the **smoothed** gradient across two quads -- a staircase model, layered by depth below each step | `face_light`, weighted by `visible_weights`; **no AO**; mean colours, no texture |

Every divergence that follows from that table:

1. **Height.** A coarse cell's top is a mean of four samples, the far
   terrain's a mean of sixteen: neither is level 0's, and both sit under
   every peak and ridge. Level 3 rounds its mean to rows of four as well.
2. **Riser material (the owner's stone).** A cell `w` blocks wide on a slope
   of `s` meets its neighbour at one riser `w * s` tall, and wears soil and
   stone below its first block by the *riser's* depth. Level 0 covers the
   same slope with `w` risers of `s`, each the grass side of its own column.
   The far terrain has the opposite error: its smoothed gradient is below
   the block-scale one (`E|grad h| >= |grad E[h]|`), so it shows no stone
   short of a mean slope of 4.
3. **Riser area.** Coarse levels and the far terrain draw less riser than
   level 0 (bumps inside a cell or under a quad vanish).
4. **Top-face AO.** On a slope every level-0 top carries the shade of the
   step above it. A coarse top's shade is scaled away with the cell's width
   (right for one cliff, wrong for a staircase of `w` steps), and the far
   terrain has none. This is the largest colour difference on any slope.
5. **Wall AO.** A level-0 riser is shaded at its foot, every block of a
   staircase; a coarse riser once, at the foot of the whole wall.
6. **Texture scale.** One tile per cell rather than per block. The mean
   colour is the same; the pattern is 2^L times larger (#380 found this and
   the AO to be most of what changes land-to-land at a swap).
7. **Caves.** Level 0 carves them at every depth and through the surface; a
   coarse cell was cave by a vote -- at levels 1 and 2 the noise at one of
   its blocks, at level 3 most of eight samples near its middle -- and only
   within `DISTANT_CAVE_DEPTH` of the surface; the far terrain has none. So
   a level could open a pit over ground the next finer level drew whole.
   PR 1 left it as it was (PHASE1 §8.6) and the harness counts it apart from
   the rest; PR 2 makes coarse caves nest (§9.4).
8. **Trees** stand on `drawn_top` of their own column, not on the cell that
   draws the ground under them (R2's recorded risk).

### 9.2 The definition: `crates/render/tests/lod_consistency`

"Consistent" is a measurement, GPU-free, over a **seeded** set of 64-block
footprints -- ten each of rolling hills, gentle grassy slopes (the owner's
case), steep mountain faces and cliffs, drawn by a printed seed, not picked:

- **Voxels** are measured from the real thing: the node the game generates
  and the quads the game's mesher makes of it, each quad its texture's mean
  colour, lit by `aggregate::face_light` and darkened by its own baked AO
  through `aggregate::ao_fraction` -- the shader's CPU twins. Only what the
  sky can see is counted (a top that is the highest in its column, a side
  whose front cell is above that column's top), each level judged against
  its own drawn tops. `level_0_draws_its_surface` holds that walk to a
  block-by-block count of the world, exactly.
- **The far terrain** is measured from what `far.wgsl`'s `shade` says is
  there: one unit of top per unit of ground, `|g|` of riser along each axis,
  coloured by `riser_colour`, the gradient taken as the shader takes it.
- Per representation, against level 0 over the same footprint: **shape**
  (the drawn top over each column, the skyline, the peak, in blocks; level
  0 is the height field `surface_height + 1`; a voxel level is compared
  over the columns of its surface term, below), **T3** (the area-weighted
  lit colour per face direction, /255 in linear light as T3 has been
  measured since R1c), and **the stone share** per direction.

- **The reference is the surface; caves are a separate term** (review of
  #428, finding B1). What the sky sees is split on level 0's own columns:
  the *surface* term is the faces over ground whose level-0 columns all
  stand at the height field, and the *cave* term is the faces of, or
  facing, ground where a cave has carved a column's top away (the floor of
  a cave mouth and the walls it bares). **Every level is held to the
  surface term, and only to it.** The cave term is reported and never
  asserted, because the levels differ there by design: level 0 draws every
  cave mouth, a coarse cell is cave only where all of its ground is
  (§9.4; by a vote, when this was first written) and only within
  `DISTANT_CAVE_DEPTH` of the surface, the far terrain draws none. A cave
  mouth is detail. It is 4 to 12% of level 0's sky-visible area and about
  half stone, so counted in with the surface it made a steep slope look
  4.0% stone where its surface is 0.1%. (Since §9.9 a pit is ground at
  every level: a cell over one sinks by its share of it. The split stands
  -- the harness's colours and shapes are still held on the surface term
  -- and what a level draws of the pits is held by `pit_study.rs`: the
  air, the pits shown, the nodes themselves.)
- **A column is carved where level 0 is not the height field**: its drawn
  top is not `surface_height + 1`, or a block of a side that a lower
  neighbour bares is missing (a cave under an intact top). Everywhere else
  level 0's faces *are* the height field's, face for face and layer for
  layer, and `level_0_draws_its_surface` asserts exactly that from
  `surface_height` and `ground_layer` alone.
- **Both sides of a comparison cover the same ground** (second review,
  point 1). A cell or a far quad with one carved column under it goes to
  the cave term whole, so wider cells leave more ground out (steep: 6% of
  level 0's area, 23% of level 3's). Level 0 is therefore measured again
  for each comparison, **split on the cells of the level it is compared
  with** (`Drawn::measure`'s `mask`), and the shape of a voxel level is
  taken over the same columns (`Shape::over`).
  `both_sides_of_a_comparison_cover_the_same_ground` holds the two sides to
  the same count of columns. It moved the pooled numbers by at most 0.1/255
  and 0.1 point of stone share; the shape rows moved more (a cave under a
  footprint's peak had been read as a lost peak, at level 0 too).
- **Exactly the same ground for the tops; not quite for the sides** (third
  review of #428, S3). A side face goes to the cave term when the mask cell
  of its own column *or of the column in front* is carved. A level's riser
  always stands between two cells, so it needs both whole; level 0, split
  on the same mask, keeps every riser between two columns of *one* whole
  cell. Where a whole cell has a carved neighbour, level 0 keeps the
  staircase inside it and the level loses the one riser that stands for
  it. The tops are not touched (`compare` holds the two sides to the same
  count of them). The side *area* is: on steep ground level 3 showed x0.75
  of level 0's side area on the surface term where over every face it
  showed x0.81 (level 2: x0.89 against x0.92; measured on the first version
  of PR 2). So the report's `area / level 0's` column understates a level's
  risers by six to eight percent at level 3 and three to four at level 2.
  T3 is a mean colour and hardly moves with it. **Riser area is reported
  and not bounded, and must not be bounded with that ratio as it stands.**
- **Per footprint, not only pooled** (finding B3): every comparison is made
  footprint by footprint, the report prints the worst single footprint
  beside each pooled number, and the assertions hold the worst footprint.
- **A direction is ranked by level 0, and a level that lacks it fails**
  (second review, point 3). A direction of a footprint is held to a
  tolerance when level 0 has at least twice the area a colour is taken
  from; a level with under that area there is `Missing`, which no tolerance
  admits. The area is sixteen of the level's own cell faces and never under
  64 square blocks: 64 at levels 0 to 2, 512 at level 3, whose cell side is
  8 x 4 (all chosen, not derived; a colour from two faces is two samples).

`consistency_report` (ignored; `cargo test -p cubara-render --test
lod_consistency -- --ignored --nocapture consistency_report`) prints all of
it. **Before** (main at `4fe57c4`; the surface term, pooled over ten
footprints a kind, with the worst single footprint in brackets):

| steep mountain | L1 | L2 | L3 | far, quad 8 |
|---|---|---|---|---|
| stone share of side faces (level 0: 0.1%) | 6.6% | 30.3% | 39.8% | 0.0% |
| T3, tops (+Y), /255 | 6.9 (7.9) | 11.3 (12.6) | 14.1 (15.1) | 16.5 (18.0) |
| T3, worst side direction, /255 | 2.0 (4.3) | 8.1 (13.9) | 10.4 (15.7) | 4.4 (6.2) |
| peak, blocks | -1.1 | -3.0 | -6.1 | -3.9 |
| skyline, mean, blocks | -0.9 | -2.0 | -3.8 | -2.7 |

| | L1 | L2 | L3 |
|---|---|---|---|
| stone share of sides, cliffs (level 0: 0.7%) | 11.2% | 37.7% | 47.1% |
| stone share of sides, gentle slope (level 0: 0.0%) | 0.0% | 4.0% | 9.5% |
| T3 tops, gentle slope | 2.5 (4.5) | 5.3 (8.2) | 8.0 (10.7) |
| T3 tops, rolling hills | 0.26 (0.4) | 1.2 (1.5) | 3.6 (4.0) |

The cave term, for the record (share of each level's sky-visible area on or
beside carved ground, steep mountain): level 0 6.1%, L1 8.2%, L2 12.9%, L3
23.3% -- it grows with the cell, since one carved column puts its whole cell
there -- and 61% of level 0's cave side faces are stone.

On the rolling hills level 1 was within 2/255 in every direction of every
single footprint (worst 0.59); that was the one thing the harness could
assert of main's coarse levels
(`level_1_matches_level_0_on_the_rolling_hills`). R1c's own T3
(`t3_coarse_ao.rs`) passed because it sampled around the origin, which
`MOUNTAIN_SEED_MIX` keeps in the hills; PR 2 removes it, since it worked
R1c's shade out for itself and the harness measures what the mesher made.

**The measurement is itself seen to fail** (finding B2): non-ignored tests
go red when the level-0 reference is swapped for a coarse level, when every
face is lit as a top (`level_0_draws_its_surface`), when a far row's riser
direction is swapped or its tops are shifted
(`the_far_rows_follow_the_ground`), and when a level-3 node's side area
forgets its rows are four blocks tall or its top is placed as if they were
one (`a_level_3_node_is_measured_in_blocks`, a node made by hand).

### 9.3 The rule

**One pure column function, and every level derives its ground from it**
(Rule 5; #423 decisions 1, 2). All in `cubara_world::WorldGen`:

```rust
/// The height field: the y of a column's surface block, before caves.
pub fn surface_height(&self, x: i32, z: i32) -> i32;

/// The column function, and level 0 itself: the y of the highest block of
/// ground the sky sees in a column -- its surface block, or the floor of
/// the pit a cave has opened there (§9.9). `column` gives both.
pub fn column_top(&self, x: i32, z: i32) -> i32;
pub fn column(&self, x: i32, z: i32) -> GroundColumn; // { surface, top }

/// What a column is made of `depth` blocks below ITS OWN surface.
pub fn ground_layer(depth: i32) -> GroundLayer; // Surface | Soil | Stone

/// A cell's drawn top block over the columns [x0, x0 + w) x [z0, z0 + w):
/// the MEAN of their column_top, rounded to the nearest block (a half
/// to the even one) -- and, where the cell holds a summit (the first
/// highest column of the nine cells around it is one of its own), the
/// highest MEAN OF ITS FOUR HALF-WIDTH CELLS. cell_top(x, z, 1) is
/// column_top(x, z).
pub fn cell_top(&self, x0: i32, z0: i32, w: i32) -> i32;

/// The same over an n x n grid of the cell's columns, centred in the cell,
/// the nine cells around each sampled on its own grid: the single
/// implementation (cell_top is this at n = w).
pub fn cell_top_sampled(&self, x0: i32, z0: i32, w: i32, n: i32) -> i32;

/// What level 0 shows over a square: riser area per direction and layer,
/// and how open (un-occluded) its tops and risers are.
pub fn ground_faces(&self, x0: i32, z0: i32, w: i32, n: i32) -> GroundFaces;
```

- **Height: the mean of the covered columns, to the block, with summits
  lifted; at every level.** A coarse cell's top, a far quad's top and a
  level-0 column's top are `cell_top` at three widths. **A column stands
  where the sky sees it** (`column_top`): at its surface block, or, where
  a cave has carved that away, at the floor of the pit -- so a pit is
  ground like any other, and a cell over one sinks by the share of its
  columns that are pit times their depth. (Until §9.9 the mean was of the
  *surfaces*, and a pit showed only where a cave had carved every column
  of a cell: it appeared out of flat grass on the way in. §9.9 has the
  study that chose this.) The mean is rounded to the nearest block, a
  half to the even one, so that rounding lifts nothing. A cell that **holds a summit** -- the first highest column (`z`,
  then `x`) of the nine cells around it is one of its own -- stands at the
  **highest mean of the four half-width cells it splits into** instead
  (the summit study below; until then it stood at that highest column).
  The reasons, in §9.4's study and the summit study:
  - a swap replaces a cell by the four finer cells under it, so what
    changes on screen is the coarser top minus the finer ones. Under the
    mean that difference has no direction: as many columns stand above
    the coarser cell as below it, and a slope neither sinks nor rises as a
    ring edge passes over it;
  - the mean alone lowers what stands out, and a peak would grow back
    edge by edge: six blocks under level 0 at level 3 on steep ground;
  - the highest column keeps a peak exactly but turns one high column
    into a tower the cell's width, and a crest into a row of them (the
    lead's mountain zoom test, 2026-11-21: "pillars and spires along the
    crests" at level 3 that level 1 does not show). The mean of the
    highest half-width cell is what the next finer level would draw there
    by the mean alone, so a coarse summit is never more than twice as wide
    as ground that really stands that high -- at level 1 its halves are
    single columns and it stands at the highest column, as before -- and a
    peak erodes a step per level instead of jumping from its column to
    the whole cell (`a_lone_high_column_raises_no_tower`,
    `a_coarse_crest_grows_few_towers`,
    `the_owners_mountain_keeps_its_peak`).

  **Decision 1 of #423 named the max.** PR 2 was first built on it and its
  review measured what it does: every slope stands higher the coarser the
  level and sinks 7 to 9 pixels at each ring edge on the way in. The max is
  not what is built; the study and the reason are in §9.4, and the lead
  asked for the rule to be chosen by that measurement (2026-11-20). The
  issue was never amended: the choice is the owner's, and §9.14 measures
  both rules side by side, the max behind one build switch
  (`top-rule-max`, `cubara_world::TopRule`).

  **The tops do not nest as the max's did.** Nothing may assume a coarser
  level stands at or above a finer one: `border_samples` asks every
  neighbour it could have what it draws, and that is what keeps the seams
  closed. Nor may anything assume a coarser level shows every opening a
  finer one does: the visibility search did, of a node that had just
  split, and that was a hole (§9.5).

  **Level 3 stores rows of four blocks and is drawn to the block all the
  same** (PR 2, §9.4): the row that holds a column's top is cut off at it.
  PR 1 gave `cell_top` a row height and rounded to it, because level 3 drew
  its rows whole: -1, +2, +1 or 0 blocks off by the top's height mod 4, so
  on a plain at 1 mod 4 level 3 stood two blocks above level 2, a wall
  ringing the player 512 blocks out (the lead's audit, 2026-11-20). The
  parameter is gone with the rounding.
- **Material: by depth below each column's own surface.** `ground_layer` is
  the only depth rule; `material_at` reads it. A coarse cell wears the
  layer of one of the level-0 side faces its columns show at its rows --
  a column shows one at every row above a neighbour's top and at or under
  its own, the wall of a pit among them (§9.9), each made of
  `ground_layer` at its depth below its **own** column's surface --
  picked by a hash of the cell's position, so a gentle slope's
  coarse riser is grass side nearly row after row, and stone shows where a
  covered column really stands more than `1 + SOIL_DEPTH` blocks proud
  (PR 2, §9.4). A far wall, which cannot band, takes the mix
  `ground_faces(..).sides[d]` gives for its quad's footprint (#422).
- **Light: level 0's openness.** `ground_faces` carries how open level 0's
  tops and risers are, from the mesher's own corner rule
  (`cubara_voxel::face_ao_of`, which `face_ao` now delegates to), so a
  representation with no blocks to occlude each other can still be lit
  `ao_floor + (1 - ao_floor) * open`, as `mesh.wgsl` lights a block.
- **`ground_faces` is held to the real mesher**:
  `ground_faces_are_what_the_level_0_mesher_draws` counts the game's level-0
  quads over the same square and requires every count equal -- tops, and
  riser area per direction and layer -- wherever no cave touches the
  surface. (Since §9.9 it counts the columns' tops, so a pit's walls and
  the risers of its floor are in it, stone under the soil: what a far wall
  beside a sunk quad is mixed from.) **The openness is exact** (to the
  rounding of a mean, 1e-4, on tops and on every riser direction): since
  #430 the mesher shades a face by the blocks across a chunk's border as it
  does inside it (the border's neighbour is `cubara_world::mesh::
  NeighbourBlocks`, the one place that says what lies beside a node), so
  the height field's openness is the mesher's with no chunk-edge case. Before
  #430 the mesher left the next chunk out -- a face at a chunk's edge, or
  whose air side was in the chunk above, came out more open than the height
  field says (up to 0.06 on tops, 0.11 on a direction's risers, about 2/255
  on a grass top) -- and the test had to model that blindness to hold the two
  together. An edit now dirties the chunks diagonal to its block as well
  (`chunks_affected_by_edit`: up to eight at a corner), since a corner
  reads the blocks around it.

**The far-terrain interface** (#422 calls these; nothing else decides a far
quad's height or a far face's colour):

- quad top face = `cell_top_sampled(x0, z0, q, n) + 1` (`far::quad_top`,
  the one place a quad's height is decided), with `n = q` up to 8 blocks and
  `n = 4` above. At `q = 8` a far quad and a level-3 cell cover the same 64
  columns and get the same number, so the 1,024 m join is exact (both are on
  the 8-block grid) -- and there is no row height left to get wrong.
- above 8 blocks the exact form costs `q^2` heights a quad (and a look at
  the quads around one that might hold a summit), so the far terrain calls
  `cell_top_sampled` with `n = 4`: the same rule over 4 x 4 columns centred
  in the quad (a summit at the highest mean of the grid's four 2 x 2
  quarters). Its mean is a sample of the quad's, it can miss a peak
  narrower than the spacing, and its summits do not nest (a quad half as
  wide looks at columns its parent skips); the harness's `stepped` rows
  measure it per quad width, below, and §9.8 measures it against level 0.
- wall colour facing direction `d` = the `Materials` mixed by
  `ground_faces(x0, z0, q, n).sides[d]`, times the openness. Not
  `riser_colour` of the wall's own height, which is divergence 2 again.
  `d` is the way the wall faces, and the wall stands for the ground from the
  middle of the higher quad to the middle of the lower: it shows level 0's
  risers facing `d` of **both** quads' footprints, each by how much of them
  there is (`Risers::stand_wall` in `far.rs`, the one place). By the higher
  quad alone, the lip of a cliff, a meadow with steps of one block, dressed
  the whole drop in turf. A wall gets no rock for its quad's fall besides:
  the sampled risers hold the cliffs, and that line drew smooth mountains up to
  a sixth stone from afar. A neighbour in water does not count. The quads in the ring round a patch are sampled as their own patch
  samples them, and only where the wall beside them has a height.
- top colour = what a voxel cell's top wears over the same columns
  (`top_layer(x0, z0, q, n, top)`, the far terrain's form of `top_block`;
  §9.6, §9.8): `Materials.top`, or the soil or stone of a pit's floor,
  times `top_open`.

**What the rule does to the shape, per cell width** -- measured, not guessed
(`stepped_top_rule_report`; drawn minus level 0 on steep ground, mean over
columns, with the highest column -- the first version of #423 -- beside it):

| cell width | `cell_top` | `cell_top_sampled`, `n = 4` | the highest column | `cell_top` with a summit at its highest column (#432) |
|---|---|---|---|---|
| 2 (level 1) | +0.01 | | +1.2 | +0.01 |
| 4 (level 2) | +0.02 | | +3.5 | +0.02 |
| 8 (level 3, far join) | +0.06 | +0.09 | +8.0 | +0.09 |
| 16 | +0.3 | +0.3 | +16.6 | +0.6 |
| 32 | +2.0 | +1.4 | +30.9 | +3.8 |
| 64 | +11.4 | +10.2 | +50.1 | +24.7 |

Up to 8 blocks the ground stands where level 0's does, to a tenth of a
block. **Past 16 blocks the summits take over**: one cell in nine is the
highest of its nine at any width, and a cell 64 blocks wide that holds a
summit stands at the mean of its highest 32-block half, which on steep
ground lifts the columns 11 blocks over level 0 in the mean (25 when it
stood at its highest column). That is the max's swelling again, in fewer
cells. Whether a far
quad that wide should keep its summit, or stand at its mean, was #422's to
measure with these rows (§9.8: it keeps the rule); the voxel levels stop at 8.

**How high a summit stands: the summit study** (2026-11-21, after #432).
#432 stood a summit at its highest column. The lead's mountain zoom test
(the far view cropped and enlarged against the near view) found "tall
vertical pillars and spires along the crests" at level 3, 700 blocks out,
that level 1 at 220 does not show: one high column at level 0 is a needle
one block wide, and the cell that holds it drew a tower the cell's width.
The candidates were each worked out from the height field alone (the
default seed, 1,792 x 1,792 columns around the owner's mountain at about
(-3072, -3232), its peak 239), and the best of them through the study of
§9.4 as well:

- **towers**: cells standing at least their own width above all four cells
  beside them -- a block as tall as it is wide, or taller, standing alone;
- **summit loss**: over the cells that hold a summit standing above their
  mean, the highest column minus the drawn top, mean / most;
- **the owner's peak**: the highest drawn top minus level 0's;
- **step**: how far a column's drawn top moves from one width to the next
  (what a ring swap changes, and what a height morph has to slide). Its
  50th and 95th percentiles are 0 / 1, 0 / 2, 1 / 4 and 1 / 8 blocks from
  width 1 to 2, 2 to 4, 4 to 8 and 8 to 16 under *every* rule: slopes set
  them, not summits. The largest is what a rule decides;
- **tip rise**: at each level-3 summit's highest column, the most its drawn
  top rises at one swap on the way in (the highest column never moves);
- **steep footprints**: §9.4's study, the summit at levels 1 / 2 / 3 against
  level 0 in blocks, and the outline's mean change at the 160 / 288 /
  512-block edges in pixels at 1080 rows.

| summit stands at | towers, w = 2 / 4 / 8 / 16 | summit loss, w = 4; 8; 16 | owner's peak, w = 2 / 4 / 8 / 16 | largest step, 1→2 / 2→4 / 4→8 / 8→16 | tip rise, most | steep: summit L1 / L2 / L3 | steep: outline, px |
|---|---|---|---|---|---|---|---|
| its highest column (#432) | 170 / 87 / 53 / 34 | 0 | 0 / 0 / 0 / 0 | 5 / 14 / 28 / 56 | 0 | 0 / 0 / 0 | -0.9 / -0.8 / -0.8 |
| its mean (no summit) | 34 / 4 / 3 / 1 | 1.4/8; 2.3/16; 4.9/35 | -1 / -2 / -4 / -12 | 4 / 7 / 13 / 22 | 11 | -0.8 / -2.0 / -6.0 | -1.6 / -1.7 / -2.3 |
| highest, lift capped at w/2 | 134 / 43 / 18 / 10 | 0.2/6; 0.5/12; 1.3/27 | 0 / -1 / 0 / -4 | 4 / 9 / 16 / 29 | 9 | 0 / -0.4 / -3.8 | -1.0 / -1.2 / -1.6 |
| highest, lift capped at w/4 | 34 / 15 / 9 / 5 | 0.4/7; 0.9/14; 2.2/31 | -1 / -2 / -2 / -8 | 4 / 8 / 14 / 25 | | | |
| #432's rule over the four children's tops (recursive) | 170 / 89 / 52 / 35 | 0.0/2; 0.0/5; 0.0/3 | 0 / 0 / 0 / 0 | 5 / 14 / 29 / 56 | | | |
| the 75th percentile of its columns | 64 / 19 / 13 / 5 | 0.9/5; 1.4/10; 2.9/21 | -1 / -2 / -2 / -6 | 4 / 10 / 21 / 35 | 6 | -0.6 / -1.0 / -3.0 | -1.3 / -1.4 / -1.5 |
| the 90th percentile | 170 / 55 / 25 / 11 | 0.3/2; 0.7/5; 1.5/12 | 0 / -1 / -1 / -2 | 5 / 14 / 25 / 47 | | 0 / -0.4 / -1.6 | -0.9 / -1.0 / -1.3 |
| the highest w/2 x w/2 block's lowest column | 170 / 15 / 8 / 3 | 0.9/5; 1.8/12; 4.2/34 | 0 / -2 / -4 / -11 | 5 / 11 / 16 / 25 | | | |
| the highest mean of any w/2 x w/2 window in it | 170 / 41 / 18 / 9 | 0.5/3; 0.9/6; 2.0/14 | 0 / -1 / -2 / -4 | 5 / 13 / 23 / 43 | | | |
| the mean of the half-width cell holding its highest column | 170 / 31 / 12 / 9 | 0.7/3; 1.2/8; 2.5/15 | 0 / -1 / -3 / -4 | 5 / 13 / 23 / 43 | 6 | | |
| the highest mean of its w/4-wide cells | 170 / 87 / 42 / 19 | 0/0; 0.4/2; 1.0/6 | 0 / 0 / -1 / -2 | 5 / 14 / 27 / 52 | | | |
| **the highest mean of its four half-width cells (chosen)** | **170 / 33 / 12 / 9** | **0.5/3; 1.0/6; 2.3/15** | **0 / -1 / -2 / -4** | 5 / 13 / 23 / 43 | **4** | **0 / -0.8 / -2.2** | -0.9 / -1.3 / -1.4 |

The surface's mean change at every edge stays 0.0 to +0.1 pixel under
every rule here: summits are one cell in nine, and the cells that hold
none stand at their mean whatever the summit rule.

What the table says:

- **The tower count is set by how far one column can lift a cell.** The
  highest column lifts it all the way; the recursive form of the same rule
  ends at the same column (the child that holds it holds a summit too) and
  changes nothing. A cap on the lift is blind to how wide the high ground
  is: capped at w/2 it still leaves 18 towers at level 3, and drops a
  summit 12 blocks where the high ground is a single column.
- **A mean over part of the cell is what tells a needle from a peak.** One
  column counts for a quarter, a sixteenth and a sixty-fourth of its height
  at widths 4, 8 and 16 (`a_lone_high_column_raises_no_tower`), while a
  peak whose high ground fills half the cell keeps nearly all of it. The
  four half-width cells beat the 75th percentile on every count at level 3
  (12 towers against 13, a summit 1.0 / 6 blocks under against 1.4 / 10)
  and keep level 1's summit exact, which the percentile does not; the
  stricter tests (a whole w/2 block, or the plain mean) lose the owner's
  peak by 4 blocks at level 3, which is the old main the lead's zoom test
  rated worst.
- **On the way in a summit rises a step per swap.** Its tip rises at most
  4 blocks at one swap (3 in 95 of 100), where the mean's grew by up to 11.
  It sinks at some swap at 42 of 623 level-3 summits whose tip moves: a
  sibling half-width cell can stand higher by its mean than every quarter
  of the one that holds the highest column. The variant that takes the
  half holding the highest column sinks at 7, but loses more (1.2 / 8 at
  level 3, the owner's peak -3).
- **What is left are wide high grounds.** Two towers stand at level 3 in
  the 512 x 512 blocks around the owner's peak (`a_coarse_crest_grows_few_towers`
  holds the count; #432 drew 12). Each stands at the mean of one of its
  half-width cells, so level 2 draws that ground at least as high: it is
  there on the way in, narrower, not a tower that melts.


### 9.4 The voxels on the rule (PR 2)

Built in two rounds. The first put the coarse levels on #423's decisions as
written -- a cell's top at its highest column -- and fixed colour, material,
shade, peaks and the step at the 512-block ring. Its review measured what
was left: the *shape* of a slope still moved at every ring, by as many
pixels as before and now always the same way. The second round chose the
height rule by that measurement, made coarse caves nest, and closed the
review's findings. What follows is the tree as built.

What changed, all of it behind the functions of §9.3:

- **Height.** `cell_surface_height` is `cell_top`: the mean of the covered
  columns, or the cell's summit. `generate_aniso` (and `generate` at a step
  above one, which is the same rule at `v = step`, drawn whole, and built
  only by tests) asks every column of the node's footprint once
  (`node_ground`), keeps each cell's columns sorted, and works each cell's
  top out with the one body the standalone functions use (`top_over`). A
  cell at the node's edge that might hold a summit asks the cells beyond it
  as well.
- **Level 3's top is cut off at the exact top.** It still stores rows of
  four blocks (`NodeKey::cell_height_blocks`, #327 decision 1: generation
  and caves are per row of four). A row is solid while it holds any ground,
  and the one that holds a column's top is drawn only up to it: the node
  carries its columns' exact tops (`AnisoChunk::with_tops`) and its mesh is
  built on block rows (`mesh_dims`, `NodeKey::drawn_row_blocks`). So every
  level's top face is `cell_top + 1`, a riser between two level-3 cells is
  as tall as their tops differ, and level 3 joins the far terrain exactly.
  `border_samples` asks every level about the block, not the row: a
  neighbour's cell is solid at a block when the block is at or under its
  top and its row is not cave (`WorldGen::cell_draws_solid`, held to the
  generated node block by block).
- **Caves nest.** A coarse cell-row is cave only where **every block of
  ground in it is cave at level 0** (`WorldGen::row_is_cave`): every block
  of the cell's columns, in those rows, that is at or under its own
  column's surface and the cell's top. One block of rock and the cell stays
  whole. A finer cell inside it covers some of the same blocks, so whatever
  a level draws open every finer level draws open too, and **a pit only
  ever opens on approach** (so it was until §9.9: a pit is now in the
  *tops*, which never nested, and is drawn at every level; what nests is
  the caves under a top). The depth limit nests as well: a row is carved
  only if its lowest block is within `DISTANT_CAVE_DEPTH` of the cell's
  highest column. It replaces a vote (§9.1 item 7; PHASE1 §8.6 is amended).
  (Since §9.12 a row all of whose ground is cave is drawn as cave only where
  no level opens it through ground level 0 draws: the tops around it do not
  nest, and the cave they bared was the owner's floating block.)
  The first block of rock ends the count, so a cell still costs one noise
  sample nearly always.
- **Material.** `coarse_block` replaces `block_at_on_surface_v`, `top_cell`
  and `probe`. At level 0 a column shows a side face at every row above a
  neighbour's surface and at or under its own, made of `ground_layer` at
  that row's depth below its **own** surface. A coarse cell wears the layer
  of **one of the level-0 side faces its columns show at its rows, picked by
  a hash of the cell's position**, so over many cells every layer shows in
  the share it has at level 0. (Two rules came before and each was a
  measured error: depth below the cell's own top, which is main's stone;
  and the lowest covered surface at or above the row, which never showed
  stone and hardly any soil either.) The cell that holds the top wears the
  surface block. **A mean top's riser reaches below every column the cell
  covers**, down to the top of the next cell: rows level 0 shows from that
  cell's columns. Such a row wears one of *all* the cell's level-0 faces, by
  the same hash; by depth alone those rows came out as bands of soil and
  stone along the foot of every riser. Under the riser's foot a row is the
  inside of the ground and wears its depth.
- **Top-face AO.** The shade a riser casts on the coarse top at its foot is
  `min(riser height, cell width)` blocks wide, not always one (`top_ao` in
  `cubara_voxel`): a riser `k` blocks tall on a slope stands for `k` level-0
  steps, each shading its own column. R1c's rule (#327 decision 5) was right
  for a single step and made every coarse slope lighter than its blocks. The
  band is a power of two (the vertex has two bits), a tie going down; it is
  set by the riser *beside* the corner, a diagonal one only where it stands
  alone; and an occluder darkens a corner's band only if it is at least half
  as tall as the riser that sets it.
- **Wall AO.** A coarse riser's foot shade is carried up the wall, as many
  rows as the riser is tall and no further than the cell is wide, no darker
  than one occluder (`wall_ao`): at level 0 every step of the staircase the
  riser stands for is shaded along its own foot. It needs no vertex data:
  the rows merge into one quad and one ramp, whose mean is the mean of a
  ramp on each row. (A riser one row tall is its foot, shaded as level 0
  shades it.)
- **Texture scale.** A coarse face tiles once per block (`push_quad`
  multiplies the tile coordinate by the cell's size), so it shows the tile
  at level 0's size and picks level 0's mip (R4).
- **Trees** stand on the top of the cell that draws the ground under them
  (`node_trees` calls `cell_top` for the node's cell). `drawn_top` is gone.
- **Visibility links are those of what is drawn.** `node_links` floods the
  lattice a node is drawn on (`NodeChunk::drawn` over `mesh_dims`). A
  level-3 node's stored rows of four are solid in the one to three blocks
  of air above every top; worked out on those, the links called air rock,
  which is the unsafe direction for a search that must never leave out
  what a line of sight reaches (review of #432, B2: the search left out
  nodes the drawn lattice keeps from 20 of 48 eye positions; no hole was
  found). `the_links_of_a_node_are_those_of_what_it_draws` compares the
  two on 109 generated level-3 nodes, 28 of which the stored rows get
  wrong.

**The height rule was chosen by what a swap changes on screen**
(`height_rule_study_report`, `crates/render/tests/lod_consistency/study.rs`).
The owner's requirement, 2026-11-20: approaching a mountain, it must not be
seen to shift or change at all; only detail may appear. A swap replaces a
coarse cell by the finer cells under it, so per level-0 column what changes
at a ring edge is the coarser level's top minus the finer one's. Each
candidate rule is worked out from the height field alone over the harness's
forty seeded footprints, and judged in pixels at the distance of the edge
(60 degrees of vertical field of view; one block is 6.4, 3.6 and 2.0 pixels
at 160, 288 and 512 blocks on 1080 rows, and 1.33 and 1.54 times that on
the 1440 and 1664 rows the owner plays at):

- **the surface**: the difference over every column. Its mean is the
  systematic part -- the whole slope sinking (+) or rising (-) as the edge
  passes over it; its 95th percentile is the size of what changes at all;
- **the outline**: the same for the skyline, the highest top along a line
  of sight (along x, along z and both diagonals, in a window of 192 blocks),
  on lines where level 0 has a crest inside the window;
- **the summit**: a level's highest top against level 0's, where a
  footprint holds one.

Steep mountain, pixels at 1080 rows, at the 160 / 288 / 512-block edges:

| rule | surface: mean | surface: 95th pct | outline: mean | outline: 95th pct | summit, blocks, L1 / L2 / L3 |
|---|---|---|---|---|---|
| highest column (the first version) | +7.5 / +8.3 / +9.0 | 19.3 / 25.1 / 26.2 | +5.3 / +5.5 / +5.5 | 19.3 / 17.9 / 20.1 | 0 / 0 / 0 |
| mean, rounded down (as main, of all columns) | -2.2 / -0.4 / 0.0 | 12.9 / 14.3 / 14.1 | -3.9 / -2.1 / -2.3 | 12.9 / 10.7 / 12.1 | -1.2 / -2.2 / -6.2 |
| mean, a half rounded up | +1.1 / -0.4 / -0.1 | 12.9 / 14.3 / 14.1 | -0.5 / -2.2 / -2.3 | 12.9 / 10.7 / 12.1 | -0.8 / -2.0 / -6.0 |
| mean, a half to the even block | 0.0 / 0.0 / 0.0 | 12.9 / 14.3 / 14.1 | -1.6 / -1.7 / -2.3 | 12.9 / 10.7 / 12.1 | -0.8 / -2.0 / -6.0 |
| median | -3.0 / +0.6 / +0.4 | 19.3 / 14.3 / 14.1 | -3.8 / -0.9 / -1.7 | 12.9 / 10.7 / 12.1 | -0.8 / -2.0 / -5.4 |
| 75th percentile | +3.0 / +3.1 / +3.5 | 19.3 / 14.3 / 18.1 | +1.0 / +1.4 / +0.9 | 12.9 / 10.7 / 12.1 | -0.6 / -1.0 / -2.6 |
| midrange | +1.7 / 0.0 / 0.0 | 12.9 / 14.3 / 14.1 | +0.2 / -2.4 / -3.2 | 12.9 / 10.7 / 12.1 | -0.4 / -2.0 / -6.8 |
| highest column where the cell's is above both neighbours' along a line, else mean | +1.7 / +1.4 / +3.6 | 12.9 / 17.9 / 26.2 | +4.8 / +5.4 / +5.3 | 19.3 / 17.9 / 20.1 | 0 / 0 / 0 |
| highest column once the cell's own slope is taken out | +2.2 / +1.0 / +2.0 | 12.9 / 14.3 / 16.1 | +0.9 / +0.8 / +1.0 | 12.9 / 10.7 / 12.1 | -0.2 / -0.4 / -2.8 |
| the same, with summits kept | +0.6 / +1.9 / +2.2 | 12.9 / 14.3 / 16.1 | -0.1 / +2.0 / +1.7 | 12.9 / 14.3 / 14.1 | 0 / 0 / 0 |
| **mean, a half to even, with summits kept (chosen)** | **0.0 / +0.1 / +0.1** | 12.9 / 14.3 / 14.1 | **-0.9 / -0.8 / -0.8** | 12.9 / 10.7 / 14.1 | **0 / 0 / 0** |

The chosen rule on the other kinds of ground, surface mean then outline
mean: cliffs 0.0 / +0.1 / +0.2 and -1.0 / -1.0 / -0.7 (the highest column:
+7.8 / +8.7 / +9.8 and +5.8 / +6.2 / +6.5); gentle slopes 0.0 / +0.1 / 0.0
and +0.1 / +0.2 / +0.2 (+2.9 / +3.3 / +3.6 and +3.5 / +3.7 / +4.0); rolling
hills 0.0 / 0.0 / +0.1 and +0.2 / +0.1 / 0.0 (+1.1 / +1.2 / +1.3 and +0.8 /
+0.9 / +0.8).

What the table says:

- **The systematic part is what a rule decides.** With the highest column a
  slope sank 7.5 to 9 pixels at every edge, its outline 5.5. With the
  chosen rule the surface does not move in the mean (at most 0.2 pixel on
  any kind of ground) and the outline by under a pixel, the other way.
- **The mean alone gives up the peaks**: six blocks at level 3, growing
  back edge by edge. Keeping the summit costs nothing on the surface and
  halves the outline's mean (-1.6 / -1.7 / -2.3 to -0.9 / -0.8 / -0.8).
- **Deciding "ridge or slope" cell by cell does not work.** The rule that
  takes the highest column wherever a cell stands above both neighbours
  along some line keeps every peak and leaves the outline as swollen as
  the max did: on a slope the height field's own roughness makes a cell a
  crest along the contour as often as not.
- **No rule gets the 95th percentile near 2 pixels.** It is 13 to 14 pixels
  at every edge on steep ground whatever the rule (19 to 26 with the
  highest column), 6 to 7 on a gentle slope, and on the rolling hills one
  block, which at 160 blocks is 6.4 pixels by itself. That is the size of
  a cell: a flat top a cell wide stands off a slope by a quarter of its
  width times the slope, and cells are sized in pixels (a level-1 cell at
  160 blocks is 13 pixels wide, a level-3 cell at 512 is 16). **What is
  left is detail arriving all at once, and only a blend between levels
  over distance can spread it**; that is a later block, not this one.
- **How each nests.** The highest column nests exactly and upward: a parent
  is never below a child, so every swap is a drop. The mean nests in the
  mean: a parent is the mean of its children up to rounding, so a swap has
  no direction and about 33 / 39 / 45% of a steep slope's columns stand
  above the coarser cell that covered them. A summit at its highest
  column nested exactly; at the mean of its highest half (the summit
  study, §9.3) it rises a step per swap on the way in.

The four mountain images say the same (`mountain_level_0..3.png`; the
outline is the first land pixel of each image column, against level 0's
from the same eye): the level's outline stands +0.1 / +0.2 / +0.6 pixel
from level 0's in the mean at levels 1 / 2 / 3, where the highest column
stood +1.6 / +4.5 / +8.3 and main -0.9 / -1.2 / -2.2. The mean *distance* is
1.0 / 2.4 / 5.3 pixels (the highest column 1.6 / 4.6 / 10.1, main 1.3 / 2.7 /
5.4): the direction is gone, the size of a cell is not.

**After** (same forty footprints, the surface term, pooled over ten
footprints a kind with the worst single footprint in brackets; §9.2's
"before" beside it):

| steep mountain | L1 | L2 | L3 |
|---|---|---|---|
| stone share of side faces (level 0: 0.1%) | 0.1% (was 6.6) | 0.1% (30.3) | 0.1% (39.8) |
| T3, tops (+Y), /255 | 1.09 (1.50), was 6.9 (7.9) | 0.33 (0.86), was 11.3 (12.6) | 0.68 (2.88), was 14.1 (15.1) |
| T3, worst side direction, /255 | 0.85 (1.14), was 2.0 (4.3) | 0.74 (1.18), was 8.1 (13.9) | 1.08 (2.21), was 10.4 (15.7) |
| mean column, drawn - level 0, blocks | +0.01 | +0.02 | +0.07 |
| summit, blocks | 0 | 0 | 0 (at #432; since the summit study, 0 / -0.8 / -2.2 on steep ground, §9.3) |

| | L1 | L2 | L3 |
|---|---|---|---|
| stone share of sides, cliffs (level 0: 0.7%, 0.6%, 0.6%) | 0.9% (was 11.2) | 0.8% (37.7) | 0.8% (47.1) |
| stone share of sides, gentle slope (level 0: 0.0%) | 0.0% (0.0) | 0.0% (4.0) | 0.0% (9.5) |
| soil share of sides, steep (level 0: 33.5%, 33.2%, 32.2%) | 30.2% | 32.5% | 26.6% |
| T3 tops, gentle slope | 0.31 (0.88), was 2.5 (4.5) | 0.86 (1.66), was 5.3 (8.2) | 1.05 (2.30), was 8.0 (10.7) |
| T3 tops, rolling hills | 0.08 (0.14), was 0.26 (0.4) | 0.40 (0.56), was 1.2 (1.5) | 0.96 (1.36), was 3.6 (4.0) |

(§9.2's "peak" and "skyline" rows are not repeated: a footprint cut out of
a slope has its highest column at its cut edge, with higher ground beyond,
so those rows read -0.6 / -1.4 / -3.6 and -0.5 / -1.5 / -3.6 blocks for a
rule that is at level 0's height wherever there is a summit. The study's
outline, taken on real crests in a wider window, is -0.1 / -0.3 / -0.7
blocks against level 0 on steep ground; the highest column's was +0.8 /
+2.4 / +5.1.)

Riser *area* is 0.96 to 1.00 of level 0's at level 1, 0.86 to 0.93 at level
2 and 0.67 to 0.81 at level 3 on the surface term, which understates it
(§9.2): bumps inside a cell have no riser. It is reported and not bounded
(§9.1 item 3).

**#423 decision 3's 2/255 holds at levels 1 and 2 in every direction of
every single footprint, bar one (below), and not at level 3.** After #430
-- worst footprint and direction measured, tops then sides: level 1 0.99
and 1.21; level 2 **2.0076** and 1.20; level 3 2.60 and 3.22. The harness
asserts 1.25 and 1.5, 2.01 and 1.5, 2.75 and 3.25 (`T3_ALLOWED`, every one
chosen, not derived, just over the measured worst; the bounds #423 asserted
were 2.0 and 2.0, 2.0 and 2.0, 3.0 and 3.25, measured then at 1.48 / 1.51,
1.93 / 1.63 and 2.98 / 3.12). **Level 2's tops are 0.01 over #423's 2.0,
in one footprint**: `Gentle` at (-4096, -2048), whose coarse tops are
lighter than level 0's by 0.026 of their light; item 1 below is what is
missing there.

**With the lands' grass and light the sides stand further off** (#365, #366):
a block's side has a deeper turf, and a wall's light by day went from 0.35 to
0.50 of a top's. Measured worst: level 1 sides 2.49, level 2 tops 2.03 and
sides 3.00, level 3 sides 6.65 (a cliff's +X at (1280, -2688)). `T3_ALLOWED`
is that plus a tenth where it was over: 1.25 and 2.74, 2.24 and 3.3, 2.75 and
7.32. So 2/255 no longer holds for the sides at level 1 or 2 in every
footprint. The lever is the one the far trees and cliffs already pull at:
which faces a coarse riser wears.

**#430 moved the floor up before it moved it down.** The coarse AO of #423
had been chosen against a level 0 that was blind at chunk edges (lighter
than its own blocks there), and a coarse node is 16 cells wide at every
level, so it was equally blind at *its* edges. With level 0 shading across
its borders (§9.3) and the coarse rule unchanged, the worst footprint went
to 1.96 / 1.81, 3.71 / 2.27 and 5.39 / 3.41. Two things brought it back:
a coarse node reads what its same-level neighbour draws across its border
(`NeighbourBlocks`; `a_node_reads_the_cells_its_neighbour_draws` pins that
the read is the neighbour's own drawn cell, over 5000 border cells), which
alone gave 0.99 / 1.70, 2.75 / 2.26, 3.45 / 3.41; and two rule changes,
both chosen from the measurement: **every occluder darkens a coarse top's
corner**, not only those at least half as tall as the riser that sets the
band (tops 2.01 and 2.60 at levels 2 and 3), and **the wall band's shade is
two occluders**, not one (sides 1.21, 1.20, 3.22). Six other variants made
other footprints worse (band rounding up, down or geometric; the diagonal in
the band; a riser of one given a band; an inner corner given one more).
The stone share of the sides is within 1.15 points of
level 0's in every footprint (asserted at 1.25), the soil share within 3.7,
0.7 and 5.6 points per kind (asserted at 4.5, 2 and 6.5). What is left at
level 3, in order (`top_shade_by_riser_report` takes the first apart):

1. **A coarse top knows the risers beside it and nothing of the steps
   inside it.** Its shade is cast by its neighbours' heights; level 0's, by
   every step among the 64 columns under it. A footprint is off by
   whichever it has more of.
   **The lever:** shade a coarse top by level 0's openness over its own
   columns -- `ground_faces(..).top_open`, the number the far terrain is to
   use (§9.3) -- carried per column the way the exact tops are. Not built.
2. **A cell is one material over four rows**, and the one that holds the
   top is the surface block over as many of them as are drawn, where level
   0 shows one row of it and soil under it: that is the soil level 3 is
   short of, and a direction with a few dozen faces is a sample of level
   0's mix (the 3.22 is one cliff's +X, 2.40 of it the materials alone).
   **The lever:** let the cut-off row wear the surface block and the rest
   of its cell what the hash picks. Not built.
3. (Level 0's own chunk-edge AO blindness was item 3 here: fixed by #430,
   §9.3.)

(Pits were item 3 of this list: up to 267 columns of a footprint at level
3. There are none left on the surface term at any level, and
`a_coarse_level_keeps_level_0s_shape` holds it at none.)

**The shape, asserted** (`a_coarse_level_keeps_level_0s_shape`, every
footprint): the mean column stands within 0.1, 0.1 and 0.3 blocks of level
0 at levels 1, 2 and 3 (measured: 0.03, 0.06 and 0.26, the last on cliffs,
where a summit cell at a cliff's edge stands over its foot); where a
footprint's highest column is a summit every level's highest top is level
0's, exactly; the skyline's mean distance is within 1.5, 3.5 and 7.5 blocks
(measured 1.31, 3.26, 7.18, on cliffs); no column is drawn under its own
cell's top. `coarse_caves_nest` holds the cave rule itself: in every
footprint every block a level draws as cave is air at the next finer level,
down to the world's own blocks (475,297 / 145,592 / 100,112 / 29,632 blocks
drawn as cave at levels 0 to 3).

**What level 0 itself changed by.** A level-0 node leaves out a border face
only where every neighbour it could have draws solid there, the level-1
cell beside it included (`border_samples`). What that cell draws changed
twice over: its top is the mean of all four columns with a half to the even
block, where main took the mean rounded down, and it is cave only where all
four of its blocks are, where main asked one of them. In the game the
level-1 cell stands there. In a scene drawn at level 0 alone it shows at the
outer edge of what is drawn, as strips of wall one block tall that are kept
or left out. That is all of what moved in the level-0 scenes among the
golden images (`hearts`, `crosshair`, `hotbar`, `item_icons`, `cave_mouth`
and `mountain_level_0`), 0.3 to 0.45% of their pixels.

**Triangles** (`geometry_census`: meshed triangles per level in the game's
own selection around each gate eye -- radius 64, squash 2 -- deterministic;
every node of the selection, not what a frame draws):

| ground eye (8, 40, 8) | main | the first version (highest column) | **as built** |
|---|---|---|---|
| level 0 | 390,624 | 387,756 | 387,742 |
| level 1 | 270,072 | 265,902 | 259,124 |
| level 2 | 332,042 | 306,506 | 287,264 |
| level 3 | 325,368 | 541,754 (+66.5%) | **448,390 (+37.8%)** |
| all | 1,318,106 | 1,501,918 (+13.9%) | **1,382,520 (+4.9%)** |

| hill eye (8, 300, 8) | main | the first version | **as built** |
|---|---|---|---|
| level 2 | 445,828 | 416,796 | 394,714 |
| level 3 | 330,822 | 547,056 (+65.4%) | **449,276 (+35.8%)** |
| all | 776,650 | 963,852 (+24.1%) | **843,990 (+8.7%)** |

(The flight eye at 3,000 blocks has no voxel node in its selection.)

Level 3's rise is the cut: an exact top means two neighbouring 8-block
cells differ by a block or three almost everywhere, so tops that merged
into terraces of four no longer do and every cell edge has a riser. Flat
ground costs nothing more. It is a sixth less than with the highest column;
part of that is caves, of which fewer are drawn at a distance (7% of level
3's triangles are underground where 15% were).

**Decided by the lead, 2026-11-20: the cut, with a riser's foot row merged
into its shade band.** The requirement it rests on, as the lead put the
owner's: approaching a mountain, it must not shift or change at all, and
that must hold on a weak PC too, where an automatic quality setting chooses
distance and detail. Rounding between levels is therefore not acceptable at
any quality, and what exact heights cost is to be recovered elsewhere
(per-PC quality, engine optimisations), not by rounding. The same
requirement is what the height rule was then chosen by. What the count does
to a frame is the gate benchmark's to say (rows in `BENCHMARKS.md`, taken by
the lead on a quiet machine).

**Generation and build cost** (`generation_cost_report`; microseconds per
node, fastest of three passes, test profile with `cubara-world` optimised
and the mesher and the link flood not, on a shared machine -- good for the
ratio and nothing finer):

| | L0 | L1 | L2 | L3 |
|---|---|---|---|---|
| generate, main | 373 | 285 | 675 | 398 |
| generate, as built | 342 | 351 | 1,073 | 1,725 |
| | 0.9x (the same code: this is the measurement's noise) | 1.2x | 1.6x | 4.3x |
| build (generate, mesh, links, trees), main | 1,098 | 2,146 | 5,757 | 3,634 |
| build, as built | 1,028 | 2,409 | 7,266 | 14,964 |
| | 0.9x | 1.1x | 1.3x | 4.1x |

A level-3 node asks 16,900 surface heights where it asked 1,024, counts
level 0's faces for its cells near the surface, and its mesh is swept, its
border sampled and its links flooded on four times the rows. It is worker
time, not frame time. The first version was 4.0 and 3.6 times main; the
summit test and the nested cave rule add 0.3 to generation, and flooding
the links on the drawn lattice most of the rest of the build (2.6 ms of the
15 in this unoptimised profile, where the stored rows took a quarter of
that). **It is a known cost, to be judged against the flight benchmark's
swap lag** (lead, 2026-11-20). **The levers:** cache a node column's height
grid across its vertical stack of nodes -- an accelerator only, by §3 --
which roughly halves generation; and sample a level-3 border per stored
row of four wherever the block is not in the row that holds the
neighbour's top. Neither is built.

**The chunk arena.** Every resident node's mesh lives in one vertex and one
index buffer of fixed capacity (`cubara_render`'s `ChunkArena`), and a node
that does not fit is skipped: a hole. It held 4.0 million vertices, sized
from the scene around the origin when the node tree landed (#111). PR 2
raises it to 8 million vertices and 12 million indices (lead, 2026-11-20;
96 + 48 MB of buffers, from 48 + 24). Two numbers stand behind that, and
they are not the same thing:

- **every node of the game's selection**, seen or not: 4,280,540 vertices
  standing on a mountain (chunk column (336, 213) of the default seed), and
  2,765,040 around the origin;
- **what is resident**: the game meshes and uploads only the nodes its
  visibility search reaches. On the ground at that column that is 2,474,840
  (58%). The most found from any eye tried is **3,462,428**, nine chunks
  above the same mountain, where nearly all of a smaller selection is in
  sight (eleven eyes over three mountains and the origin).

So what is shown is that 4.0 million had no margin left: 3.46 million
resident before any swap is 87% of it, and over it with a quarter more for
the nodes a swap keeps resident twice. **What is not shown is that main
overflowed**: main's whole selection at that column is 4,233,148 vertices,
which counts nodes it never uploads, and what main keeps resident there was
not measured. `streaming::tests::the_arena_holds_the_selection_around_a_mountain`
holds the first number -- above everything found resident -- at the three
steepest of 64 seeded columns, times 1.25 for a swap (chosen, not derived),
under the capacity. A capacity derived from the selection, instead of a
constant held to it, is the lead's follow-up.

**Tried before it, and not adopted.** Before one ground there were two
prototypes for quieting the band between 160 m and 1 km, where the rings'
detail layers were plainly visible in play (2026-09-27 to 2026-11-09,
branches `proto/f6-B`, `-C`, `-D`, `proto/band-b-block-tops` and
`proto/band-c-far-from-512m`). Their outcome was written down nowhere on
main until 2026-12-16; the figures are those of the plan of 2026-11-09, not
measured again.

- **Tile a coarse top face once per block, and always draw its surface
  block.** On its own it changed nothing the eye could see. The tiling was
  built later for another reason: it is the rule above.
- **Drop ring level 3, so that the far terrain starts at 512 m.** It removed
  19 to 47% of the voxel triangles. The far terrain then showed as a smooth
  band, which reads less like "every block", the ring edges at 160 and 288 m
  stayed, and the cost on the M3 had no known sign (between -10% and +15% of
  a frame). What was done instead is this section, the far terrain on the
  same ground (§9.9) and the morph across the ring edges.

### 9.5 What a split node hides: the low flight's hole (PR 2, after its benchmark)

The lead's flight benchmark of PR 2 (M3, 1920 x 1080, 2026-11-21): on the
low flight (`--bench flight --eye 8,120,8 --look 1,-0.15,0.3 --seconds 20`)
main shows no hole and PR 2 showed **9 of 1,200 frames with one**, the same
nine in both runs, about 25 pixels at (786, 833). The flight toward a
mountain showed none on either. The gate wants none.

**What was missing was a node, not a seam.** The pixels look at the top
faces of five blocks, (352..356, 15, 80): the floor of a pit, in the **top
row** of the level-0 node (22, 0, 5). No face of that node was drawn for ten
frames after its level-1 parent (11, 0, 2) had split, because the node had
not been asked for:

- the pit is a cave open to the sky (the ground's own surface there is at
  24). At level 0 its floor is at 15 in the row `z = 80` and at 16 in the
  row behind it;
- the parent draws one cell over each two by two columns, and **a coarse
  cell is cave only where all of its ground is** (§9.4): the cell's row at
  16 holds two blocks of air and two of rock, so it stays whole. The
  parent drew that floor at 16, a block higher, which is in the node
  above. (Main asked one block of the cell, called the row cave, drew the
  floor at 15, and showed no hole here.)
- the visibility search goes through a node that has just split, and is
  not generated yet, on a guess (`visibility::stand_in`). The guess was
  "as its parent drew it", and as the parent drew it no air touched the
  plane between the two nodes: the search did not step down, and the node
  with the floor was not in its answer;
- the streamer lets a stale node go when the replacements *that answer
  sees* have arrived (`can_unload`). The parent went; the floor was sky
  until the sibling's own links had arrived, another search had run (they
  are ten frames apart) and the node had been meshed.

So PR 2's own rules did it, but not through the geometry: every seam was
closed (`border_samples` asks each neighbour what it draws). **The
assumption that broke is that a finer node shows no opening its ancestor
does not.** Caves now only ever open on approach (§9.4), and a top is a
mean with columns below it (§9.3): a finer node is the more open one, by
design.

**How often, measured without a GPU**: the streamer's searches replayed
along that flight's 41 chunk crossings, with every mesh arriving at once
(a throwaway probe, not committed). A node is *left out* when the settled
search at a chunk sees it, the first search there does not, and something
was drawn in its place before:

| | nodes left out | in crossings | nodes generated by the first searches |
|---|---|---|---|
| main (`df1aaf3`) | 45 | 19 of 41 | 12,519 |
| PR 2 as it was | 62 | 21 of 41 | 12,409 |
| a split node is open (**as built**) | **0** | 0 | 15,315 (+23%) |
| open unless the ancestor drew rock there | 16 | 3 | 13,722 (+11%) |
| as the ancestor drew it, and the nodes beside a guessed node seen | 22 | 3 | 14,151 (+14%) |
| every node with a history open, merged ones too | 0 | 0 | 17,767 (+43%) |

Main has the defect too, a little less of it; it happened not to show in
that flight. One node in 62 was in view, at the bottom of a pit, for ten
frames.

**What is built**, two rules, each where its question is answered:

1. **A node that has split is searched as open** until its own links are
   known (`visibility::stand_in`). Open joins everything its links can, so
   the first search after a crossing asks for everything that will be seen
   through it. The second and fourth rows of the table are the cheaper
   guesses that do not hold; the last is the dearer one that adds nothing
   measured (a merged node was still searched as its children drew it;
   since §9.9, where a coarser node's dent is wider than its children's
   pit, it is searched as open too).
2. **A stale node also waits for the bare nodes beside it**
   (`cubara-app`'s `can_unload`). The node seen through a new opening may
   be one nothing drew before -- under the pit's floor, in another parent.
   It is in the same answer, but it replaces nothing, so nothing waited
   for it. A stale node now leaves when its replacements have arrived
   **and** no node beside it (a shared face) is still loading with nothing
   drawn in its place. In the low flight's twenty seconds that holds 101
   nodes back, each for one frame (counted with a log line, since removed);
   without it each of those left while a bare node beside it was still
   being meshed. None of them showed as a hole in two flights flown with
   the first rule alone: the second makes certain what was likely.

**What it costs.** The first searches ask for 23% more nodes over that
flight (level 0 +21%, level 1 +30%, level 2 +32%, level 3 +4%): nodes
behind a split node that turn out to be hidden. Each is generated once,
found hidden by the search that knows the split node's links, and dropped;
its links are kept, so it is not generated again. That is worker time, to
be judged with §9.4's generation cost against the flight benchmark's swap
lag (lead; rows in `BENCHMARKS.md`). One effect on the benchmark's own
terms: a hidden node that is dropped counts as a swap in `POPS:`, so that
line counts more swaps and more changed pixels per swap (pixels that moved
because the camera did); its silhouette term is unchanged. `--bench gate`
is not touched: its scene knows every node's links, so no guess is made.
**The lever, not built:** a node seen only through a guess needs its links
to be judged, not its mesh. Generating it for its links first, and meshing
it only if the search that knows still sees it, would leave the generation
and drop the meshing and the upload of the hidden ones.

**What is not closed.** A node behind a node *nothing is known about* --
neither it nor an ancestor nor a child was ever generated -- is still seen
only when that node's links arrive: the rule that lets the streamer
generate outward along what can be seen instead of everything. For that to
be a hole, a line of sight has to pass clean through a node that opened in
this very crossing; none was found in the replay (no node below level 3
arrives late).

**Tests** (`crates/world/src/visibility.rs`, `crates/app/src/streaming.rs`;
no GPU): `the_node_under_a_pits_floor_is_asked_for_when_its_parent_splits`
is that crossing in the default world;
`the_first_search_after_a_crossing_leaves_out_nothing_that_was_drawn`
replays twelve crossings from each of four seeded places, with nodes
splitting and merging at every level;
`a_node_split_or_merged_since_the_last_search_hides_nothing_behind_it` lost
its exception for nodes under the ground's surface, which was this hole;
`a_node_stays_until_the_bare_node_beside_it_has_arrived` and its two
companions hold the second rule, and
`a_held_node_is_not_released_while_the_pool_meshes_a_bare_node_beside_it`
and `a_search_answer_holds_a_node_for_the_bare_node_it_sees_beside_it` hold
it to the two places a node is let go (`release_held`, `leave_or_hold`: the
streamer's bookkeeping, taken apart from the GPU for that).

### 9.6 The colour morph: a ring edge swaps no colour either

The distance morph (#380, #436) slides a node's heights to its parent's over
a band before its ring edge, so that the swap moves nothing. What the swap
still changed was **colour and shade**. The transition study
(`crates/app/src/transition_study.rs`, the toward-peak flight, the worst
single frame of each edge, pixels over the goldens' tolerance) put it at
16,398, 12,933 and 21,080 pixels at the 160, 288 and 512 m edges on main
(`b2fc847`), and took it apart with switches in the shader, each run on the
same flight (study binary of this branch's first commit, since removed):

| what was held equal at the swap | 160 m | 288 m | 512 m |
|---|---|---|---|
| nothing (main) | 16,398 | 12,933 | 21,080 |
| a riser's texture laid by world height (no stretch) | 11,075 | 10,218 | 16,201 |
| ... and every wall one texture | 8,286 | 6,987 | 12,346 |
| ... and walls unshaded instead | 10,052 | 9,869 | 15,649 |
| ... and tops unshaded instead | 8,788 | 7,743 | 14,049 |
| ... walls one texture and unshaded | 4,994 | 4,868 | 8,163 |
| ... one wall texture, no shade at all (**the floor**) | 3,027 | 3,657 | 6,594 |

Four things, then, each worth a quarter to a third: a morphed riser's
texture **stretched** with it (one tile over the three blocks a riser grew
to); its **material** was its own where the parent's riser wears another
(the hash of §9.4 picks per cell); and the **shade** of tops and of walls
was its own -- most visibly the band a riser casts on the top at its foot,
which a coarse cell draws as one ramp over the cell. What is left at the
floor is ground that does not morph (beside a cave, a pit or a tree, across
a node's floor) and, at 512 m, the trees' switch to boxes (#433).

**The rule: at the end of its band a node draws its parent's colours as
well as its parent's shape.** Three parts:

- **A riser's rows move with its top, one for one** (`Morph::target`,
  `cubara_voxel`). They used to move on the straight line from the rows as
  built to the parent's, so a riser that grew was stretched. Moved whole,
  every row lands on one of the parent's rows, tile on tile; a row that
  would pass below the new foot stops there and closes up, and where the
  riser grows the room left at its foot is laid as a latent riser, flat as
  built, one piece per run of parent rows, its tile one per block at full
  morph. The shape is the same at every instant -- only where rows lie
  inside the riser's plane differs -- and the closure tests of #436 hold it.
- **Every face of a morphing column carries what its parent draws where the
  morph takes it**: the parent face's texture layer and its openness there
  (word 3 of the vertex, `Vertex::with_parent`; `mesh.wgsl` lights a vertex
  by `mix(ao_floor, 1, openness)`). It is **read off the parent's own
  mesh** (`cubara_voxel::ParentFaces`, built by `cubara_world::mesh`'s
  `parent_faces` from the parent node generated and meshed by the game's
  own generator and mesher): which quad covers the face's middle at full
  morph, and that quad's openness at each corner, interpolated over the
  triangle that holds the face, as the rasterizer does. Worked out again
  from the parent's cells it would be a second copy of the shade rules
  (Rule 5), and a wrong one: a coarse wall's shade band is one ramp over
  the quad the mesher *merges* (§9.4), a property of no single cell. A face
  that moves nowhere still carries it (its column morphs; its colour does),
  and cells merge only where they show the same of their parent -- the same
  quad, or two quads equally open all over.
- **`mesh.wgsl` blends by the morph factor**: the light toward the parent's
  openness over the whole band, and, where the parent's layer is another,
  the colour toward that texture **over the band's second half**, sampled
  with the gradients of the fragment's own (so at the same mip) under a
  branch most fragments skip. The second half because a second sample is
  the one real cost here and the first half is the near ground, most of
  the frame: over the whole band the gate's ground eye lost 6.4% against
  4.1% (below).
- **A parent is made once for its children** (`cubara_world::mesh`'s
  `ParentCache`, shared by the mesh pool's workers): its eight children
  are requested together, and each needs the same parent generated and
  meshed. An accelerator only (§3): keyed by the snapshot and the node,
  and a node built with it is built exactly as without
  (`a_parent_is_made_once_for_its_children_and_changes_nothing`).

**The fourth vertex word was measured before it was built.** No spare bits
were left in three words (#436 took the last); a padded 16-byte vertex
against the 12-byte one on the M3, `--bench gate` twice each, alternating:
ground 1,125 and 1,128 FPS against 1,130 and 1,125, hill 1,082 and 1,079
against 1,089 and 1,082 -- nothing to measure. The arena's 8 million
vertices take 128 MB instead of 96.

**A coarse top wears what level 0 shows from above one of its columns**
(`WorldGen::top_block`, `from_above`), picked by a hash of the cell as its
riser rows are: the surface block over a whole column, the floor of the pit
over one a cave has opened. A coarse level showed a pit only where all of
a cell is one (§9.4; until §9.9 sank the cell), so on the default seed's mountains the pits that open
6.1% of level 0's columns were 3.4% of level 2's ground and 1.3% of level
3's: the grey patches a mountain lost from afar in the zoom pairs. Partly
pit cells now wear the floor in the share their columns are pit
(`a_coarse_top_shows_pit_floors_in_the_share_level_0_does`: 58 and 156
such tops against 61.6 and 150.2 expected at widths 4 and 8). `from_above`
is the one rule for a column's colour from above; the far terrain reads the
same floor through `top_layer` (#422, §9.8). The surface term of the
consistency harness does not move: a cell over a pit is in the cave term
(§9.2).

**The vertex stage had no pipeline constants.** `mesh.wgsl` has resolved AO
in the vertex stage since R1c, with `ao_floor`, but the mesh pipeline passed
its constants to the fragment stage only, so the vertex stage lit with the
shader's default floor whatever `Lighting` said; it matched only because
the two defaults agree. The colour morph lights by `ao_floor` there too; the
vertex stage now gets the constants (`the_ao_floor_reaches_the_vertex_stage`).

**Measured** (the transition study, the same flight and harness, main
`b2fc847` against this rule; the morph's worst single frame per edge,
pixels over the tolerance, and its luminance in pixel-equivalents):

| edge | main | the colour morph | luminance, main -> colour |
|---|---|---|---|
| 0<->1 (160 m) | 16,398 | **4,959** (-70%) | 2,368 -> 786 |
| 1<->2 (288 m) | 12,933 | **4,735** (-63%) | 2,020 -> 1,003 |
| 2<->3 (512 m) | 21,080 | **9,217** (-56%) | 3,982 -> 1,597 |

The floor of the table above is 3,027, 3,657 and 6,594: what is left is
what does not morph. At 512 m a little of it is new -- a cell partly over a
pit wears the floor now, and its children beside the pit do not morph, so
they swap from the floor's colour rather than the surface's (9,217 against
8,641 with the colour morph alone). The holes the morph opens are those of
#436, unchanged (210 of 450 frames checked, at most 34 pixels; the same
count as main's). `a_fully_morphed_level_draws_its_parents_colours` (GPU)
draws a mountain at levels 0, 1 and 2 fully morphed against the level above
unmorphed: 20,558, 22,204 and 21,383 pixels of 921,600 over the tolerance
with the parent's colours, 52,043, 50,104 and 47,546 without -- what is left
is ground beside caves and pits and along the node floors that cut a slope
(#436's limit), which neither colour nor shape can morph.

**What it costs** (M3, not a quiet machine; alternating with main, two
rounds each). `--bench gate` stays MET at Medium: ground 1,127 and 1,130 FPS
on main against 1,078 and 1,079 (-4.4%), hill 1,082 and 1,083 against 1,059
and 1,059 (-2.1%). About half of it is the second texture sample (light
only, no texture blend: 1,084 and 1,060 in one round each), the rest the
quads the parent's look cuts (+2.6% of the ground eye's vertices, +2.2% of
the hill's) and the vertex stage's work. The flights keep HOLES at 0 (low:
0 of 1,195 and 0 of 1,193; toward the mountain: 0 of 1,796 and 0 of 1,799)
and their pops halve (p50 3,745 and 4,332 px on main against 1,665 and 1,512
on the low flight). A child's parent is generated and meshed once for its
siblings; the low flight's swap lag p50 / p90 / p99 is 100 / 151 / 251 and
101 / 151 / 235 ms against main's 84 / 134 / 167 and 84 / 134 / 184 (119 /
237 / 339 before the cache), the flight toward the mountain's 84 / 100 / 150
against 84 / 100 / 134.

#### 9.6.1 The near field stands exactly on the block grid (play test, 2026-11-25)

The distance morph's level-0 band started **at the eye** (0 to 128 blocks,
§9.5's study), so every level-0 vertex at metric m had moved m/128 of the way
to its parent's height: 4% at 5 blocks, 16% at 20, 31% at 40. Near the
player a block is tens to hundreds of pixels tall, and a few percent of one
read as a misaligned slab: on the owner's play test of 2026-11-25, thin
grass slabs a fraction of a block thick on the terraces and thin brown
slivers at the foot of the nearest walls. Reproduced from the ground
(`--screenshot`, an eye on the terraces at the steep mountain of #432, 1544 x
1146): the slivers and slabs are in the render of main, and gone from the
one with the band starting at `NEAR_EXACT`.

**Level 0's band starts no closer than `morph::NEAR_EXACT` (96 blocks,
chosen, not derived), and ends where it did (128: 32 before the ring's
edge).** Measured with the transition study (the toward-peak flight,
`CUBARA_STUDY_VARIANTS=morph`, the 160 m edge; `hole`: pixels of nothing the
morph opens, over 450 frames checked):

| level 0's band | worst single frame (px over tol.) | its luminance | frames that change | total over the approach | holes (frames with any / most px) | worst off-grid offset in the band |
|---|---|---|---|---|---|---|
| 0 to 128 (before) | 4,926 | 783 | 190 | 22,988 | 251 / 32 | 18.6 px |
| 64 to 128 | 4,929 | 784 | 190 | 25,373 | 251 / 32 | 14.6 px |
| 80 to 128 | 4,929 | 784 | 191 | 26,525 | 251 / 32 | 13.5 px |
| **96 to 128** | **4,933** | **785** | **192** | **28,140** | **251 / 32** | **12.5 px** |

(The off-grid offset is the largest `delta * min(f, 1 - f) * 935 / distance`
over the real level-0 vertices around the mountain's terraces, in pixels at
1080 rows and 60 degrees; `delta` reaches 3 blocks inside the near field and
4 beyond it.) The worst frame and the holes do not move (+0.1%); only the
sum over the approach grows (+22%), because the same change is spread over
a narrower band. 96 is the largest candidate and does not make the worst
frame worse, so it is the one. Levels 1 and 2 keep their bands. A ring too
short for it (a weak PC's) keeps a band: the start is at most three quarters
of the way to the band's end.

Pinned by `morph::tests::level_0_stands_exactly_on_the_grid_near_the_eye`:
real level-0 nodes around eyes on the terraces and above them; every vertex
with a morph target within `NEAR_EXACT` of the eye, by the metric (the
vertical part included), has factor 0.

#### 9.6.2 The near field in every direction, and the morph's tilt (acceptance tour, 2026-11-27)

**What the tour found.** 9.6.1 made the near field exact *by the metric*,
and the metric was `max(horizontal, 2 x vertical)` all the way to the eye:
96 blocks ahead, but only 48 below or above. Standing on the highest peak
near the origin and looking down, ground 90 blocks away in a straight line
and 75 below had metric 149 and was drawn at its parent's heights -- the
thin brown slivers and grass slabs of 9.6.1 again; morph against no morph
differed on 12-54% of the pixels of every look from the peak, and 20%
looking up a face from its foot. The selection had the same shape: level 0
reached only 80 blocks up and down (5 chunks), so ground 81-96 blocks
straight down was level 1 whatever the morph did.

**The rule: height counts once in the near field.** The selection's
vertical distance becomes `max(dy, squash * (dy - shift))` (chunks,
`node::squashed_gap`), and the morph's is the same line continued between
chunks (`morph::squashed_height`, blocks; `morph.wgsl` with the shift in
`MorphParams::shift`). `shift` is the least whole number of chunks for which
the two parts meet at `NEAR_FIELD_CHUNKS` (6, i.e. `NEAR_EXACT`'s 96 blocks,
now one constant): 3 at the game's squash of 2, so the metric is `|dy|`
out to 96 blocks and `2|dy| - 96` beyond. Then:

- **Within 96 blocks in a straight line the metric is at most the
  distance** (`max(h, |v|) <= sqrt(h^2 + v^2)`), so level 0's band, which
  starts at 96, never reaches that ground, in any direction.
- **Every ring's vertical reach moves out by the same whole 48 blocks**:
  level 0 to 128 (was 80), level 1 to 192 (144), level 2 to 304 (256);
  the cube of the outer reach is untouched. The rings keep their
  thickness, so the bands are the same numbers of the metric (96-128,
  224-256, 416-480) and neighbours stay one level apart at every squash
  (`in_three_dimensions_the_rings_still_tile_and_stay_balanced`, squash 1 to
  4: a whole-chunk shift rounds every ring alike).
- **The morph still ends before every swap.** The margins it is derived
  from (`outer_margin`, `inner_reach`) bound the metric's steepness, and
  this metric is never steeper than the squash; the morph and the selection
  are still one metric, so a swap happens where the morph has finished
  (`every_node_is_fully_morphed_at_the_frame_it_swaps`,
  `no_node_beside_a_finer_one_has_started_to_morph`).

**The alternatives, and why not.** Measuring only the *morph* in true
distance leaves the swaps where the selection makes them: a node would
swap half-morphed (the pops of #380), and level 1 would still draw the
ground 81-96 blocks down. Growing only level 0's vertical reach leaves
level 1 a ring thinner than one of its nodes: a level-2 node beside level 0
vertically, and level 1's band with no room. Winning the coarse rings'
reach back with a steeper squash beyond the near field fails the same way:
the margins scale with the steepness, and at 3x level 1's 32-block band
is gone. A metric that keeps the bands as they are and the one-level
balance moves every ring out by what level 0 gains (each ring must stay as
thick as a node of its level plus its band and margin), so this one -- the
least whole shift -- is the cheapest that does it.

**What it costs** (the selection meshed in full with the morph,
`morph_cost_census`, every node seen or not; and the nodes the cave
culling reaches from the eye, `visibility::visible_nodes`):

| eye | resident nodes | resident triangles | reachable triangles |
|---|---|---|---|
| ground (8, 40, 8) | 13,698 -> 17,156 | 1,758,152 -> 1,871,664 (+6.5%) | 1,500,660 -> 1,500,660 (0) |
| hill (8, 300, 8) | 13,698 -> 17,156 | 1,055,690 -> 1,070,898 (+1.4%) | 1,055,082 -> 1,068,696 (+1.3%) |
| flight (8, 3000, 8) | 14,265 -> 16,722 | 0 -> 0 | 0 -> 0 |
| peak (-960.5, 243.62, -3335.5) | 14,300 -> 17,198 | 2,114,632 -> 2,475,094 (+17.0%) | 2,102,388 -> 2,397,122 (+14.0%) |

The added nodes are mostly air and rock (no mesh); at the ground eye the
added triangles are level 0's caves 80-128 blocks under the eye (level 0
from 490,758 to 591,866), and the cave culling reaches none of them: the
ground eye can draw exactly the triangles it could before. At the hill eye,
280 blocks over the ground, level 2's added reach takes some ground over
from level 3 (level 2 from 553,002 to 569,040 reachable, level 3 from
502,080 to 499,656). At the peak the added triangles are the point: level
0 from 217,510 to 610,010 reachable (level 1 from 729,140 to 660,628) --
the slope under the peak drawn at full detail instead of morphed to
level 1.

**The cracks: the morph tilts a top face, and the arena culled it.** At the
cliff the tour stood under, lines of sky one pixel tall showed along the
top edges of blocks about 100 blocks away, under the wall behind them --
inside level 0's band, and gone without the morph. A top face's corners
move up by `delta * factor`, each at its own factor, so inside a band the
face tilts: up away from the eye, `delta / 32` per block at level 0. Seen
from 100 blocks, a face tilted that much faces a camera standing several
blocks *below* it, and `arena::faces_facing` -- which drops every top face
of a node the camera stands under, as a face in its axis plane could not
show -- dropped it: the ray passed over the riser in front, under the foot
of the riser behind (which starts at the morphed top) and out to the sky
(traced by a CPU raycast against the morphed mesh, with and without that
culling). **The fix: a node that may be in its level's band is drawn with
its top faces whatever the box says** (`arena::morph_may_tilt`,
`faces_facing_morphed`): a face tilts only where its corners' factors
differ, which needs one inside the band by horizontal distance, so the test
is the box's horizontal distances against the band -- conservative, and no
second copy of the metric. The GPU's back-face culling still drops the
faces that do face away; what it costs is the vertex stage over those top
faces, which are back-facing but where the morph tilts them: among the
triangles the cave culling reaches, none more at the hill, flight and peak
eyes, 6,290 more at the ground eye (0.4%), and the most where the camera
stands low among slopes inside a band -- 37,520 at the cliff (3.7%), 85,234
at the foot of the face (5.7%).

**What the near field costs the streaming, and what pays for it.** The
quiet M3 bench of this section's first version (main against it, two runs
each) found the gate within noise but the streaming slower: toward the peak
the swap lag's p99 224 and 223 ms against main's 152 and 152, the low
flight's worst frame 18.1 and 20.7 ms against 10.7 and 11.2, and in one of
two low flights a hole of a pixel under a late swap (FLICKER 2; main 0).
Replayed without a GPU (`streaming::tests::streaming_work_report`: the
flights' eye at 60 frames a second, the game's selection and search, every
node a search asks for built by the pool's own job and timed, each batch run
through a modelled pool of 7 workers), the bigger rings asked for 28% more
jobs on the low flight and 36% more toward the peak -- level 0 and 1 ground
under the flight (the near field itself), rock reached through deeper caves,
air -- for 54% more job time there, and every search took 15% longer. Three
changes pay for it, none of them specific to the near field:

- **A node the ground does not reach into skips the morph**
  (`morph::node_columns`): with every column's top under its rows, or every
  top and floor over them, the mesher would key nothing in it, so it is
  built without the morph's purity checks and its parent's generation and
  mesh -- the same mesh, byte for byte
  (`a_node_the_ground_does_not_reach_into_has_nothing_to_morph`). A rock
  node's job: 2.7 to 1.8 ms on the low flight, 8.0 to 5.2 toward the peak.
  The trees of its footprint still ride the morph (`morph::tree_columns`):
  such a node draws them when a cave gives it faces, and left without the
  columns they stayed put while the ground's copy moved -- 7.2% of the
  trees' pixels changed at the 288 m swap (`a_forest_swaps_nothing_at_its_ring_edges`
  caught it).
- **The pool is asked for what a swap waits for first, one swap after
  another** (`mesh::job_order`): what replaces a drawn node and the
  bare nodes beside a held one, grouped by the swap they finish, the nearest
  swap first; then the rest nearest first. By distance alone a swap waited
  behind the air, rock and new ground a search also asked for, much of it
  nearer than the ring edges where the swaps are, and its eight children
  were spread over the batch. (§9.31 turned the two round: new ground first,
  now that a search asks for no air; a swap's nodes are still together.)
- **The visibility search answers its neighbours in place**
  (`visibility::Index::neighbours`, no allocation per step): a search is 24%
  faster, 43 ms toward the peak where main's takes 49.

Modelled lag of every swap that waits for a job (search plus jobs; ms,
p50/p90/p99/max; main `f9a83f1`):

| flight | main | this section's first version | now |
|---|---|---|---|
| low | 53/110/165/204 | 58/109/180/225 | 45/75/119/130 |
| toward the peak | 54/64/102/166 | 63/86/142/205 | 49/70/118/145 |
| down | 55/73/474/699 | 64/90/292/717 | 49/77/206/583 |

The model leaves out the frames between a search and its answer and
between a mesh and its upload, so its numbers are lower than the bench's;
its ratio for the first version toward the peak (p99 1.39 times main's) is
the bench's (1.47) within the noise of two runs. What is left is toward the
peak, p90 and p99 6 and 16 ms over main's: the swaps the taller rings make
on a mountain. Not modelled: the main thread's frame time (the low flight's
worst frames), which the bench measures.

**What this does not fix: a closing step can overshoot where the metric's
vertical part rules.** The tour's other crack -- four pixels of sky on a
level-1 top at the ridge (stand -3072,-3232, looking W), 218 blocks away
and 126 below -- is a different class, traced the same way (a CPU raycast
against the morphed mesh, under the metric as it was): two neighbouring
columns whose tops meet at full morph, rows 17 and 15 both going to 18. With
one factor they meet from below; but the factor is taken at each vertex, and
where the vertical part of the metric is the larger one the lower corner is
further from the eye and runs ahead -- factor 1.0 at row 15 against 0.913 at
row 17 -- so the lower top passes the higher by 0.09 blocks, the riser
between them turns inside out (culled), and nothing faces the camera across
the gap. The closure tests hold every vertex at one factor, which is why
they pass. Under this section's metric that spot is no longer in a band
(metric 218, level 1's band starts at 224), but the class remains wherever
the vertical part rules inside a band: looking steeply down or up -- by
more than 30 to 37 degrees -- at ground in a band (96-112 blocks away
vertically for level 0, 160-176 for level 1, 256-288 for level 2). The fix proposed here: take the
vertical part from the vertex's parent-level node rather than from the
vertex -- the distance from the eye to that node's slab of rows. It is the
unit the selection swaps, so the morph still ends before every swap (the
swap is decided on that same slab); every vertex of a vertical line inside
the slab then has one factor, so no step can overshoot; siblings and
horizontal neighbours share the slab; and a vertex on a slab's floor does
not move (the knot rule), so the jump between slabs moves nothing. It needs
the slab in `mesh.wgsl` and `trees.wgsl` (from the node's origin and level)
and the CPU twin and its tests moved to it. **Built in §9.6.3** (#460),
when the class showed on the gate's down flight.

**Pinned by**: `node::tests::no_coarse_node_comes_into_the_near_field` and
`height_counts_once_in_the_near_field_and_squashed_beyond`;
`morph::tests::the_metric_is_the_selections_distance`,
`level_0_does_not_move_within_the_near_field_in_true_distance` and
`level_0_stands_exactly_on_the_grid_within_the_near_field_in_true_distance`
(real nodes from the peak and the foot of the face);
`arena::tests::a_top_face_the_morph_tilts_toward_the_camera_is_drawn`;
`morph::tests::a_node_the_ground_does_not_reach_into_has_nothing_to_morph`;
`streaming::tests::what_a_swap_waits_for_is_asked_for_first` and
`beside_held_is_every_node_beside_one_of_them` (the streaming's cost is
measured, not asserted: `streaming_work_report`); and two GPU tests, `the_near_field_is_level_0_in_every_direction` (the peak looking
down and the face looking up, the game's frame against level 0 alone, a
knife-edge fog at 94 blocks turning everything further into the sky's
colour in both: no pixel nearer may differ) and
`the_morph_opens_no_crack_at_the_cliff` (the tour's own pose and size: no
pixel of sky between land above and below where a raycast through it finds
level-0 ground).

#### 9.6.3 No wall turns over: the vertical part is the slab's (#460)

**What showed.** The gate's down flight (`--eye 8,450,8 --look
0.4,-0.8,0.2`) passes eye (137.11, 191.78, 72.55) at about 12.33 s, and
there a line of single see-through pixels ran across a level-1 pit floor
240 blocks out -- (1902, 925) to (1906, 929) at 1920 x 1080 -- in the
frame in flight and in the finished frame alike, so none of the flight's
counters saw it (they hold a frame against the finished frame at its eye);
#458's down-flight FLICKER led to it. Settled from nothing with main's
rule, that frame shows 9 such pixels: the line and four more.

**The cause, traced** (a CPU raycast against the morphed meshes of the
eye's selection, `mesh.wgsl`'s vertex transform with the crack seal, the
arena's culling and back-face culling; it reproduces the five pixels
exactly). Node level 1 (2, 0, 7), rows 0 to 32, 172 blocks under the eye
-- where the metric's vertical part rules and changes the factor by 1/16 a
block. A +z wall at z = 226 between a pit-floor column at row 16 and one at
row 17, both closing to their parent's floor at row 20 (deltas 4 and 3):
with the factor taken at each vertex the foot, further from the eye, stood
at 0.986 and the top at 0.924, so the foot came to 19.945 and the top to
19.771 -- 0.17 blocks under it. The wall turned over: it now faces -z,
toward the eye. And `arena::faces_facing` keeps a node's walls by the way
they face as built: with the eye at z 72 and the node from z 224, it drops
every +z face of the node. Nothing covered the gap. Not the crack seal (the
same pixels with `CRACK_SEAL` at 0) and not a latent riser (an ordinary
riser's quad); without the arena's culling, or without the morph, none. It
is §9.6.2's closing step that overshoots -- there the turned wall was
culled the same way.

**The rule: the morph metric's vertical part is the distance from the eye
to the vertex's slab** -- the rows of the parent-level node holding the
node that draws it (`morph::slab_gap`, `slab_height`: 32, 64 and 128 blocks
for levels 0, 1 and 2). `morph::morph_metric(at, row, level, eye, squash)`
takes a row of that node; `morph.wgsl`'s `morph_factor(at, row, level)`
does the same (on the GPU, held to the twin by `morph_parity` since #475),
`mesh.wgsl` passing the node's floor (its origin, relative to
the render anchor -- a multiple of 4,096, so every slab is found exactly)
and `trees.wgsl` the block under the trunk (a row of the node that draws the
ground's top there, whichever node draws the tree, so a tree and the top
under it keep one factor). Then:

- **Every vertex of a vertical line inside a slab has one factor**, so the
  corners of a wall move in the order they were built: the morph is the
  uniform-factor morph along every line, which the closure tests hold at
  every factor, and a wall's two edges each keep their order -- each of its
  triangles keeps its winding. No wall turns over, from any eye, and the
  arena's culling by built direction stays exact. A top face cannot turn
  (its corners move only up); it can tilt, which §9.6.2's `morph_may_tilt`
  already covers.
- **Watertight where slabs meet.** Two siblings share their parent's slab.
  At a parent's floor nothing moves that the node below draws: no column
  morphs across it (its target is clamped into the parent node holding its
  top, and a top on the floor keeps its height) and a riser vertex on it
  stays on its row (`riser_in_rows`' knot). What does move at such a row --
  the foot of a riser whose top rises, the latent riser under it -- is drawn
  by the node above, in the slab above. So no vertex that moves is drawn
  by two nodes with two factors.
- **The morph still ends before every swap and starts after every finer
  neighbour.** A node is replaced by its parent exactly when the selection
  finds the parent outside the node's ring, measured to the parent's
  nearest rows: this gap. The slab's gap is never more than a vertex's own
  height over or under the eye, so the metric is never more than it was
  (a factor 0 where it was 0 -- beside a finer node, in the near field),
  and never less than the selection's distance of the parent (a factor 1 at
  the swap). `every_node_is_fully_morphed_at_the_frame_it_swaps`,
  `no_node_beside_a_finer_one_has_started_to_morph` and the near-field
  tests run unchanged on the new metric and pass.

**What it changes on screen.** Where the vertical part rules, a node's
deeper rows used to morph ahead of the selection: at the crack's eye the
pit floor stood at metric 248 to 288 by its own heights -- most of the way
to level 2 -- while the selection, measuring the node's parent (rows 0 to
64, 128 blocks under the eye), had it near level 1's inner edge. Now its
metric is 160 to 197 and it is drawn at its own level, as selected. Nothing
of the mesher changes (the same vertices and triangles at every eye), and
no golden moved: all 44 pass against the committed images.

**Pinned by** (each seen to fail with the vertical part taken at the vertex
again): `morph::tests::the_morph_turns_no_wall_over` (real nodes of levels
0-2, the steep mountain's and the pits near the spawn, from 1,404 eyes over,
under and beside them across each band: 12,952 walls moving by a factor of
their own, none turned) and `the_down_flights_pit_floor_turns_no_wall_over`
(node (2, 0, 7) from the flight's eyes 12.22 to 12.44 s);
`the_metric_is_the_selections_distance` (the slab's gap, its height per
level); and two GPU tests, ignored for their minutes:
`flight::tests::the_down_flights_pit_floor_shows_nothing_through_it_settled`
(the flight's eyes 12.32 to 12.41 s settled from nothing: no pixel showing
nothing with land on its four sides, `flight::see_through_pixels` -- 9 with
the vertex's own height in `morph.wgsl`; since #474 no enclosed pixel of
any size, §9.8) and
`settled_frames_show_nothing_through_land` (the gate's three eyes four ways,
and along its four flights with `CUBARA_SETTLED_EVERY`; looking level and
counting holes in the ground only since #461, §9.8).

**Found by that check, and what it was** (#461): at the gate's ground eye
(8, 40, 8), looking as `--bench gate` does, 2 or 3 single see-through pixels
in each of the four directions (10 in all), each just under a far ridge's
skyline. Not holes: slivers of sky between two edges at different depths
that a pitched look leans across one another, the drawn ground's own
outline, and one pixel under a tree's canopy (§9.8). The settled check now
looks level, where only a hole can enclose sky, and leaves the trees aside;
this section's pit floor keeps its own pitched test, which looks down at a
hole.

### 9.7 One tree at every distance (#433, items 2 to 4)

The ground was made the same at every level by §9.3 to §9.6; the trees on
it were not. Level 0 draws a tree as blocks in its chunk's mesh, levels 1
and 2 as an instance of one oak model, level 3 as two boxes (#332). An
audit of the render path (2026-11-20) found what the owner sees change at
a ring edge while flying toward a wood: every instance stood five blocks
tall, whatever the tree's own trunk (four to six); instances were lit
flat, without the shade level 0 bakes under the canopy and at the trunk's
foot; and at 512 m a square box replaced the canopy's rounded outline.
Trees past the voxel rings (#433 item 1) wait on the far terrain (#422)
and are not part of this.

**The measurement** (`crates/render/tests/lod_consistency/trees.rs`, no
GPU): 48 trees the default world grows, drawn from a printed seed, sixteen
each on level ground (the 25 columns under the canopy at one height),
gentle (one or two blocks between them) and steep (three or more). Each is
drawn as every representation draws it -- level 0 from the game's own
chunk meshes, an instance from the game's own model where the game places
it -- and compared tree by tree: the tree's top and foot in blocks; its
outline from five views (three level, two from above) rasterised at an
eighth of a block, as the area one drawing covers and the other does not;
and its brightness, as the mean colour each view sees of it and per face
direction (T3 per tree), /255 in linear light. Each ring edge is compared
as it swaps: the near level at the end of its band against the far level.

**Before** (main at `c5b37e6`; mean over the trees / the worst tree):

| | top, blocks | outline, worst view, square blocks | seen colour, /255 | T3, worst direction |
|---|---|---|---|---|
| 160 m: level 1 against level 0 | 0.65 / 2 (27 of 48 move) | 9.8 / 25.8 | 4.0 / 6.7 | 3.8 / 6.3 |
| 288 m: level 2 against level 1 at full morph | 0.40 / 2 (16 move) | 4.6 / 23.0 | 0.0 | 0.0 |
| 512 m: level 3 against level 2 at full morph | 0.85 / 6 (25 move) | 18.5 / 61.2 | 1.5 / 1.6 | 1.5 / 1.5 |

On level ground the 160 m edge moved 9 of 16 canopies a block (the height)
and brightened every tree by 4/255 (the shade); the 512 m edge changed
every outline by 14 square blocks (the box's corners). The 288 m edge
changed only where the ground did: the distance morph moved the ground
under a tree to its parent's height and left the tree where it was, and
the swap put it back on its ground.

**The rule: one tree shape, meshed once per height by the mesher level 0
uses, riding the ground it stands on.** (`cubara_render::trees`,
`cubara_world::mesh::node_trees`.)

- **Its own height** (item 2). `TreeShapes` reads the oak's trunk heights
  from `oak.ron`, and there is one model of each: the oak `h` blocks tall,
  `tree_part_at` meshed by the voxel mesher (`build_oak_mesh`). An
  instance carries its tree's height (`TreePlacement`), from the site the
  world places (`WorldGen::node_trees`, which already had it), and the
  arena files it under that height's model: one draw per model and
  height with instances. No second generator (Rule 5): the shape is
  `tree_part_at`, the height and the canopy are the site's.
- **Its own shade** (item 3). The mesher bakes AO by the corner rule a
  level-0 tree gets (`face_ao_of`), and the model keeps it, per vertex, as
  `Vertex::openness`; `trees.wgsl` lights it by `mix(ao_floor, 1, open)`
  as `mesh.wgsl` lights a block. The tree is meshed standing on a layer of
  the block it grows on, whose faces are then left out, so the foot of its
  trunk is shaded as level 0 shades it on level ground.
- **Its own outline** (item 4). Level 3 draws the oak's **silhouette**
  (`build_silhouette_mesh`): the oak's surface merged into as few quads as
  it takes, the same faces and so the same outline from every side, each
  face direction and texture one flat colour -- the texture's mean, shaded
  by the area mean of the oak's openness there. `mix` is linear in the
  openness, so per direction it is the oak's own colour. Two boxes the size
  of the tree had a square canopy where the tree's is rounded.
- **Riding the ground** (the 288 m and 512 m jumps). A coarse node's tree
  takes the morph of the column its trunk stands on, read off the node's
  own `MorphColumns` -- the ones its mesh is built with, worked out once
  for both (`NodeTree::morph`) -- and `trees.wgsl` moves it by the factor
  `mesh.wgsl` moves the ground by. That factor is now one WGSL function
  both shaders include (`morph.wgsl`); `mesh.wgsl` calls it where it wrote
  it out (two pixels of the goldens moved by one level). The instance packs
  its node's slot, the morph's level and its lift into one word laid out as
  a vertex's word 2, so it stays 16 bytes.
- **Handed over as the half that faces the eye** (#365). Culling by direction,
  as the voxels' nodes have it, would take a draw per direction and per quarter
  turn, a few trees each. So a model lies on the GPU as *slots* of two faces that
  no eye sees both (`face_slots`): one looks along an axis' positive way, the
  other the opposite way, and it does not lie past the first. The vertex stage
  takes the one on the eye's side, found in the tree's own frame with its turn
  taken back (`trees.wgsl`'s `facing`). As many draws as before, nothing for the
  CPU to sort, half the triangles and half the corners; what is left out was
  culled before, so no pixel changes. Within each way the faces keep the model's
  order: where two boxes of a crown share a plane, the first drawn shows.
- **Its haze at its corners** (#365). A model's fragment stage worked out the
  edge fog, the height haze and the sky's colour at every pixel, out of the
  frame's uniform -- right for a few hundred lone oaks, but a wood covers much of
  the screen, and on the M3 a fragment stage that reads the frame costs in one
  step what nothing else in it does (`BENCHMARKS.md` ⁶⁰; the voxels and the far
  terrain shade at their corners for it). Now a corner hands on what is left of
  its texture's colour (light, AO and what the haze lets through, in one) and the
  haze's own light, and a pixel is one sample, a product and a sum. How far that
  is from the haze at every pixel, for the woods of all lands and the lone oak,
  all round the eye, at five hours (a test holds it,
  `near_trees_haze_stays_within_its_bound_at_every_hour_and_distance`): no pixel
  more than 2 of 255 off from 20 to 1,000 blocks, noon to midnight. One exception:
  in the edge fog, which stands that near only while no far land is drawn yet, the
  haze is all of a tree's colour, and a face that crosses the horizon at sunset,
  where the sky's colour bends, shows it: 1.5 of a thousand pixels of trees more
  than 3 off at 19:30, the worst 5. That fog has a bound of its own: 2 of a
  thousand more than 3 off, none more than 6.

**After** (this rule; the same 48 trees):

| | top, blocks | outline, worst view | seen colour | T3, worst direction |
|---|---|---|---|---|
| 160 m: level 1 against level 0 | 0.25 / 1 (12 move) | 3.3 / 23.0 | 0.6 / 4.2 | 1.2 / 4.2 |
| ... level ground, in one chunk (10 trees) | 0 | 0.0 | 0.0 | 0.0 |
| 288 m: level 2 against level 1 at full morph | 0.02 / 1 (1 moves) | 0.2 / 11.5 | 0.0 | 0.0 |
| 512 m: level 3 against level 2 at full morph | 0 | 0.0 | 0.8 / 0.9 | 0.0 |

**On screen** (`golden.rs`'s `a_forest_swaps_nothing_at_its_ring_edges`,
the M3): the densest wood near spawn (15 trees in one level-3 node), each
edge's two frames, the trees' pixels found by drawing each again without
trees. The share of the trees' pixels drawn by one side only, and their
mean colour change on the image's 0-255 scale: 160 m 18.6% and 1.2 on main,
9.1% and 0.8 now; 288 m 10.1% and 1.8, now 2 pixels and 0.0; 512 m 66.1%
and 7.9, now 0.3% and 1.7 (the flat colours against the texture, at a view
where each tree is tens of pixels; at 512 m it is a few, and the texture's
mip is its mean). `forest_level_0..3.png` are the four images.

**What is left, and why it is not here:**

- **The ground under a tree at 160 m.** Level 0 stands a tree on its own
  column, level 1 on its cell's mean, and nothing that stands on a column
  morphs at level 0 (§9.6: "ground that does not morph (beside ... a
  tree)"). On sloping ground a tree moves a block with its ground at the
  swap: 12 of 48 trees, never more than one block, and the harness holds
  the foot to exactly the ground's step (`check`). Moving level-0 trees
  with their column is a change to the morph's rule, its own issue.
- **Level 0's chunk floors.** The level-0 mesher bakes a chunk's AO
  without looking into the next chunk (§9.3), so a tree whose blocks cross
  a chunk's floor (15 of 48) is up to 4.2/255 more open there at level 0
  than the corner rule says; the instance, meshed whole, follows the rule.
  Reported and not held, as the ground harness reports its caves; fixing
  it is the level-0 mesher's. **Closed since** -- #430 fixed the mesher,
  and §9.24 holds these trees to what every other is held to.
- **A slope's own blocks.** On a slope level 0 leaves out the faces of a
  tree that touch the ground beside it, and shades its trunk's foot by the
  uphill column: up to 3.4/255 per direction, and outlines of 1 to 11
  square blocks that the ground itself hides on screen. Held only on level
  ground; the foot and the height are held everywhere, exactly.

**What it costs.** Per tree, the oak models are 170, 178 and 186
triangles (four, five and six blocks tall; 340 to 372 vertices) and the
silhouette 110 for every height (220 vertices), which replaces the two boxes
(24 triangles, 48 vertices). That is the one increase: at the gate's ground
eye (M6, `lod_probe`) 247 level-3 trees are in view on average, so 27,200
triangles (54,300 vertices) where the boxes were 5,900 (11,900), and at the
hill eye 264 of them. Levels 1 and 2 draw 20 and 46 trees in view there,
about 12,000 triangles, as before (the same oak, one model per height now:
three draws where there was one). Six draws where there were two. CPU: one
`MorphColumns` lookup per tree when a node is built (the columns were
already worked out for the mesh); the instance stays 16 bytes. No FPS
number is given here: the gate and flight rows are the lead's, on a quiet
machine on AC power (`--bench gate` and `--bench flight`); the counts above
are what they will show, and the direction to expect is a small cost at
level 3.

**Tests.** `a_tree_is_the_same_tree_at_every_distance` (the check over the
48 trees, bounds in `trees.rs`'s `bounds`, each chosen) and
`the_tree_harness_sees_a_wrong_tree` (one height for all, no shade, a
block aside, a block up, the two boxes: each makes the check fail);
`a_tree_rides_the_ground_under_it` (the tree's morph is the lift of the
top face under its trunk in the game's own node mesh, at levels 1 and 2);
`trees.rs`' unit tests (every model is its tree to the block; the
silhouette has the oak's area and shade per direction in fewer
triangles; the oak is shaded at its foot; the packed word round-trips);
the forest goldens and `a_forest_swaps_nothing_at_its_ring_edges`.

### 9.8 The far terrain on the rule (#422)

The far terrain is drawn as blocks: every quad a flat top at
`quad_top`, a wall wherever two neighbouring tops differ, exactly as tall as
the step, coloured from `ground_faces` and `top_layer`. No second height
function exists and no second colour rule (Rule 5);
`far_study::the_chosen_far_rule_is_the_games` holds the study's copy of the
height rule to `WorldGen::cell_top_sampled`.

**The far height rule is the voxels' rule, whatever that is** (`TopRule`:
the mean, and a summit at the mean of its highest half since #437). Studied
by the swap: coarser minus finer top, per level-0 column, in pixels at the
distance each quad width is first drawn at with quads of 16 pixels at 1080
rows (8 to 16 at 1,032 blocks, then 2,064, 4,128, 8,256; the pixels scale
with `FAR_QUAD_SCALE`, below), on this seed's 40 footprints of four kinds of
terrain (`far_height_rule_study_report`). Pooled over the kinds, per edge:

| rule | surface mean, px | outline mean, px | outline p95, px | peak against level 0, steep ground, blocks (w 8 / 16 / 32 / 64) |
|---|---|---|---|---|
| **TopRule (built; #437's summit)** | +0.1 / +0.1 / +0.2 / +0.2 | -1.9 / -1.2 / -1.4 / -1.2 | 10 / 10.5 / 8.5 / 6.6 | -2.5 / -5.5 / -16 / -40 |
| a summit at its highest sample (#432; built until #437) | +0.1 / +0.2 / +0.4 / +0.4 | -1.1 / -0.6 / -0.6 / -1.0 | 11 / 12.5 / 11.7 / 8.6 | -2.5 / +0.0 / -2.5 / -29 |
| plain mean | -0.0 / -0.0 / +0.0 / +0.0 | -3.0 / -2.2 / -2.0 / -1.4 | 11 / 9.5 / 7.2 / 5.5 | -2.5 / -16.5 / -33 / -48.5 |
| highest, summit among 24 cells | +0.0 / +0.2 / +0.2 / +0.2 | -1.7 / -0.8 / -1.2 / -1.4 | 11 / 11.5 / 11.7 / 9.9 | -2.5 / +0.0 / -2.5 / -29 |
| highest, lift capped at w/4 | +0.0 / +0.1 / +0.1 / +0.3 | -2.3 / -1.6 / -1.5 / -0.9 | 11 / 9.5 / 7.5 / 6.1 | -2.5 / -16.5 / -25 / -40.5 |
| highest, lift capped at w/8 | +0.0 / +0.1 / +0.1 / +0.1 | -2.6 / -1.9 / -1.8 / -1.2 | 11 / 9.5 / 7.2 / 5.5 | -2.5 / -16.5 / -29 / -44.5 |
| TopRule over 8 x 8 samples | +0.1 / +0.1 / +0.2 / +0.2 | -2.0 / -1.2 / -1.3 / -1.2 | 10 / 10 / 8.2 / 5.9 | -2.5 / -6.5 / -19 / -33 |

(Up to 8 blocks every row is the voxels' rule, so the first column of the
peaks is one number.) Every rule keeps the systematic part of the swap under
a pixel; the 95th percentile of the surface's change is 5 to 10 pixels for
all of them and is the slope's own steps, not the rule. The study first
chose the voxels' rule unchanged when that stood a summit at its highest
column: best outline, peaks kept. #437 then lowered the voxels' summit to
the mean of its highest half -- the highest column drew towers the cell's
width on every crest (§9.3) -- and the far terrain follows, because a far
quad of 8 *is* level 3's cell and a second rule above 8 would be a seam at
16. What that costs the far terrain, from the table: a far outline rises
1.2 to 1.9 pixels a swap on the way in where it rose 0.6 to 1.1, and a
sharp peak stands 5.5, 16 and 40 blocks low at quads of 16, 32 and 64
(2 to 5 pixels at the distances those are drawn), growing back a step per
swap. What it buys: the far crests' towers. Around this seed's highest peak
(1,792 blocks square, `summit_lift_report`) the quads standing their own
width or more above all four neighbours were 53, 24 and 9 at quads of 8, 16
and 32 and are 12, 8 and 5 (`a_far_crest_grows_few_towers`); the outline's
95th percentile falls at every edge. The plain mean and the caps still lose
more of a summit than the rule does. The thresholds in the study (region
256, crest margin 32, every 8th line of sight) are chosen, not derived.

**The join.** `far::FINEST_LEVEL` (the coarsest voxel level, 3: cells of 8)
is the finest far patch level at any screen height and quality: on a 1664-row
display the pixel floor let quads of 4 reach out to 1,589 blocks, a fine band
between two coarse ones. `the_far_terrain_is_never_finer_than_the_join`.

**The seam at the join is closed on every side of the box** (2026-11-27,
`far_streaming::the_far_terrain_closes_the_seam_to_the_voxels_on_every_side`,
GPU-free): wherever the far terrain just outside the voxels' box stands
higher than the ground the voxels draw just inside it (level 3's cells, by
`World::certainly_solid_at_v`), the far faces standing on that side and
facing in -- the first ring folded into a skirt, the wall between the quads
on either side -- cover every height between the two, at every block column
of all four sides, for the game's box, view and quad scale at the
player-view tour's stands, at 1,080 and 1,846 rows. It found the box's
corners open (`PROPOSAL_FAR_VIEW.md` §3.4 has the change). The tour's static
pinholes were not the join: every one of them is either another lane's (a
level-3 or level-2 cave window, a crack the distance morph opens) or the
drawn geometry's own outline -- a far or level-3 top a few blocks under
level 0's, with a nearer edge closing the sky round it -- with no far face,
tile, seal or skirt missing (a CPU ray cast of the voxels' and the far
terrain's triangles, placed as the shaders place them, agreed with the GPU
on 2,012 of 2,013 pixels round one of them).

**The settled check's ten pixels at the ground eye were outline too**
(#461). Settled from nothing at the gate's ground eye (8, 40, 8), each of
the four ways pitched as `--bench gate` looks (-0.25), #460's check -- a
pixel showing nothing with land on all four sides,
`flight::see_through_pixels` -- found ten, just under far ridges'
skylines: +x (1807, 214), (149, 267); +z (1831, 147), (1778, 157); -x
(330, 188), (204, 199), (1778, 215); -z (727, 218), (1481, 225), (1393,
235). None is a hole. A CPU model in `f64` of what the game draws there --
the far faces placed as `far.wgsl` places them (join, hidden height,
seal, the tiles' cull), the level-3 nodes the game's mesher makes --
draws nine of them with no GPU, seven from the far terrain alone and two
from level 3 inside the box, 874 and 913 blocks out. Along each far ray a
march over the drawn tops never goes under them: the ray clears the drawn
ground by 0.2 to 2.9 blocks. Through the two level-3 ones no face of level
3's mesh is crossed. No face, wall, skirt, tile or seal is missing: what is
drawn is closed, and the ray passes over it. Each pixel's centre lies 0.01
to 0.2 pixel outside two leaning vertical edges at different depths, in a
sliver of sky between them thinner than a pixel -- at (1807, 214) the x =
1488 end of a -z wall of the level-4 patch (2, 2) (top 177; the quad
beyond it stands at 171) and, 2,247 blocks out, the z = 1472 end of a -x
wall of (3, 2), 0.16 pixel apart. The tenth, (1831, 147), is sky under a
tree's canopy (below).

**Why a pitched look encloses sky that a level one cannot.** Looking level,
every column of the screen is a vertical plane through the eye: the ray
through a pixel and the ray through the pixel above it go the same way
across the ground, the upper one higher, and ground solid from below up to
its top -- every level's and the far terrain's -- stops the lower ray
wherever it stops the upper one. So under a level look a pixel can show
nothing under land only through a hole, or under an overhang. Pitched, the
columns tilt, vertical edges lean across them, and two silhouettes at
different depths can leave a sliver of sky between their edges with land
on all four sides of the one pixel whose centre it crosses. The far terrain
alone, rasterised on the CPU from the ground eye four ways: 8 such pixels
at pitch -0.25, 1 at -0.1, 3 at -0.5, none looking level.

**So the settled check looks level, and counts holes in the ground**
(`flight::tests::settled_frames_show_nothing_through_land`: the gate's
three eyes, four ways each, and every `CUBARA_SETTLED_EVERY` seconds along
the gate's four flights, each look levelled). A pixel it finds counts only
if the same settled frame drawn without the trees' instances still
encloses it (`flight::holes_in_the_ground`, `Renderer::set_trees_shown`,
for measurement only): a hole in the ground is enclosed whatever stands on
it, and sky under a canopy is a tree's outline, #433's measure. The check
of #460's hole keeps its pitch (§9.6.3): a hole shows at any pitch, and
that one is seen looking down. Seen to fail, each injected alone, at the
gate's twelve poses: a far border wall's skirt left out (8 poses red, 1 to
53 pixels), every 16th far wall left out (10 poses, 1 to 87), the join's
skirt off (the hill eye, 2 pixels), every 16th level-3 wall facing along x
left out (7 poses, 2 to 142). Two holes it does not see from these eyes:
the far terrain's crack seal off (its T-junctions leave no pixel open
here), and the morph's old vertical rule (the wall it turns over is seen
looking down, by §9.6.3's test).

**What the outline is, and what this does not change.** Level 0 stops
eight of the ten rays: along them its columns stand above the far quad's
or the level-3 cell's top, which is the mean of the columns (§9.3's
TopRule) and so under a ridge's tallest -- the consistency of the far
terrain and level 3 with level 0 (#423), measured in §9.2 to §9.4 and not
changed here. Through the other two, (727, 218) and (1393, 235), level 0
sees sky as well.

**The one pixel a level look still enclosed is a tree's.** Looking +z from
the ground eye, (1772, 396) showed sky with land on all four sides, under
the canopy of the oak at (-686, 808), 1,059 blocks out -- the same tree as
(1831, 147) pitched. Level 3 stands a tree on the ground level 3 draws
(`WorldGen::node_trees`: its foot on its cell's top, here 159, the mean of
the cell's columns 153 to 162), one block above level 0's column under the
trunk (158); the tree is the oak's own shape (`TreeModel::Silhouette`), so
its whole crown stands a block higher -- its lowest leaf layer at y 163,
level 0's at 162. The ray through that pixel passes at about y 162, under
level 3's crown, where level 0's stops on the leaf (-686, 162, 806). Drawn
without the trees' instances, the frame leaves that pixel open to the sky
above it, so the check does not count it. #433's bounds do not hold this
difference: the tree harness compares each model with level 0's tree on
one foot (`lod_consistency/trees.rs`'s `OUTLINE`), and the far trees'
`FAR_*` bounds (#449) compare the far stand-in with level 3's silhouette,
also on one foot. Where a coarse tree stands is the ground's rule (§9.3):
a level-3 cell's top is the mean of its 64 columns, not the column under
the trunk. Not changed here.

**Since #474 the check counts enclosed holes of any size.** #460's rule
counted a pixel showing nothing only with land on all four sides: a hole
whose pixels each stood alone -- one pixel, a diagonal line. A crack seen
face-on, a 2 x 2 hole, a missing patch or node read 0 (the review of
2026-12-01). A pixel showing nothing now counts when land encloses it: not
4-connected to the frame's border through pixels showing nothing
(`flight::enclosed_nothing`, a flood fill from the border). Under a level
look that is still only a hole or an overhang, by the argument above, now
of any size. Sky the world itself encloses -- an arch's window, the sky
under an overhang -- is told apart by a ray through the pixel's centre
against level 0 (`flight::meets_ground`: `WorldGen::is_solid`, caves
carved, trees aside, out to the far terrain's reach): through a hole level
0's ground is behind the pixel, through an arch it is not. Never by a
size: a missing patch and an arch's window can be the same size on screen.
Measured on main (`244c2d3`, the M3) before switching: the twelve level
poses enclose 16 pixels with the trees drawn (#460's rule saw 4 of them) --
runs of 2 to 7 under canopies, among them (1772, 396) above -- and none
without the trees; the down flight's five pitched poses show land on every
pixel. So both checks pass on the rule, and no ray was needed on main.
With every 61st voxel node left undrawn, both go red, by 89 to 31,437
pixels a frame, every one with level 0's ground behind it; #460's rule saw
a few stray pixels at the holes' rims, and none in four of the nine red
frames. No rule of this kind sees a crack that opens onto the sky at its
top: only a frame to hold it against can.

**What a top wears.** The voxels' rule for it (`top_block`, §9.6), read
through `WorldGen::top_layer`: what level 0 shows from above one of the
quad's columns, the column picked by the cell's hash (`top_pick`, the one
pick for both) -- the surface block, or the floor of a pit a cave has opened
(`pit_floor`, the one place a floor is found), soil or stone by its depth.
A far quad of 8 visits the 64 columns the level-3 cell does, in the same
order, with the same hash: **it wears what that cell wears, cell for cell**
(`a_far_top_wears_what_the_voxel_cell_wears`, against the node the game
generates), so the hand-over to level 3 changes no top's colour. Wider
quads pick among their 4 x 4 sample columns, as their tops are sampled:
1,010, 261 and 66 quads of 8, 16 and 32 show a floor where the ground's
6.17% of pit columns says 1,010.5, 252.6 and 63.2
(`a_far_top_shows_pit_floors_in_the_share_level_0_does`). Before this the
far terrain drew every top as the surface block, and a mountain's grey
patches appeared at the join. A quad is one pick, not a blend of its
samples: a quad of 32 that shows a floor is grey over all 32 blocks where
level 3 will show four or five grey cells of 8, so the share is right at
every width and the grain is the quad's. A wall is still the blend of its
footprint's risers (below). An ore is stone to every far face.

**What is guaranteed** (every claim is a test; the numbers are this seed's
worst footprint, `far_rows_report`):

| | far quads of 8 (= level 3's cells) | far quads of 16 |
|---|---|---|
| top = level 0's ground by the rule | exactly `cell_top + 1` | `cell_top_sampled(.., 4) + 1` |
| a summit | level 3's bounds: never above level 0's, at most 6 blocks under on a footprint and 2.5 in the mean (measured 2.13 over 15; `the_far_terrain_keeps_level_0s_shape`) | not guaranteed: sampled, 3 to 37 blocks under on mountain footprints |
| mean column against level 0 | within 0.3 block | within 2.5 (measured -1.3 to +1.9) |
| skyline mean distance | within 7.5 blocks | within 18 (measured 17.3, cliffs) |
| colour T3, tops / sides | 2.4 / 1.1 of 255 | 2.6 / 2.4 (bounds 3.0 / 3.25, level 3's) |
| stone share of the walls, per footprint | within 0.3 points | within 1.1 (bound 1.25) |
| soil share, per kind | within 2.1 points | within 3.8 (bound 5) |
| what a top wears | the level-3 cell's, cell for cell | a floor in the share the ground is pit, within a fifth |

**Approximated, and how far.** A wall's colour is one mix per quad and
direction from 4 x 4 sample columns (2 x 2 above 16 blocks), by depth below
each column's own surface (#423 decision 2), so a tall far wall is not banded
as the blocks behind it are. At quads of 32 the stone and soil share of the
walls are up to 5 points off on mountain footprints, and the quads of 64 have
too few walls in a footprint to measure; both are indications, not
guarantees. A quad of 16 can leave a direction level 0 has without a wall of
its own (one cliff footprint of forty). Far quads of 2 and 4 exist only in
tests: the join clamp never draws them. The consistency harness's surface
term does not see the tops over pits (a quad over a carved column is in the
cave term, §9.2); the two tests above are what hold them.

**What the far terrain costs, and why** (M3, 1920x1080, Medium, the gate's
eyes; single runs on a machine that was not quiet, so the differences count
and the absolute numbers do not -- the formal rows are `BENCHMARKS.md`'s).
The blocks cost 0.99 ms a frame at the ground eye and 1.15 ms at the hill
eye, where the smooth surface they replace cost about 0.29 ms. Found by
switching parts of the pass off, since this backend's GPU timestamps are
invalid:

| the far pass, changed | ground eye, ms | hill eye, ms |
|---|--:|--:|
| as built | 0.99 | 1.15 |
| every vertex sent off screen (full vertex shader, nothing rasterised) | 0.82 | |
| the vertex shader returning at once (no buffer read, no light, no fog) | 0.84 | 0.86 |
| the same, one vertex a face (the index buffer pointing all six at it) | 0.25 at the flight eye, of 0.55 | |
| half the pixels (960x540, the same patches) | unchanged at the flight eye | |
| a shared-corner mesh of the same quads, trivial shader (below) | 0.51 | 0.52 |

So it is **the number of vertices the GPU is asked to shade, at about 0.4 ns
each whatever the shader does** -- not the storage-buffer fetch, not the
light or the fog, not overdraw or fill (0.15 to 0.29 ms is all the
rasteriser's), not the draws (five to seven). A face is four vertices of its
own, a quad has about two faces that can face the eye, and a run is padded
to its class: about 9 vertices a quad, 1.96 million a frame, where the
smooth surface shared one vertex among four quads. Vertices are reused only within
some 64 of the index stream (measured: the second triangle of each face
pointed 16 faces back costs next to nothing, 32 faces back half again).

**What was done about it: one number, `far_streaming::FAR_QUAD_SCALE`.**
The owner left the size of a far quad to the engine (2026-11-21: "as long
as it is good"). The constant multiplies every pixel size a quality names
-- its quads, its error bound and its floor -- so Medium's quads of 16
pixels are quads of 48 at 3; `--far-quad-scale F` overrides it for the
window, `--bench`, a flight and `--screenshot`, which is how the sizes below
were measured. It is the only lever of the three found that both holds the
gate and is watertight:

| scale | Medium, ground / hill FPS | High, ground / hill FPS | the gate | patches selected / in view (Medium, ground eye) | far triangles | far vertices issued | holes, low flight / toward the mountain |
|---|--:|--:|---|--:|--:|--:|---|
| x1 (the quality's own sizes; as first built) | 636 / 577 | | not met at any quality | | | 1.96 M | |
| x2.5 | 1,080 / 1,035 | 988 / 944 | met at Medium | 163 / 56 | 244,604 | 591,064 | 0 of 1,195 / 0 of 1,798 |
| **x3 (the default until the tiles below)** | 1,152 / 1,124 | 1,028 / 983 | met at Medium | 127 / 44 | 192,333 | 467,201 | 0 of 1,194 / 0 of 1,798 |
| x3.5 | not run: the gate stops at High | 1,059 / 1,013 | met at High | 181 / 61 at High | 263,342 at High | 637,284 at High | 0 of 1,195 / 0 of 1,799 |

(M3 on battery, the machine in use and other sessions running: **not
quiet**, single runs, so the patch, triangle and vertex counts are exact and
the frame rates are not `BENCHMARKS.md` rows. The flights fly High. At 2.5
the hill eye held the gate by 3.5% there.)

**The quiet bench chose 3** (`BENCHMARKS.md` footnote 96: AC power, no
agents, five quiet minutes, two runs of each, alternating; Medium, ground /
hill FPS; since the far terrain is culled by tiles the scale is 2.7, below). Main: 1,052 / 1,074 and 1,049 / 1,055. At 2.5: 1,070 / 1,081 and
1,036 / 1,034 -- it holds, by 3.5% at the hill eye, and stands below main
there. At 3: 1,153 / 1,161 and 1,121 / 1,130, 7% over main at the hill eye.
Both fly with no hole and with 1 or 2 stale frames where main has 16.

A shared-vertex mesh (`feat/422-far-mesh-cost`, not landed) issued fewer
vertices at 1.5 than this mesh at 2.5 (488,357 against 595,612 at the hill
eye, Medium) but twice the indices (1.88 million against 0.89), and measured
860 / 860 FPS at the hill eye against 1,036 / 1,034 in the same quiet window:
the far pass's cost follows the triangles it draws, not the vertices it
shades. A finer far terrain needs fewer triangles.

- **Shared corners** (four vertices a quad in one fixed index list, each
  face's colour carried flat from a corner of its own) were built on a
  branch after the prototype above (`wip/435-shared-corners`): 1.96 to 0.93
  million vertices a frame, the gate's ground / hill eyes from 636 / 577 to
  739 / 691 FPS at x1. Not landed: risers of different heights that share
  a column's corners leave T-junctions, and the low flight showed holes in
  22 to 27 of 1,200 frames where the mesh here shows none. Four vertices a
  quad is the least blocks can have, and it still needs quads twice as wide
  to hold the gate.
- **Not drawing what is hidden** helps one eye only: from the ground eye 11
  to 21% of the patches the frustum passes leave a pixel on screen (two
  directions, at High), from the hill eye 83 to 92% -- and the hill eye is
  the one the gate turns on.

What a wider quad changes besides the count: the quads of 8 that equal
level 3's cells are drawn only where the error bound splits that far (a
quad of 8 is 8 pixels wide at the join at 1080 rows; at 2.5 the distance
rule alone draws quads of 32 there), so the hand-over to level 3 is from
quads two levels coarser over smooth ground. The exactness of a quad of 8
is a property of the rule and stands; how much ground is drawn with it is
what the scale trades.

**Fewer triangles: the far terrain culled by tiles** (2026-11-25). The
census first (`far_census_by_kind`, `far_census_visible` in
`crates/app/src/far_census.rs`; Medium, 1920x1080, the bench's 40
directions at each gate eye, per frame; the renderer's own functions for
what is drawn). Before, at the hill eye -- the gate's lowest -- by scale:

| scale | patches | triangles | vertices issued | tops | walls +x / -x / +z / -z | edge walls | facing the eye, on screen | facing away | off screen | no area |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| x1 | 216 | 894,968 | 2,143,303 | 441,907 | 105,336 / 108,945 / 31,147 / 177,893 | 29,739 | 80.8% | 3.3% | 15.2% | 0.8% |
| x1.5 | 119 | 503,831 | 1,217,861 | 244,224 | 64,101 / 58,560 / 20,425 / 99,584 | 16,938 | 74.6% | 4.2% | 20.1% | 1.1% |
| x2 | 105 | 447,941 | 1,082,877 | 215,808 | 57,233 / 52,524 / 19,398 / 87,860 | 15,119 | 73.3% | 4.6% | 21.2% | 0.9% |
| x2.5 | 57 | 246,462 | 595,612 | 116,070 | 32,078 / 29,277 / 13,315 / 47,221 | 8,501 | 67.6% | 6.0% | 25.5% | 0.9% |
| x3 (as built) | 44 | 193,641 | 470,415 | 90,214 | 25,966 / 22,367 / 12,677 / 35,670 | 6,746 | 63.5% | 6.6% | 28.7% | 1.2% |

(The ground eye draws within 1% of these counts, with 22% of its triangles
facing away -- the tops of hills above it; the flight eye 75 to 78% of them,
none facing away.)

- **Merging does not pay.** The faces of the patches in view, meshed with
  other rules (`merged_counts`): equal tops and walls merged across
  `far::JOIN_GRID`, which today keeps every quad of 16 blocks and wider a
  face of its own, 1% fewer; merged whatever they wear (which would need a
  colour per pixel), 4 to 5%; and with faces reaching into the ground
  besides (a top on under higher quads, a wall down past the lower top), 9
  to 11%. At the far terrain's quads the ground is too rough for faces to
  meet at one height.
- **Most of what is drawn is not seen.** A software depth buffer of
  everything drawn (`far_census_visible`, every fourth direction): of the
  hill eye's triangles that face the eye on screen at x3, one in six owns a
  pixel (20,135 of 124,164, no voxels drawn); at the ground eye one in 25.
  A patch is drawn whole or not at all, and the patches across the edges
  of the view and beside the eye are much of the waste; the rest is behind
  nearer ground.

**The cull** (`cubara_render::far::cull_runs`): a patch's faces are stored
by direction group, and in each group by **tile** -- 4 x 4 quads,
`far::TILE_QUADS` -- the tile of the quad a face belongs to (a wall's is the
higher of its two quads). Each frame, of every patch the frustum passes,
each tile is tested against the frustum (unless the patch is wholly inside
it, or the voxels' box reaches the tile: the join moves those corners, and a
tile's box is of where they were) and its groups against the eye: a wall
group by the side of the tile's
box the eye is on, as a patch's were; and the tops, which face the eye only
from above, are left out of a tile whose lowest top is above the eye --
unless the voxels' box reaches the tile, where the join may fold a top into
a wall. Kept segments that lie next to each other in the buffer are one run.
Both tests are exact, so no face that shows is left out:
`every_level_of_far_culling_draws_the_same_pixels` draws the far terrain by
tiles and by whole patches from the ground and hill eyes and low among the
mountains, and the pictures must be equal pixel for pixel;
`far_census_visible` holds every triangle that owns a pixel of its depth
buffer to being drawn; and `no_sky_shows_through_the_far_terrain` (from the
shared-corner branch, where it was seen red) that the far terrain drawn so
is still watertight from above. Runs are now some tiles of a group -- up to
580 a frame at x2.7, where whole patches made about 100 -- so the size
classes start at 4 faces (`far::CLASS_FACES`, 25 classes), and the far
terrain is 17 to 19 draws a frame where it was 4 to 5. The cull costs the
main thread about 0.035 ms a frame at x2.7 (census timing, not a quiet
machine).

After, the same census (the hill eye; ground and flight eye in the PR):

| scale | patches | triangles (before tiles) | vertices issued (before) | tops | walls +x / -x / +z / -z | edge walls | facing the eye, on screen | facing away | off screen | no area |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| x1 | 216 | 755,332 (894,968: -16%) | 1,806,398 (2,143,303) | 385,733 | 78,331 / 95,135 / 13,535 / 158,320 | 24,278 | 95.7% | 0.7% | 2.8% | 0.8% |
| x1.5 | 119 | 400,501 (503,831: -21%) | 967,655 (1,217,861) | 203,534 | 43,882 / 48,623 / 6,343 / 85,256 | 12,863 | 93.9% | 0.9% | 3.9% | 1.3% |
| x2 | 105 | 349,358 (447,941: -22%) | 844,389 (1,082,877) | 177,326 | 37,827 / 43,037 / 5,604 / 74,324 | 11,241 | 94.0% | 1.0% | 4.0% | 1.0% |
| x2.09 | 57 | 182,132 | 439,972 | 92,349 | 18,844 / 23,359 / 3,144 / 38,521 | 5,916 | 92.4% | 1.3% | 5.1% | 1.1% |
| x2.5 | 57 | 180,249 (246,462: -27%) | 435,475 (595,612) | 91,374 | 18,700 / 23,077 / 2,733 / 38,521 | 5,844 | 92.4% | 1.3% | 5.1% | 1.1% |
| **x2.7** | 47 | **146,586** | 356,498 | 74,115 | 14,390 / 19,645 / 2,704 / 30,958 | 4,774 | 91.3% | 1.5% | 5.9% | 1.4% |
| x3 | 44 | 135,424 (193,641: -30%) | 328,574 (470,415) | 68,623 | 14,390 / 16,945 / 2,674 / 28,358 | 4,434 | 90.9% | 1.5% | 6.2% | 1.4% |

At the ground eye the cut is 23 to 34% (x3: 191,621 to 127,394), at the
flight eye 19 to 36% (x3: 149,745 to 96,334). What still faces away at the
ground eye (15 to 22% of its triangles) is mostly tops -- a third of them at
x2.09 -- of tiles whose lowest top is under the eye and others over it: a
tile is one height test, not sixteen.

Tiles of 8 quads cull less: at x2.09 the hill eye drew 190,942 triangles
against 180,799 with tiles of 4 (both measured before the tiles the voxels'
box reaches were let off the frustum test, which adds about 1,300), for a
third of the CPU time (0.014 ms a frame against 0.044) and 301 runs at most
against 515. The far pass is the
GPU's and the CPU has room (`BENCHMARKS.md`: about 0.42 ms a frame at the
ground eye, of about 0.9), so 4 (chosen, not derived).

**The quad scale: 2.7.** It was shipped at 3 for a day: at 2.7 the quiet
low flight showed a hole in every run, from the far selection's lag (#398)
and not from the tiles. #398 closed that lag (§9.10), and 2.7 came back
with it. Fewer triangles was not the measure.
The quiet M3 bench of the tiles (`BENCHMARKS.md`; Medium, two runs, hill eye,
FPS): main at x3 1,043 and 1,043; the tiles at x3 1,111 (+6.5%); the tiles
at x2.09 -- fewer triangles than main's x3, 182,132 against 193,641 -- 1,026
and 999. What the tiles leave out are triangles the GPU threw away early
anyway (facing away, off screen); what a finer scale adds are triangles that
face the eye on screen, which it bins and rasterises. Fitted to the three
(chosen, not derived; F the triangles facing the eye on screen, C the rest):
a C costs about 1.0 ns, an F 1.6 to 2.2 ns (the two x2.09 runs). Main sends
F 122,962 and C 70,679 at the hill eye; the tiles at x3 F 123,100 and C
12,324 -- the same F, so the 59 µs they save is what a finer scale can
spend, about 31,000 more F.

The patches in view change in steps -- a ring of them splits at once.
Every step of the hill eye's selection between 2 and 3
(`far_census_scale_scan` at 0.02 and, near 2.69, 0.002; `far_census_by_kind`
for F), and what the costs above make of it against main's 1,043:

| scale (step from) | hill: patches / triangles / F | draws / runs, most / cull, ms | hill FPS expected | ground: patches / triangles | flight: patches / triangles |
|---|--:|--:|--:|--:|--:|
| main, x3 | 44 / 193,641 / 122,962 | 4.8 / 86 / -- | 1,043 measured | 44 / 191,621 | 33 / 149,745 |
| x2.09 | 57 / 182,132 / 168,290 | 18.6 / 554 / 0.044 | 1,026, 999 measured | 57 / 167,276 | 41 / 122,690 |
| x2.54 | 56 / 176,678 / 163,074 | 18.5 / 551 / 0.042 | 1,011 to 1,035 | 55 / 162,481 | 34 / 96,314 |
| x2.58 | 53 / 169,081 / 155,893 | 18.5 / 540 / 0.039 | 1,028 to 1,048 | 53 / 155,364 | 34 / 96,314 |
| x2.62 | 52 / 165,625 / 152,375 | 18.4 / 542 / 0.039 | 1,036 to 1,054 | 52 / 152,261 | 34 / 96,314 |
| x2.676 | 50 / 158,022 / 144,906 | 18.4 / 536 / 0.036 | 1,054 to 1,068 | 50 / 145,500 | 34 / 96,314 |
| x2.682 | 49 / 154,395 / -- | 18.2 / 533 / 0.036 | -- | 49 / 142,100 | 34 / 96,314 |
| **x2.688 to x2.86** | 47 / 146,586 / 133,833 | 18.1 / 522 / 0.034 | **1,082 to 1,089** | 46 / 135,008 | 34 / 96,314 |
| x2.88 | 45 / 139,779 / 127,199 | 18.0 / 502 / 0.032 | 1,100 to 1,103 | 45 / 130,897 | 33 / 96,334 |
| x3 | 44 / 135,424 / 123,100 | 17.9 / 502 / 0.032 | 1,111 measured | 44 / 127,394 | 33 / 96,334 |

(Medium, 1920x1080, the bench's 40 directions, per frame; draws are the far
terrain's own, runs its instances; the cull's time is the census's on a busy
machine. CPU/frame was the same within 0.01 ms in the quiet bench at x2.09.)

2.7 is the smallest step expected to cost no more at the hill eye than main
did with room for the bench's noise (its two x2.09 runs were 2.7% apart): the
steps below it come out within 2.4% either way. 2.7 sits 0.5% above the
step's start; from 2.688 to 2.86 the hill eye draws the same 47 patches.
The quiet bench is what decides; at x3 the tiles also held High in one run
(1,070 / 1,007).

**Measured and not built: hiding the far terrain behind itself.** A
conservative horizon per tile -- round the eye, the steepest slope under
which nearer far terrain is solid, from each tile's lowest top
(`far_census_horizon.rs`, a census-only prototype) -- leaves of the tiles'
triangles at x2.09 (every fourth direction): 183,376 to 176,595 at the
hill eye (-3.7%), 167,998 to 49,938 at the ground eye (-70%), none at the
flight eye. It hides much from the ground eye (the far terrain behind the
first hills) and almost nothing from the hill eye,
which looks down on the far terrain and sees most of it; the gate turns on
the hill eye, so it would not move the scale. It costs 0.4 to 1.4 ms of
CPU a frame as prototyped, and it is sound only with the voxels' ground
closing the seam at the box's sides: a line of sight that leaves the box
under the far terrain's skirt there has gone into the voxels' ground, and
the census's depth buffer, which draws no voxels, saw ground behind such
lines (17,363 triangles in ten frames) until it drew a stand-in for them
(`voxel_stand_in`).

**The plan kept too little at a wider quad.** `far_streaming::to_keep` holds
on to every ancestor of a wanted patch, since an ancestor's error is what
split it -- but only up to the coarsest *wanted* level. A root too far to be
split by distance and split for its roughness alone is no wanted patch's
level once all the roots are split; it was dropped, selected again unsplit,
generated, split and dropped, without end. Quads of 16 pixels split every
root of the tests' radius by distance, so it took the wider quads to show
it; the game's own roots (262 km) are too large to be rough at their
distance at any scale tried. Ancestors are now kept up to the level the
selection walks from (`far::root_level_for`);
`a_plan_at_the_games_quad_scale_settles_on_the_exact_selection` was red
with "the plan never settled".

**Blocks turned the far selection's lag into holes, and the selection is
now worked out every block.** The plan worked its selection out again only
when the eye had moved `RESELECT_BLOCKS` = 32 blocks (1.3 s of flight), so
for up to that long a far mountain could stand a level coarser than the
selection at the eye asks for. That lag is #398's, measured there as STALE
on main's smooth far terrain (10 to 13 kept frames on the low flight) and
never as a hole: a smooth surface a level coarser moves its outline by less
than the error bound. A block surface a level coarser has quads twice as
wide, and where a far mountain's foot meets the ground behind it a pixel
that was land shows sky until the finer patch comes: the flight's HOLES.
Measured on the low flight (`--bench flight --eye 8,120,8 --look
1,-0.15,0.3 --seconds 20`, M3, not quiet):

| far quad scale | every 32 blocks: frames with a hole / stale kept frames | every block |
|---|---|---|
| x2.5 | 26 of 1,194 / 8 | 0 of 1,195 / 1 |
| x3 | 7 of 1,194 / 7 | 0 of 1,194 / 1 |
| x3.5 | 0 of 1,194 / 5 | 0 of 1,195 / 2 |

The 26 are one event of 0.4 s, a pixel or two at the foot of one mountain;
the flight toward the mountain shows none at either distance.

So `RESELECT_BLOCKS` became 1 (#398's "tiny" variant). It was not #398's
fix, and it did not make the live selection exact: a patch asked for still
took its frames to generate. #398 replaced it with the slack and the
prefetch (§9.10).

**What the zoom test found in the far terrain, and what became of it**
(2026-11-21; `far_study.rs`'s `summit_lift_report` and
`pits_by_cell_width_report`):

- *Spires on peaks and ridges* were the summit's lift to its highest
  column, the rule's own at every width -- a cell of 8 is level 3's and the
  far terrain's alike, so the far terrain had no rule of its own to correct.
  #437 changed the rule for the voxels and with it for the far terrain (the
  counts are above).
- *Grey patches on slopes* are not a riser's material: level 0's risers
  there are 79% surface block, 21% soil and 0.08% stone. They are the floors
  of pits a cave has opened -- 6.1% of the columns, stone under 5.0% -- and a
  coarse cell was a cave only where all its ground is, so they thinned out
  with the cell and the far terrain drew none. #438 gave a coarse top the
  floor in the share its columns are pit, and the far tops read the same
  rule (above). A wall keeps the blend of its footprint's risers: one layer
  a wall, picked by a hash as a voxel cell must, was tried and puts a
  footprint's walls 4.4/255 off level 0's colour at quads of 16, where the
  bound is 3.25 and the blend measures 2.4.
### 9.9 A pit at every distance: the ground is what the sky sees

After §9.3 to §9.8 the thing the lead's zoom pairs still rated worst
(2026-11-25, the forest line of §9.7: severity 4 at the level 1 -> 0, 2 -> 1
and 3 -> 2 edges alike) was "missing pit / depression with exposed grey
stone". A pit is a cave open to the sky: a column whose surface block the
cave noise has carved away, down to its floor (`WorldGen::pit_floor`).
Level 0 draws every one. A coarse cell was cave only where all of its
ground is (§9.4), and its top was the mean of its columns' *surfaces*, so a
pit showed at a level only where it filled a cell: it appeared out of flat
grass on the way in, and #438 could only paint its colour on the grass.

**Pits are not rare.** Around the spawn a cave opens 6.98% of the columns
(1,024 blocks square: 293 pits, half of them over 149 columns, the largest
4,053); along the forest line 7.14% (seven squares of 512 blocks: 575
pits); on the owner's mountain 5.91%. A pit column is 9 blocks deep at the
median and 26 to 28 at the 90th percentile, and seven to eight in ten are
deeper than the soil: their floor is stone.

**The study** (`crates/render/tests/lod_consistency/pit_study.rs`,
`pit_rule_study_report`). Every candidate is worked out from the world's own
columns (`surface_height`, `pit_floor`, `solid_on`) over that ground, per
cell width -- 2, 4 and 8 blocks for levels 1 to 3 (level 3 in its rows of
four), and far quads of 16 and 32 on the far terrain's 4 x 4 samples -- and
judged against level 0:

- **the depression from above**: the columns drawn at least a block under
  what the same level draws of the ground with no caves (`TopRule` over the
  surfaces), and the air between the two, as a multiple of level 0's;
- **presence**: the share of level 0's pits (columns that touch along an
  edge; under 16 columns, 16 to 63, 64 and over) the level shows anything
  of. What is left appears out of nothing at a finer level;
- **the swap**: per level-0 column a pit touches, the coarser level's drawn
  top minus the finer one's, in blocks and in pixels at the edge (1080
  rows); summed, the blocks moved per 1,000 columns of ground; and the
  signed mean over *every* column, the systematic part;
- **what an eye sees**: parallel rays from 15, 30 and 60 degrees above the
  horizon, four ways round, half a block apart -- how many of them travel a
  block or more further than over the same level's ground with no caves;
- **the trees** standing on a cell the rule sinks.

Along the forest line (the spawn and the mountain agree to a few points;
the report prints all three), cell width 2 / 4 / 8, then far 16 / 32:

What is drawn (the forest line; level 0's pit column is 11.3 blocks deep in
the mean):

| rule | area from above | air over the pits | mean depth, blocks | pits shown at level 3: small / middling / large, % | at far 16 |
|---|---|---|---|---|---|
| the mean of the surfaces; a row cave where all its ground is (main) | x0.88 / x0.69 / x0.31 / 0 / 0 | x0.78 / x0.56 / x0.19 / 0 / 0 | 10.0 / 9.2 / 7.1 | 0 / 0 / 54 | 0 / 0 / 0 |
| **the mean of what the sky sees (built)** | x1.10 / x1.30 / x1.71 / x2.49 / x4.18 | **x1.03 / x1.03 / x1.01 / x0.99 / x0.98** | 10.7 / 9.0 / 6.7 / 4.5 / 2.7 | **54 / 89 / 100** | 42 / 70 / 99 |
| the surfaces' top, sunk by share x depth | x1.10 / x1.30 / x1.70 / x2.54 / x4.18 | x1.04 / x1.04 / x1.01 / x1.00 / x0.99 | 10.7 / 9.0 / 6.8 / 4.5 / 2.7 | 48 / 83 / 100 | 40 / 63 / 99 |
| a row cave where at least half its ground is | x1.05 / x1.01 / x0.95 / x0.89 / x0.48 | x0.96 / x0.91 / x0.82 / x0.64 / x0.21 | 10.3 / 10.2 / 9.8 / 8.2 / 5.0 | 21 / 44 / 98 | 8 / 7 / 60 |
| ... at least a quarter | x1.12 / x1.19 / x1.35 / x1.55 / x1.68 | x1.03 / x1.10 / x1.29 / x1.34 / x1.14 | 10.4 / 10.5 / 10.8 / 9.8 / 7.7 | 34 / 63 / 100 | 16 / 19 / 86 |
| a cell at least half pit stands at its floors' mean | x1.06 / x1.02 / x0.95 / x0.84 / x0.30 | x1.05 / x1.03 / x0.97 / x0.86 / x0.31 | 11.2 / 11.5 / 11.6 / 11.7 / 11.8 | 2 / 22 / 98 | 2 / 0 / 58 |
| what the sky sees, a pit's bottom at its lowest half | x1.16 / x1.38 / x1.83 / x2.65 / x4.31 | x1.04 / x1.05 / x1.11 / x1.43 / x1.66 | 10.2 / 8.6 / 6.9 / 6.1 / 4.4 | 57 / 90 / 100 | 44 / 74 / 99 |

What a swap changes, at the 160 / 288 / 512-block edges:

| rule | on a pit's columns: mean; 95th percentile, blocks | the mean, pixels | blocks moved per 1,000 columns of ground | every column, pixels | an eye at 15 degrees: rays into a pit, levels 1 / 2 / 3 | trees on a sunk cell, of 562 |
|---|---|---|---|---|---|---|
| main | 2.6 / 2.6 / 4.4; 12 / 13 / 17 | 16.7 / 9.4 / 8.9 | 186 / 189 / 318 | +1.19 / +0.64 / +0.61 | x0.88 / x0.67 / x0.30 | 0 |
| **what the sky sees (built)** | **1.4 / 2.1 / 3.1; 7 / 9 / 11** | **9.3 / 7.7 / 6.3** | 114 / 204 / 399 | **-0.14 / +0.02 / +0.06** | x1.10 / x1.27 / x1.59 | 7 / 11 / 29 |
| sunk by share x depth | 1.5 / 2.2 / 3.2; 7 / 9 / 11 | 9.4 / 7.7 / 6.3 | 116 / 205 / 398 | -0.18 / +0.02 / +0.05 | x1.11 / x1.27 / x1.59 | 7 / 9 / 23 |
| cave at half | 2.2 / 2.1 / 4.0; 11 / 11 / 17 | 14.0 / 7.4 / 8.1 | 167 / 170 / 355 | +0.24 / +0.16 / +0.16 | x1.05 / x0.99 / x0.94 | 5 / 3 / 4 |
| cave at a quarter | 2.4 / 2.0 / 4.1; 12 / 11 / 18 | 15.5 / 7.3 / 8.3 | 194 / 185 / 449 | -0.12 / -0.21 / -0.28 | x1.11 / x1.18 / x1.34 | 8 / 9 / 15 |
| half pit: the floors' mean | 1.3 / 2.3 / 4.2; 6 / 11 / 18 | 8.5 / 8.4 / 8.6 | 102 / 192 / 373 | -0.24 / +0.09 / +0.10 | x1.07 / x1.01 / x0.94 | 3 / 3 / 2 |
| a pit's bottom at its lowest half | 1.4 / 2.0 / 3.1; 6 / 8 / 12 | 9.0 / 7.3 / 6.2 | 118 / 214 / 434 | -0.19 / -0.01 / -0.08 | x1.14 / x1.32 / x1.66 | 11 / 14 / 32 |


What the table says:

- **Main draws a pit in pieces and the far terrain not at all**: 88, 69 and
  31% of its area at levels 1 to 3, a fifth of its air at level 3, none of
  the pits under 16 columns from level 2 on, and half of even the large
  ones at level 3. Every edge deepens the ground on the way in (+1.14,
  +0.64 and +0.61 pixels over *every* column).
- **A vote keeps the area and drops the pit.** Carving a row where half its
  ground is cave draws level 0's area to five points at every voxel level
  -- and shows 61, 19 and 21% of the small pits and 44% of the middling
  ones at level 3: a cell flips whole, so what is under half a cell is not
  there and arrives at once. Its swap is no smaller than main's at 288 and
  512 blocks. A quarter overdraws (x1.30 of the air at level 3) and still
  drops a third of the middling pits; a cell standing at its pit floors'
  mean once half of it is pit is the same all-or-nothing with a deeper
  step. And a vote is a carved row: it is not part of a top, so the
  distance morph cannot slide it.
- **The mean of what the sky sees keeps the air and the pit.** x1.03, x1.03
  and x1.01 of level 0's air at levels 1 to 3 and x0.99 and x0.98 on far
  quads of 16 and 32; every large pit at every voxel level and 99% of them
  at far 16; the smallest step at every edge on the columns a pit touches
  (1.4, 2.1 and 3.1 blocks in the mean, 7, 9 and 11 at the 95th percentile,
  where the votes are at 11, 11 and 17), and no direction left in it
  (-0.14, +0.02 and +0.06 pixels over every column).
- **Summed over the ground it moves less at the near edge and more at the
  far ones**: 114, 204 and 399 blocks per 1,000 columns against main's 186,
  189 and 318. Main moves a pit's own columns the whole depth at once; the
  mean moves the pit's cells and the cells round its rim, each a part of
  it. More columns move, each by less (9.3, 7.7 and 6.3 pixels where main's
  move 16.7, 9.4 and 8.9) -- and what moves is a *top*, which the distance
  morph slides (below). A pit that arrives as a carved row is swapped.
- **What it costs is width.** A cell a quarter pit sinks a quarter of the
  depth, all of it: the depression is drawn x1.10, x1.30 and x1.71 as wide
  at 10.7, 9.0 and 6.7 blocks deep where level 0's is 11.3, and from 15
  degrees an eye sees x1.10, x1.27 and x1.59 as many rays go into a pit as
  at level 0. A pit from afar is a wider, shallower dent that narrows and
  deepens on the way in. That is the size of a cell, as §9.4's 95th
  percentile is on a slope, and it is what the morph spreads over distance.
- **Sinking the surfaces' top by share times depth** is the same rule
  rounded twice, with a second notion of height beside the first: the same
  numbers to a point, fewer of the small pits (68 / 64 / 48% against 80 /
  77 / 54).
- **A pit's bottom at its lowest half** (the summit rule turned over)
  overdraws: x1.11 of the air at level 3, x1.41 and x1.64 on the far
  quads. A summit is lifted because an outline is seen against the sky;
  nothing sees a pit's bottom from afar.

**The rule: the column function is what the sky sees**
(`WorldGen::column`, `column_top`). A column stands at the highest block of
ground the sky sees in it: its surface block, or the floor of the pit a
cave has opened there. That *is* level 0's drawn top, block for block, and
every coarser top is §9.3's rule over it, unchanged: the mean, a half to
the even block, a summit at the mean of its highest half. Nothing else was
added; what follows from it:

- **A cell over a pit sinks by the share of its columns that are pit times
  their depth** (`a_cell_over_a_pit_sinks_by_its_share_of_the_depth`: a pit
  4 x 4 and 20 deep is 320 blocks of air at widths 1 to 8, and 256 at 16,
  whose block and a quarter is drawn as one).
- **The cave rule is §9.4's, on what is left**: a row at or under a cell's
  top is cave where every block of ground in it is, a column's ground being
  what is at or under its own top. The air of a pit is no longer a cave the
  rule has to find; it is where the top is. Caves still nest
  (`coarse_caves_nest`); tops never did -- which is how a cave under a top
  could still open through ground level 0 draws, until §9.12.
- **A riser is level 0's faces**, as before: a column shows a side at every
  row above a neighbour's top and at or under its own, so the wall of a pit
  is among the faces a coarse cell picks from, by its depth below its
  column's own *surface*: stone under the soil
  (`a_coarse_riser_is_made_of_level_0s_faces`) -- under the cell's own
  risers, that is: the slope's come first (below, "Measured after").
  One row is not asked of the cell itself: deeper than its own steps account
  for, half its width of the tallest, it is the edge of a cliff whose drop is
  in the cells beside, and wears a face level 0 shows there at those rows
  (#365).
  `ground_faces` counts the same faces per direction, so a far wall beside
  a sunk quad is mixed from them (`ground_faces_are_level_0s_risers`).
- **A top wears what §9.6 gave it**: what level 0 shows from above one of
  the cell's columns, picked by the cell's hash -- now off the column
  itself (`from_above`), with no second search for the floor.
- **The far terrain follows with no change of its own**: `far::quad_top` is
  `cell_top_sampled`, so a far quad of 8 over a pit stands where the
  level-3 cell does, and a wider one sinks by what its 4 x 4 samples see of
  the pit (`a_quads_top_is_the_voxel_cells_top`). One rule (Rule 5).
- **The distance morph slides a pit as it slides a slope** (#436). A pit's
  floor is its column's top and its wall is a riser between two tops, so a
  node's pit is moved to its parent's over the band and the swap shows
  nothing. `morph::node_columns` reads `cell_top`; nothing in it had to
  change.
- **A tree stands in the dent its cell draws** (`node_trees` reads
  `cell_top`), and rides it through the band as it rides any ground (§9.7).

**What the morph makes of it.** Until now no column a cave had opened
morphed, nor any beside one: a level's pit was swapped for its parent's
ground at the ring edge. On the nodes that hold the pits near the spawn
(`a_morphed_pit_is_closed_and_stands_on_its_parent`) 121 of 190 cells that
hold a pit morph at level 0, 77 of 151 at level 1 and 50 of 70 at level 2,
their meshes closed at every factor and standing on the parent at the end
of the band. What does not morph is #436's limit, unchanged: **a pit that
widens under its rim**. Its wall is an overhang, a column with one among
the rows it shows stays still, and so does every column beside it -- so the
pits that slide are the bowls, whose rims step down a block or two (the
morphing pit cells move 0 / 1 / 2 blocks at the median at levels 0 / 1 / 2
and 4 / 5 / 6 at most), and the rim of a pit with a sheer or overhung wall
still swaps, by the step of the table above.

On screen (`transition_study`, the toward-peak flight, the morph's worst
single frame per edge in pixels over the goldens' tolerance, and its
luminance; main `ca3f5bc` beside it -- level 0's band from 96 blocks,
§9.6.1 -- the same machine and day):

| edge | main | pits in the ground | luminance |
|---|---|---|---|
| 0<->1 (160 m) | 4,933 | **2,889** (-41%) | 785 -> 500 |
| 1<->2 (288 m) | 4,747 | **3,531** (-26%) | 1,005 -> 829 |
| 2<->3 (512 m) | 8,993 | **8,455** (-6%) | 1,576 -> 1,473 |

The holes the morph opens are #436's, as before: 265 of 450 frames checked
with any, at most 32 pixels (main: 251, at most 32). (Everything else in
this section was measured against main `9ec668a`, before §9.6.1 landed; it
moves where level 0's band starts and no mesh, so the counts and the
studies stand. A level-0 pit within 96 blocks of the eye stands exactly
as its blocks do.)

**A merged node is searched as open** (`visibility::stand_in`; §9.5 had it
searched as its children drew it, "not a proof"). A
coarser node is not the less open one any more: a cell beside a pit sinks
where the finer cells under it stood whole, so its dent reaches a face of
the node that the children's narrower pit did not. The seeded crossings of
`the_first_search_after_a_crossing_leaves_out_nothing_that_was_drawn` found
it at once: stepping from the mountain column (336, 213), the level-2 node
(82, 0, 53) merges; as its one known child drew it its sub-block joined one
pair of faces, as the node is, three, and the node beside it was seen only
after another search. With a known child a node is now open until its own
links arrive, as a split node is. What that costs, replayed without a GPU
along the low flight's 41 chunk crossings at the game's rings (a throwaway
probe, as §9.5's was): the first searches ask for 15,393 nodes where they
asked for 15,300 (+0.6%), and neither leaves a node out there. **The
lever, not built:** a node's parent is already generated for its colour
morph (§9.6); keeping that parent's links would make a node that merges
known before it is asked for (15,271 asked for in the same replay).

**Measured after** (`consistency_report` and the studies of §9.3 and
§9.4, each run on main `9ec668a` and on this rule):

- **The surface term has not moved in shape or in stone.** Every voxel
  level's mean column, skyline and summit rows are main's to 0.01 block,
  and the stone share of the sides main's to 0.1 point. That took the
  order the faces are picked in: with a pit's wall among the faces a cell
  picks from, a cell beside a pit wore stone on the side that faces the
  slope too (2.4% of a steep footprint's sides at level 3, level 0: 0.1%).
  A row that is part of the cell's own riser wears the slope; the wall of
  a pit is picked only under it (`coarse_block`).
- **The tops are a little lighter beside a pit.** A cell a pit has sunk no
  longer shades the top of the whole cell below it, where level 0's rim
  columns still do: the worst footprint's T3 on tops went 1.50 -> 1.48,
  1.66 -> 1.93 and 2.88 -> 2.98 at levels 1 to 3 (bounds 2.0, 2.0 and 3.0;
  pooled, at most +0.2).
- **The pitted ground wears level 0's stone again.** The stone share of the
  sides the sky sees on or beside carved ground (the harness's cave term,
  reported, not held), main -> now:

  | | level 0 | L1 | L2 | L3 | far 8 | far 16 |
  |---|---|---|---|---|---|---|
  | rolling hills | 69.1% | 67.3 -> 68.2 | 52.3 -> 62.3 | 23.3 -> 41.8 | 0.0 -> 44.0 | 0.0 -> 19.4 |
  | gentle slope | 58.8% | 52.3 -> 58.1 | 31.1 -> 52.5 | 10.4 -> 28.5 | 0.0 -> 20.6 | 0.0 -> 8.5 |
  | steep mountain | 60.9% | 37.0 -> 50.8 | 17.4 -> 33.9 | 3.6 -> 10.9 | 0.3 -> 16.0 | 0.5 -> 7.4 |
  | cliffs | 49.4% | 35.1 -> 48.8 | 16.5 -> 31.2 | 4.1 -> 10.9 | 0.7 -> 12.9 | 0.3 -> 7.7 |

  What is still missing at level 3 on a slope is the price of the order
  above and of the width: a dent 6.7 blocks deep has under three rows
  below its soil where level 0's 11.3 have seven, and its top rows wear
  the slope.
- **The swap on the whole ground** (`height_rule_study_report`, now over
  what the sky sees): the systematic part stays within 0.1 pixel at every
  edge on every kind of ground; the outline's mean moves by at most 0.3
  pixel (gentle slopes: -0.1 / -0.4 / -0.4 where it was +0.1 / -0.1 /
  -0.2); the 95th percentile at the 512-block edge is a block more on
  three kinds (16.1 pixels on steep ground, 14.1 before). Summits are
  where they were (0 / -0.8 / -2.2 on steep ground).
- **Towers**, the cells standing their own width over all four beside
  them around the owner's mountain (`summit_lift_report`): 34 / 16 / 9 / 5
  at widths 4 / 8 / 16 / 32 where main counts 33 / 12 / 8 / 5. The ones
  more each stand beside a cell a pit has sunk -- the pit's wall, which
  level 0 has too -- so the two tests that hold the count
  (`a_coarse_crest_grows_few_towers`, `a_far_crest_grows_few_towers`) now
  hold a cell against what the cells beside it draw of the ground with no
  cave in it, and count what they counted.

**Triangles** (`geometry_census`, every node of the game's selection
around a gate eye, radius 64, squash 2; main `9ec668a` -> now):

| | ground eye (8, 40, 8) | hill eye (8, 300, 8) |
|---|---|---|
| level 0 | 467,648 -> 481,164 (+2.9%) | |
| level 1 | 340,166 -> 354,294 (+4.2%) | |
| level 2 | 376,534 -> 393,144 (+4.4%) | 522,086 -> 541,538 (+3.7%) |
| level 3 | 448,078 -> 468,994 (+4.7%) | 448,964 -> 471,124 (+4.9%) |
| all | 1,632,426 -> **1,697,596 (+4.0%)** | 971,050 -> **1,012,662 (+4.3%)** |

A dent has walls, and a top that moves is not merged across cells (§9.6),
which is level 0's share. The far terrain at the game's quad scale
(`far_census`'s count through `FAR_QUAD_SCALE`, triangles facing the eye a
frame, Medium / High): ground eye 191,621 -> 192,703 and 283,758 -> 285,349,
hill eye 193,641 -> 194,533 and 286,600 -> 287,790, flight eye 149,745 ->
150,361 and 209,646 -> 210,257: **+0.3 to +0.6%**. What these do to a frame
is the gate benchmark's to say (the lead's, on a quiet machine).

**Generation and build cost** (`generation_cost_report`, microseconds a
node, fastest of three passes, test profile; main -> now):

| | L0 | L1 | L2 | L3 |
|---|---|---|---|---|
| generate | 367 -> 361 | 357 -> 423 (1.19x) | 1,088 -> 1,329 (1.22x) | 1,807 -> 2,650 (1.47x) |
| build (generate, mesh, links, trees) | 3,786 -> 3,984 (1.05x) | 9,294 -> 10,346 (1.11x) | 25,798 -> 31,572 (1.22x) | 15,585 -> 19,012 (1.22x) |

Every column asked is now one cave sample over its surface height (and a
walk down the pit under one column in fourteen). It is worker time, to be
judged against the flight benchmark's swap lag with §9.4's. **The lever,
not built:** the cave noise is one octave of value noise, an interpolation
of the eight lattice values around a block, so a lattice cell (22 blocks
a side) none of whose corners is over the threshold holds no cave, and one
look at its corners spares every sample in it. How many cells that is was
not measured. An accelerator only (§3).

**What is left, and why.**

- **A pit is drawn wider and shallower from afar** (x1.3 and x1.7 the area
  at levels 2 and 3). That is one top a cell; a rule that keeps the area
  drops the pit instead (the votes above).
- **The rim of a pit with a sheer or overhung wall still swaps**: a third
  to a half of the cells that hold a pit do not morph (#436's purity
  limit). Letting an overhang ride its column is a change to the morph,
  not to the ground.
- **A tree beside a pit at 160 m.** A coarse tree stands in the dent its
  cell draws and rides it through the band; a level-0 tree does not morph
  (§9.7's first open item). Along the forest line 7 of 562 trees stand on
  a sunk cell at level 1 (11 and 29 at levels 2 and 3), 5.3 blocks down in
  the mean and 14 at most, and those 7 step up at the 160 m swap where
  they moved a block at most before.
- **A sunk cell's top is one pick** (§9.6): the floor in the share its
  columns are pit, the surface block in the rest, so a cell three quarters
  pit is a grass ledge deep in the pit one time in four. The share is
  level 0's; the ledge is not. Wearing the floor by how far the cell has
  sunk would trade the one for the other and was not measured.
- **A far quad over 8 blocks samples its pits**: 42 / 70 / 99% of the
  small, middling and large ones show at quads of 16 and 25 / 38 / 90% at
  32. What it shows has the right air in the sum (x0.99, x0.98).
- **A pit deeper than `PIT_FLOOR_SEARCH`** (256 blocks) stands at the block
  the search stops at. It was 48, and a cave can run on under a pit's
  mouth: the deepest pit columns found are 73 blocks around the spawn, 80
  along the forest line and 118 on the owner's mountain. A colour could
  stop short of the floor; a height every level is held to may not.

**Tests** (no GPU unless said). `crates/world`:
`a_cell_over_a_pit_sinks_by_its_share_of_the_depth` (by hand);
`a_cells_top_is_its_columns_mean_and_its_summit` (the rule over the columns'
tops, cells a pit sinks among them); `a_pits_floor_is_the_first_ground_under_the_carved_surface`
(a column's top is level 0's); `a_coarse_riser_is_made_of_level_0s_faces`
(slope first, a cliff's edge from the cells beside, then a pit's wall); `ground_faces_are_level_0s_risers` (pit
walls and floor risers among them); `a_coarse_cell_is_cave_only_where_all_its_ground_is`;
`a_quads_top_is_the_voxel_cells_top` (sunk quads among them);
`a_morphed_pit_is_closed_and_stands_on_its_parent` and
`a_morphed_node_closes_with_the_nodes_above_and_below` (pit nodes added);
`a_merged_node_is_searched_as_open` and
`the_first_search_after_a_crossing_leaves_out_nothing_that_was_drawn`.
`crates/render/tests/lod_consistency/pit_study.rs`:
`the_chosen_pit_rule_is_the_games` (the study's copy is the game's);
`every_level_draws_level_0s_pits` (the air within 6% at the voxel widths
and 15% at far 16 and 32, every large pit shown at every voxel level, a
swap with no direction -- and main's rule measured beside it, red);
`the_nodes_draw_the_pits_where_the_rule_says` (the generated nodes, cell by
cell, down to level 0's own blocks). GPU: the goldens of the mountain and
the forest at levels 1 to 3, `lod_boundary`, `ring_edge_288m`,
`morph_level_1` and the two far scenes were drawn again -- each shows its
pits as dents with stone walls where it showed flat ground, or flat paint
(#438) -- and `a_fully_morphed_level_draws_its_parents_colours` and
`a_forest_swaps_nothing_at_its_ring_edges` pass unchanged.

### 9.10 Flicker and first load: the far selection on every frame (#398)

**The owner's rule (2026-11-25).** *"het mag bij het orginele inladen 1
keer doorschijnend zijn, dat je dus ziet dat het nog niet geladen is. als
het eenmaal ingeladen is, blijft het wel consistent. het is heel
hinderlijk als terrein lijkt te flikkeren."* Land never drawn yet may show
through once while it first loads; land that has been drawn never shows
through again, for any reason. Gate item 0 reads the second as a term that
must be 0, in place of `STALE_KEPT_FRAMES`, which counted both
(`scripts/check-phase-gate.sh`, `ROADMAP.md`).

**The measure: per line of sight.** `--bench flight` prints `FLICKER:` --
the frames showing land drawn before as nothing where the finished frame
has it inside land -- and `FIRST LOAD:` -- the kept frames showing land not
drawn yet as nothing. Every hole is flicker (land all round the frame
before, nothing, land again, the finished frame agreeing). A kept frame's
stale pixel is flicker when its run of nothing began right after a frame in
which it was inside land (`HoleTracker::drawn_and_missing`), however long
ago, and first load otherwise (`split_stale`). One rule for "not on a
skyline" judges all of it (`inside_land`, #443).

Per pixel and not per world column, far patch or node, although a line of
sight moves with the eye: what the owner sees flicker is a pixel showing
land, then sky, then land, and ground can go missing from a pixel while
everything that was drawn stays drawn. The low flight's hole at t 11.29 s
at a quad scale of 2.7 is the case: the voxels' strip took over from the
far terrain in front of a far patch, and that patch, a level coarser than
the finished frame's for two frames, did not reach up to the pixel the
strip had covered. Every column there stayed covered, no patch or node was
drawn and then dropped, and the pixel blinked. Bookkeeping by columns,
patches or nodes would have called it first load. The cost of the per-pixel
rule is a long run: the eye moves 0.4 block a frame, and over half a second
a pixel's line of sight can move off the ground it began on; the finished
frame's inside-land test keeps a moving skyline out, and what is left is
ground revealed by a ridge passing in front of it while it is not drawn --
which only happens while something lags.

The same quiet runs of main that showed holes would have shown, split this
way (`run-442x3`, low flight, M3): the holes at t 2.98 to 3.01 s and t 5.49 s
are flicker; the kept frames at t 5.50, 11.0 and 16.75 s (stale pixels under
loading nodes and late swaps where the voxels' box had just moved) are the
voxels loading, flicker or first load by their pixels' runs -- the lead's
flights of this PR give the split.

**The far selection's lag, closed.** Two holes of the low flight were the
far terrain drawn a level coarser than the eye selects, for the frames its
finer patches took to come: at x3 a level-5 patch split at t 2.98 s and
drawn whole for two more frames (the hole at (1804, 352), 600 stale pixels
at t 3.01); at 2.7 a level-4 patch at t 11.30 s ((542, 388)). Replayed
without a GPU (the plan, a modelled pool of 4 workers, the voxels' box
moving with the eye): the plan as it was drew another selection than the
eye's on 21 frames of 1,200 at x3 and 10 at 2.7 (the game's radius, a frame
a patch), every one of them a split or merge late, or a patch the hole had
swallowed drawn late behind a moving box. Now on none, at either scale
(`the_live_selection_is_the_exact_one_on_every_frame`, 4 workers at 2 frames
a patch -- slower than the M3 -- the box handed over 12 frames after each
move). Three changes:

- **The selection is worked out again within its slack** (#398's plan A).
  `far::select_walk` returns, beside the patches, how far the eye can move
  before any decision of the walk could change: each decision compares a
  distance from the eye to a box with a fixed threshold -- the radius, the
  split distance, the width floor, the error's -- and such a distance
  changes by at most what the eye moves. The plan selects again once the
  eye has moved 99% of it (`RESELECT_SAFETY`, chosen, not derived), so the
  drawn selection is the one the eye itself makes on every frame. An error
  of 0 has no threshold (`e > max_error * d` never holds). Which roots the
  walk starts from was a decision too, made from the eye cut to whole
  blocks, and a root within the radius by less than the eye's fraction of a
  block was not walked: the walk now starts from every root within reach
  and one more on every side, which the radius test drops, so that range
  decides nothing (two of `select_output_is_pinned`'s twelve pins moved, by
  four roots each, all 262 km off and past the fog).
  `following_the_slack_keeps_the_selection_exact_at_every_step` holds it on
  five flights of 1,500 steps, one for each threshold (the gate's three
  lines, rough ground everywhere for the width floor, a radius of 1,500 the
  flight crosses), with 82 to 251 selections; it was green on three lines
  and blind to the width floor and the radius, and the two flights added
  for them found the root range. A patch arriving selects again only if the
  selection wants it -- none of its decisions read another's error (#398
  §6.2's lever).
- **What a nearby eye will want is generated before it wants it** (#398's
  plan B). The plan walks a second view, everything 1/16 nearer
  (`PREFETCH_MARGIN`, chosen, not derived: 60 blocks ahead at 1,024, where a
  patch takes 6 to 9 ms), reaching 1/16 further, with a hole one coarsest
  node smaller on every side -- the ground a moving voxels' box hands back,
  which `NodeStreaming::voxel_box` gives the far terrain at once. Every test
  to split in it is the eye's or looser and its hole is inside the eye's,
  so it keeps or splits every patch the eye's view does; it asks for every
  patch it walks, the ones it keeps and the ones it splits, because a
  nearer eye keeps the one and a farther eye the other. Worked out again
  every 8 blocks (`PREFETCH_RESELECT_BLOCKS`, chosen, not derived), when the
  hole changes, and when a patch it asked for arrives (its error may split
  more). Held on the CPU; nothing is uploaded until the selection asks.
- **The prefetch waits behind what the eye wants.** The worker pool has two
  queues, and a patch the prefetch asked for that the eye now wants moves
  to the urgent one (`the_prefetch_waits_behind_what_the_eye_wants`).

What it costs the main thread (`far_plan_cost_report`, 600 frames of the low
flight at the game's radius, a busy machine): at x3 92 selections and 30
prefetch walks where 200 selections were made, 0.0072 ms a frame in the
mean (was 0.013), 0.056 ms at the 99th percentile (was 0.041) and 0.063 at
most; at 2.7 58 and 31, 0.0055 / 0.052 / 0.070 ms. #398 §6.2's budget is a
sum within 3x and no step over 1 ms. The plan holds the heights of 304
patches at x3 and 328 at 2.7, of which 206 and 227 are drawn.

**The strip's sliver (closed by §9.11).** While the voxels' box has moved
and the nodes of the strip it gained are not all drawn, the far terrain
stood in for the strip, drawn as the far terrain draws there -- quads of 16
to 32 -- where the finished frame has level 3's cells. A sliver of sky
between two of its ridges that slides over a pixel level 3 covers is
flicker (#443's frame 326; t 5.49 s at (211, 358) on both quiet x3 runs of
#442). Two ways of closing it were measured and are not built:

- *A far terrain of level 3 round the voxels' box*, one coarsest node wide,
  so that the strip is level 3's outline before the box moves (#443's
  option B): `far_census_scale_scan` puts it at 221,136 far triangles at the
  hill eye at 2.7 where the far terrain draws 146,586 (+51%; x3 216,783
  against 135,424, +60%; the flight eye, which does not look at the box's
  edge, +0.3%). At 1.6 to 2.2 ns a triangle that faces the eye, the gate's
  hill eye does not hold it.
- *Level 3 only while a strip waits.* A quad of 8 is a patch of 256 blocks,
  wider than the strip, and the patches above it in the quadtree split with
  it: for those frames the far terrain beyond the box is a level finer than
  the finished frame's, over a band of 256 to 512 blocks along the whole
  edge. Where the finer outline is lower, land drawn goes missing: flicker
  over a band, to remove a sliver.

What closes it is the third: the far terrain the finished frame draws,
plus level 3 cut to the strip where the finished frame draws nodes (§9.11).

### 9.11 The strip's stand-in: level 3 while the voxels' box loads (#398)

**What flickered.** When the eye crosses a chunk, the voxels' box moves a
coarsest node on (`node::covered_box_3d`) and gains a strip 128 blocks
wide about a kilometre ahead. Its nodes take frames to be searched for,
meshed and drawn, and for those frames the part of the box the voxels draw
(`NodeStreaming::voxel_box`'s `drawn`) is smaller than the box they want.
Until this section the far terrain stood in for the strip as it draws it,
selected and holed at `drawn`: quads of 16 to 32 where the finished frame
draws level 3's cells. Its skyline is another: on the low flight's first
move (t 5.27 s, the strip x 1,152 to 1,280) its ridges stood up to five
pixels above level 3's, and a crack a fifth of a pixel wide between two of
them slid over pixels level 3 covers -- land, sky, land: the owner's
flicker. Reproduced on the GPU with the game's renderer
(`strip_standin::the_strip_stands_in_as_the_finished_frame_draws_it`):
over the low flight's 60 Hz frames from t 5.28 to 5.80 s, flicker at t
5.63 s at (209, 357), and 1,438 pixels of the region round the sliver
unlike the finished frame off its own skyline.

**The rule** (`far_streaming::far_stand`, the one place it is decided).
While a strip waits, the far terrain is what the finished frame draws --
selected and holed at the box the voxels *want* -- and a **stand-in** draws
the strip: the far terrain's finest level over it (`standin_keys`). A far
quad of 8 is level 3's cell, top for top and wall for wall (§9.8), so the
stand-in is the ground the strip's nodes will draw. Of each of its patches
only the faces of a quad in the strip are drawn (`standin_faces`) -- a
top's own quad, a wall's the higher of the two it stands between
(`FarFace::owner`), as a voxel mesher gives a riser to the column it is the
side of. So every face is drawn once: a wall on the strip's side towards
the drawn voxels where the strip is the higher (theirs where they are), and
one on its far side where the strip is the higher (the far terrain's
beyond). Until every patch of it is generated, the far terrain stands in
for the strip itself, as it did -- never a frame of neither.

**Drawn as it stands, a hair behind.** The renderer takes a stand-in's
patches as `FarRole::StandIn` (`Renderer::far_insert_as`): drawn inside the
box, the box's join not applied (its faces are already cut), its tiles
culled as they stand (`cull_runs`). Every corner is drawn `STANDIN_BEHIND`
= 1 + 2^-12 times as far along its own line of sight -- the same pixels,
about 24 cm deeper at a kilometre -- so a node of the strip drawn meanwhile
keeps every pixel it covers. Measured with every node of the strip drawn
over the stand-in, the region over 26 frames: without the push 250 to 300
pixels a frame showed the stand-in instead of the node, at 2^-14 one pixel
in one frame, at 2^-12 none (chosen, not derived).

**Generated before the box moves.** Whenever the box changes, the ring of
finest-level patches one coarsest node round it is asked for behind what
the eye wants (`standin_ring`; 36 patches round the default box). Every
strip one move can gain is in it, whichever way the eye crosses
(`the_ring_holds_every_strip_a_move_can_gain`), so the stand-in stands from
the frame the box moves (`a_box_move_finds_what_it_hands_back_generated`),
and on every waiting frame of the low flight the far terrain is the
finished frame's and the stand-in is the strip's
(`the_live_selection_is_the_exact_one_on_every_frame`, at 2.7 and 3). A box
that moves twice before its first strip is drawn can outrun the ring: what
is missing is asked for at once and stood in for when it comes
(`a_strip_the_ring_does_not_hold_is_asked_for_at_once`).

**Where it does not stand in.** By the ground of the strip itself, not by
the range the generator can make anywhere (`far::ground_range` is the whole
world's: a world with peaks over a kilometre and a deep sea floor never
fits it in a box). The rule takes the maps' own bound of a patch
(`far::maps_bound`, the one the far selection uses; it makes no region) and
asks that, for every level-3 patch of the ground the stand-in speaks for, the
bound is known and lies inside both boxes. That ground is the strip's own
patches when the two boxes share a floor and a ceiling; when they do not, the
box also moved up or down and a slab of ground anywhere under it is handed
over, so it is every level-3 patch under the wanted box. A bound not known yet
(a region not made) is a no: the far terrain stands in at its own quads until
it is. An eye with the box's floor or ceiling through the strip's hills
stands in no more than before
(`a_box_whose_floor_cuts_the_ground_has_no_stand_in`,
`a_strip_whose_ground_sticks_out_of_the_box_has_no_stand_in`), a mountain
elsewhere under the box does not stop a strip over low ground
(`a_strip_over_low_ground_stands_in_with_a_mountain_elsewhere_under_the_box`),
boxes that differ in height judge the ground away from the strip
(`boxes_that_differ_in_height_judge_the_ground_away_from_the_strip`), and
asking makes no region
(`a_strip_over_regions_not_made_has_no_stand_in_and_makes_none`).

**The bound holds all a patch draws** (`a_patchs_box_holds_all_it_draws`).
The selection leaves a patch out when its bound lies wholly in the hole, so a
bound that starts over the patch's lowest ground is ground nobody draws: from
#537 to 2026-12-21 the pit allowance was added where it is taken off, and an
eye about a kilometre up, or one whose box was still opening after a jump,
saw through the land. Lowest is the lowest ground less the deepest a pit goes,
also under the sea level (a pit there is dry); the water's surface where the
patch has no ground over the sea level. Too low a bound costs hidden patches,
too high a one costs ground.

**Its trees (#459).** The stand-in draws the trees the strip's nodes will
draw, as well as their ground. Until #459 it drew ground only, and the
gate's low flight showed why that is not enough. At t 10.91 s the box
moves and the stand-in takes the new strip from the far terrain, whose
ridge there stands above level 3's. Pixel (530, 369) had shown that ridge.
It went to nothing for thirteen frames (main) to fifteen (#458), until the
strip's node (10, 0, -1) landed with a tree on that pixel: land, sky,
land. It was the one hole left on the four gate flights at normal speed
(§9.13).

- *Which trees.* A coarse node's trees are the generator's
  (`WorldGen::node_trees`): at most one per chunk column of its ground,
  standing on its own cell's top, and at level 3 nothing morphs them
  (`morph::MORPH_LEVELS`). So the trees of the nodes over a finest far
  patch are a function of the patch's ground alone. The far worker that
  generates the patch grows them too (`far_streaming::patch_trees`), off
  the main thread. When a stand-in is shown, the ones whose trunk stands
  in the strip are its trees (`standin_trees`). A tree is drawn by the
  node whose ground holds its trunk, and the boxes' sides are on that
  level's node lines, so the trunk says whose it is, as a face's first
  quad does (`standin_faces`). They go to the renderer through the one
  conversion the nodes' trees take (`streaming::tree_placements`).
  `the_stand_in_draws_the_trees_the_strips_nodes_will_draw` holds them to
  `mesh::node_trees` of every coarsest node over the strip on the low
  flight's first two moves. On the second move that includes the tree on
  node (10, 0, -1).
- *Drawn as the nodes draw theirs, bit for bit.* A node's tree instance is
  its base less the node's origin, and `trees.wgsl` adds back the origin
  less the render anchor. Both are exact integer differences, so their
  `f32` sum is exactly the base less the anchor. A stand-in instance is
  that difference itself, drawn through an origin of zero
  (`TreeArena::set_standin`). The pipeline, the models (level 3's
  silhouette) and the morph word are the same, so the foot is the same
  `f32`s (`a_stand_in_tree_stands_where_its_node_stands_it`), and so are
  the pixels. The hand-over from the stand-in's trees to the nodes' changes
  none: while both are drawn they are the same triangles. On the GPU
  (`strip_standin::the_stand_ins_trees_draw_the_pixels_the_nodes_trees_do`),
  the strip's column of nodes under that tree, at t 11.14 s, gives the same
  frame pixel for pixel three ways: with its own trees, with the
  stand-in's as well, and with the stand-in's alone. With no trees the
  frame loses the tree at (530, 369). The stand-in's
  trees change with it in the same frame (`FarStreaming::update_lapped`),
  so they stay while the stand-in stays (§9.13).
- *Not meshing the strip's nodes ahead instead.* That would draw the same
  ground with the same pipeline as well. But it moves the stand-in into
  the voxel streamer, whose drawn-stays rules (§9.13) would then have to
  hold a node the search has not seen. The far stand-in's ground is
  level 3's cells already, top for top and wall for wall (§9.8). Its trees
  were what was missing.

**What it costs.** At a standing eye nothing waits, and the far terrain is
the same selection with the same hole, triangle for triangle: **0 at the
gate's eyes**. While a strip waits, the far terrain is the finished frame's
plus the stand-in (`standin_cost_report`, the triangles
`FarTerrain::prepare` sends, no GPU): on the low flight's first move at
High, 244,007 far triangles a frame as it was and 257,967 now at 2.7
(+13,960), 220,028 and 234,060 at 3 (+14,032) -- of which the stand-in
12,842 (its nine patches, culled by tiles), and the rest the far terrain's
own tiles inside the box the voxels want, which the finished frame sends
too. Only for the frames the strip's nodes take to be drawn -- a few
hundred milliseconds after each move on the quiet M3's low flights, a move
every 5.3 s at flight speed. The ring is 36 patches of generation a box
move on the far workers (6 to 9 ms each), held on the CPU, about 3 MB,
uploaded only while a strip waits.

**What its trees cost** (#459): nothing at a standing eye either, so **0
at the gate's eyes**. While a strip waits, the stand-in draws its trees,
uncut by the frustum: on the low flight's first move 95 trees on the
strip's 17 columns of nodes (of 184 on its nine patches), and on its
second 105 (of 211) (`the_stand_in_draws_the_trees_the_strips_nodes_will_draw`
prints them). At level 3's silhouette, 110 triangles each (§9.7), that
is 10,450 and 11,550 triangles more for those frames, in one draw per
trunk height. The far workers grow the trees of four coarsest nodes with
every finest patch they generate (`patch_trees`: a chunk column's hash,
and a cell top where it has a tree). The trees are held beside the patch,
a few dozen sites of 20 bytes.

**What it does not do.** A cave mouth level 3 opens (a cell-row all of
whose ground is cave) shows as ground until its node is drawn: land,
never sky. A tree of a node the search does not draw at all (hidden
behind nearer ground, its canopy over the ridge) is drawn by the stand-in
and not by the finished frame: land where that frame has sky, a change of
detail when the stand-in leaves, never a hole.

**Tests.** The GPU test above holds every frame of the low flight's strip
against its finished frame -- no flicker by the flight's own measure, no
pixel land or nothing unlike it off its skyline, and once the strip's nodes
are drawn over the stand-in no pixel inside its land of another colour --
drawing only the 71 nodes and 36 far patches that reach the region, which
draw it pixel for pixel as the whole scene does
(`the_cut_draws_the_region_as_the_whole_scene_does`, ignored: minutes).
`the_games_far_streaming_draws_the_strip_by_the_rule` holds the game's
`FarStreaming` to `far_stand`, frame for frame -- its trees too, and none
left once the voxels draw the strip (#459). The rules: `standin_keys`,
`standin_faces`, `far_stand`, the ring and the trees
(`the_stand_in_draws_the_trees_the_strips_nodes_will_draw`,
`only_a_finest_patch_grows_the_stand_ins_trees`) in `far_streaming`'s
tests; the cull and the shader in `cubara-render`'s
(`a_stand_in_is_drawn_inside_the_hole_and_culled_as_it_stands`,
`the_shader_draws_a_stand_in_as_this_module_does`), and the trees' foot
(`a_stand_in_tree_stands_where_its_node_stands_it`); their pixels on the
GPU (`the_stand_ins_trees_draw_the_pixels_the_nodes_trees_do`);
`ground_range` and `far::build_where` in `cubara-world`'s.

### 9.12 A cave opens only where level 0's does: the owner's floating block

**What the tour found** (the player-view tour of 2026-11-27, at standing
eye height, 2,560 x 1,664). At the owner's spot -- column (5376, 3408),
looking north -- a stone-topped block floated over a gap of sky 346 blocks
away, and every one of the sky pixels under it hits solid level-0 ground
(`World::raycast`). From 200 blocks (level 1) and 90 (level 0) along the
same line of sight the hill top is whole: it showed past the 288-block ring
edge and went as the player came in. The same shape, an arch window where
level 0 shows the hill behind, stood at the tour's forest edge, 402 blocks
out.

**Why.** The block is the level-2 cell at (5460, 3068). It holds the hill's
summit and stands at 140; its rows 135 and 136 are cave, and rightly by
§9.4's rule -- every block of its ground in them is cave at level 0, a
pocket under the hill top. At level 0 the pocket is shut toward the viewer
by the columns of the cell in front, (5460, 3072), which stand at 136 to
138. At level 2 that cell stands at the mean of its columns, 134 (§9.3: about
a third to a half of a slope's columns stand above the coarser cell that
covers them, by design). So the line of sight passes over the cell in front
at 135, into the cave, and out through the far side of the hill to the sky.
At the forest edge it is a roof: the cave runs under the high columns of the
cell beside it, which level 2 draws at their mean, roof and all gone.
The cave was right and the tops were right; together they opened what level
0 keeps shut. §9.4's nesting is about a cave's own blocks, and holds: what
a level carves, every finer level leaves open. Whether the sky *sees* a
cave depends on the ground around it and over it, which does not nest.

**The class.** *A coarse level never opens a cave through ground that level
0 draws.* For every block row a level draws as cave (air at or under its
cell's top), every cell that may be drawn beside it or over it and leaves
that row open to the sky -- a cell beside it whose top is under the row, of
the cell's own level or, at its node's edge, of the level finer or coarser
(rings are one level apart); the cell itself, over its own top; at a node's
top, the cell over it as the next node's level draws it -- leaves it open
where the sky sees it at level 0 too: none of that cell's columns stands at
or over the row. Where one does, level 0 has ground there -- the block
itself, or a roof over a cave -- and a level that leaves the row open shows
the cave through it, and the sky where the cave runs through. Level 0 never
breaks it: it draws its own blocks. (One ground, §9.3 and §9.9: what the sky
sees at any level is what it sees at level 0.)

**The rule** (`WorldGen::cave_opens_only_where_level_0_does`, asked by
`coarse_block` and `cell_draws_solid` alike). A cell-row whose ground is all
cave (§9.4, unchanged) is drawn as cave only where no cell that may be
drawn around it **unroofs** it: stands under one of its rows while one of
its columns stands at or over that row. Asked of the cells beside it (of
every level from 1 to this one, the cells that touch each side, and at the
node's edge the cell one level coarser), of the finer cells inside it, and
of the cells over it, these two in the row over its highest (the cell
itself, and at the node's top the cell one level coarser). The row over is
enough for the finer cells: a column of the cell that reaches a cave row is
cave there, and a column's top is never cave, so it stands over the row --
and a finer cell that unroofs one of the cave's rows unroofs the row over
its highest too. So the row that holds a cell's top is never cave: the cell's top
is where the ground is. Otherwise the row stays rock, as a cave too narrow
for its cell always has (§9.4): it shows when a level that keeps it shut
where level 0 does is drawn. Past level 3 is the far terrain, whose quads
at the join are level 3's cells (§9.3): no coarser level stands beside it.
The rule asks only tops -- the columns' and the cells' -- so it costs no
noise sample beyond §9.4's.

**Why every finer level, the cells inside, and the seams.** Asking only
what the cell's own level draws beside it closes every opening of that
level, but it does not nest -- tops do not, and a finer cell beside or inside
a cave can stand lower than the coarser one that hid it -- and it does not
cover a ring's edge, where the cell beside is a level finer or coarser. The
rule above nests: a finer cell inside this one passes the same test in the
same row (its own ground is part of this cell's, and the cells beside it,
inside it and over it are among those this cell asked about, or are this
cell itself, which stands at or over every row it carves). So
`coarse_caves_nest` holds as it did. The study that chose it (a throwaway
`crates/world` example, from the world's own columns; the block rows of
512 x 512 blocks around the owner's spot, and 1,024 x 1,024 north of the
spawn in brackets; levels 1 / 2 / 3):

| rule | rows drawn as cave | rows open to the sky | openings through level 0's ground | at a ring's edge | a finer cell draws ground under a coarser cave |
|---|---|---|---|---|---|
| §9.4 alone (main) | 47,734 / 7,787 / 380 (150,489 / 24,790 / 1,332) | 5,750 / 1,367 / 99 (20,653 / 4,818 / 454) | **3,349 / 1,139 / 126** (12,028 / 3,907 / 488) | 421 / 88 / 0 (1,644 / 563 / 18) | 0 |
| the cell's own level only | 44,882 / 6,857 / 276 (140,109 / 21,686 / 884) | 2,898 / 437 / 0 (10,273 / 1,714 / 56) | 0 | 253 / 24 / 0 (873 / 213 / 0) | 0 / 349 / 17 (0 / 1,350 / 133) |
| **built** | **44,630 / 6,574 / 256** (139,236 / 20,560 / 736) | **2,757 / 247 / 0** (9,830 / 967 / 8) | **0** | **0** | **0** |

What the table says:

- **The class was everywhere**: on main, 3,349, 1,139 and 126 openings
  through level 0's ground beside 5,750, 1,367 and 99 cave rows open to the
  sky at all -- most of them the mean's few blocks of lowering beside a
  cave mouth, the owner's floating block and the forest edge's window the
  worst of them.
- **What is left open is what level 0 opens**: about half of level 1's
  open cave rows (2,757 of 5,750), a fifth of level 2's (247 of 1,367), and
  next to none of level 3's (0 of 99; 8 of 454 north of the spawn). A cell
  of 8 blocks beside a cave nearly always has a column at or over the
  cave's row; it is drawn whole, and the cave mouth arrives at 512 blocks,
  or 288 -- detail on the way in, which is what may change.
- **The cave rows it keeps whole are 7, 16 and 33%** (owner) of main's, nearly
  all of them under ground or behind it: triangles below.

**Measured** (`no_level_opens_a_cave_through_level_0s_ground`, two squares
of 1,536 blocks: the owner's slopes, the spawn's hills and the mountain
north of them; block rows, levels 1 / 2 / 3): openings through level 0's
ground 69,342 / 23,711 / 2,598 on main, **0** now; rows drawn as cave 671,391 / 108,097 / 5,624
on main, 612,568 / 84,423 / 2,728 now; rows open to the sky 108,278 / 26,778
/ 2,350 on main (the count that test prints is of the same-level cells), 51,874
/ 5,036 / 20 now.

**Triangles** (`geometry_census`, every node of the game's selection,
radius 64, squash 2; main -> now): the ground eye 1,758,152 -> 1,768,696
(+0.6%; level 1 +2.2%, level 2 +1.4%, level 3 -0.6%), the hill eye
1,055,690 -> 1,060,558 (+0.5%), the owner's spot 2,733,262 -> 2,751,144
(+0.7%). The gain is underground (the census's own split: level 1's
underground share at the ground eye 31.9 -> 33.1%): a row kept whole
inside a cave that stays open around it has faces of its own. Meshing a
whole selection on one thread (shared machine, the ratio only) took 6, 11
and 10% longer at the three: the border and morph paths ask the rule
through `cell_draws_solid`, which works a neighbour's columns out per call.
**The lever, not built:** keep each border cell's tops and peaks for the
meshing job, as `BorderGround` already keeps its `CellGround`.

**Tests.** `crates/world/tests/coarse_cave_openings.rs`:
`the_owners_floating_block_is_rock_where_level_0_hides_it` (the nodes the
game generates at levels 1 to 3 around the block and beside them: no
opening through level 0's ground, and rows 135 and 136 of the cell at
(5460, 3068) are ground, though every block of them is cave at level 0)
and `no_level_opens_a_cave_through_level_0s_ground` (above; and the levels
still draw caves, some of them open). `a_coarse_cell_is_cave_only_where_all_its_ground_is`
holds the generated nodes to the rule row by row, worked out from the
columns' and the cells' tops; `coarse_caves_nest` is unchanged and green.
GPU: `crates/render/tests/sky_through_ground.rs` renders the game's nodes at
the owner's spot at 2,560 x 1,664 and 2,940 x 1,846: no sky through level
0's ground wider than a sliver around the block. Main drew 108 such
pixels in one cluster 23 wide at 2,560 x 1,664 -- the tour's gap, pixel
for pixel -- and 122, 25 wide, at 2,940 x 1,846; now 22 and 3, no cluster
wider than one pixel.

**What is left.**

- **A sliver at a tower's edge.** The cell at (5460, 3068) is a summit
  (§9.3) and now stands whole from the hill to 140, four blocks wide, where
  level 0's peak is narrower; the cell in front stands at its mean. The
  tower's vertical edge leans a pixel in perspective and the sky shows under
  the lean, one pixel wide: the mean's outline (§9.4's 95th percentile is
  the size of a cell), not a cave. The GPU test lets two pixels through and
  no more.
- **Fewer cave mouths from afar.** Level 3 draws next to none open, level 2
  a fifth of what it did. They arrive on the way in, at the ring that can
  hold them shut where level 0 does.
- **A gap at a vertical seam** between nodes of different levels -- a
  coarser node under a finer one whose cell stands under the finer node's
  floor -- would be the same picture without a cave. Not found by the tour
  and not built here.
- **The far terrain at the join** is taken to meet level 3 with quads of
  its cells' width (§9.3's `EXACT_TOP_QUAD`). Where a wider quad stood under
  a level-3 cave row at the join, the cave could open there; not measured.

### 9.13 At any speed: what is drawn stays drawn until what replaces it is drawn (#454)

**The owner's rule (2026-11-29).** *"houd in gedachten dat het in principe
op elke pc, en wellicht ook op telefoons moet kunnen draaien. als een traag
proces doorschijnende pixels oplevert, is dat niet goed. er kan namelijk
een pc zijn waarop dat proces te traag gaat."* §9.10's rule holds at every
speed of the machine: no rule may hold only because the workers keep up.
So the thread budget is chosen for frame time alone (`threads::ThreadBudget`:
the main thread keeps a core), and every hand-over between two things that
draw the same ground waits for the second to be drawn.

**The check.** `flight::tests::a_slow_machine_shows_no_land_drawn_before_as_nothing`
flies the gate's low flight as `--bench flight` does, on a machine with one
mesh worker, one far worker, and every job of the two pools and of the
search worked out ten times (`ThreadBudget::slow_machine`: the work itself
repeated, not a clock, Rule 1). On the M3:

| | FLICKER frames | worst px | STALE worst | HOLES frames | loading mean |
|---|---:|---:|---:|---:|---:|
| before (#457 + #458) | 603 | 931,256 | 52.4% | 589 / 1,200 | 22.1% |
| path 1 fixed | 671 | 950,754 | 50.3% | 664 / 1,173 | 20.5% |
| paths 1 and 2 | 234 | 529 | 0.048% | 229 / 1,164 | 7.5% |
| paths 1 to 3 | 225 | 14 | 0.005% | 220 / 1,200 | 7.4% |

**Three paths, three rules.**

1. *The strip's stand-in left before the voxels drew all it drew.* The
   voxels' box grew back over the strip (`NodeStreaming::voxel_box`) once
   the nodes the search had seen *so far* in it were drawn, while a node
   still being meshed could hide ground behind it from the search; the
   stand-in had drawn that ground. Now the box grows back only when the
   search's view of this chunk is final -- none running or due -- and every
   node it sees is drawn (`streaming::strip_drawn`). This was first taken
   for the cause of the low flight's hole at frame ~664, pixel (530, 369),
   in every low flight of #457 and #458; it is not -- see the stand-in's
   trees under "what is left".
2. *A search's answer let go of every drawn node it did not reach.* A
   search can only say what it reached. On the slow machine the camera
   outruns the meshes, answers land seldom (every chunk crossing restarts
   the search), the links of held nodes two levels from the selection had
   been forgotten, and from ground nothing was known about the search
   reached 7 nodes -- and the answer let go of the 6,292 drawn nodes it did
   not reach: half the screen sky. A node whose space went two levels finer
   or coarser between two answers had no replacement one level away and
   left at once as well. Now (`NodeStreaming::take_answer`) **what is drawn
   stays drawn while it is selected, seen or not**; a node the selection
   has moved on from stays until every selected node that draws its space,
   at any level (`Selection::tiling`), is drawn -- and those are asked for
   whether seen or not, or it could never go; a node whose space has left
   the render distance leaves once the far terrain draws there (§9.22
   rule 3; at once until #465); and a drawn node's links are never
   forgotten.

   **But only where the search cannot be sure** (`Sure`). A search knows
   how far out it is sure: the nearest node it stopped at for lack of
   links (`visibility::Sight::sure_within`). A line of sight never turns
   back on an axis, so it gets nowhere behind such a node without first
   going as far out as it; what the search did not see and that lies
   nearer is hidden for sure, and leaves as it did before #454 -- and of
   a swap's space, only what may be seen is waited for and asked for. A
   search that met no unknown node -- a fast machine's, every finished
   frame's -- is sure of everything it did not see, so the streamer is
   main's there. Around a camera that has outrun the meshes, the unknown
   is all round it and nothing is sure: everything drawn stays.

   Keeping hidden ground everywhere, as this first did, made the down
   flight show FLICKER 1-6 frames of 1-2 px in the lead's bench (main 0):
   a crack in a pit's floor (below) showed sky in the frame in flight, and
   in the finished frame the underground nodes kept behind it -- what the
   finished frame had drawn from earlier eyes. Measured, not seen by the
   player: the crack is there on main as well.
3. *The far terrain's stand-in was taken down before the next one was
   generated.* With one far worker the box moves on before the next strip's
   stand-in exists, and the strip was left to the far terrain -- to patches
   nobody had generated, or to its coarser quads, whose peaks are lower
   than level 3's (§9.11): a band of sky along the skyline across the whole
   screen at t 10.91 s. Now the stand-in drawn stays until the next one or
   the voxels draw its strip -- and, once no strip waits, until the far
   terrain's own patches over it are generated (`FarPlan::step`).

Each rule has a test that fails without it: `drawn_ground_stays_while_it_is_selected_seen_or_not`,
`a_node_waits_for_all_that_tiles_its_space_however_many_levels_away`,
`ground_the_search_is_sure_is_hidden_leaves`,
`a_swap_waits_for_none_of_its_space_the_search_is_sure_is_hidden`,
`visibility::a_search_is_sure_out_to_the_first_unknown_node_it_meets`,
`an_answer_forgets_no_drawn_nodes_links`,
`the_stand_in_stays_until_the_search_is_final_and_all_it_sees_is_drawn`,
`the_stand_in_stays_until_the_next_one_replaces_it`. The gate's four
flights at normal speed, in the flight harness with this machine's budget:
`the_gate_flights_show_no_land_drawn_before_as_nothing` (ignored, GPU).

**What it costs.** Only where the search is not sure -- a slow machine, a
moment of a burst -- does hidden ground stay drawn and a swap wait for its
unseen space. Without the `Sure` limit, the low flight at normal speed on
the M3 kept 13,226 nodes against 9,789 seen at t 18.3 s, and swap lag
p50/p90/p99 went from 84/151/235 to 101/168/268 ms; with it, a complete
search leaves both as on main.

**What is left**, measured and not fixed here:

- *The old detail's skyline while a swap is late.* On the slow machine,
  14 pixels in a frame: a coarser node's peak is lower than a finer one's
  (its tops are the mean of its columns', §9.9), so pixels just under the
  finished frame's skyline show sky until the finer node lands -- 3.5 s at
  the median there. Nothing drawn was let go. FLICKER 0 at any speed would
  need a coarser skyline never below a finer one: a rendering decision, not
  a streaming one. The slow test holds it to `SLOW_SKYLINE_PX`.
- *A voxel node whose space leaves the render distance leaves at once*,
  and the far terrain draws there once its patches are generated: behind
  the camera on every gate flight, so no flight measures it. **Closed by
  §9.22 rule 3** (#465): it stays until the far terrain draws its ground.
  A jump back of 1.5 km measures it: the far band showed nothing in 6% of
  its pixels until the far terrain had the old box's ground (#466).
- *Ground never drawn because never seen* shows sky when a move reveals it,
  until it loads. That is §9.10's first load, but a pixel that showed the
  ground in front of it a frame before counts as flicker.
- **The stand-in drew no trees** -- the low flight's hole at frame ~664,
  pixel (530, 369), deterministic at the M3's budget. When the box moves
  (t 10.91 s), the far terrain over the new strip -- whose ridges stand
  above level 3's (§9.11) -- gives way to the stand-in, level 3's ground,
  which is lower there and had no trees. The strip's level-3 node then
  lands with a tree on that pixel: land, sky, land. Fixed by #459: the
  stand-in draws the strip's trees, as its nodes will draw them (§9.11, its
  trees).

  **Why main's counter missed it** (a probe of the finished frame at that
  pixel, every node and patch loaded, t 10.89 to 11.20 s). FLICKER
  counts a pixel that showed nothing only where the finished frame at that
  eye shows it *inside* land, on it and on all four sides (`confirm_holes`,
  #384 decision 1, `BENCHMARKS.md` ⁸⁰). Main's thirteen frames of nothing
  fall in two parts:

  | t (s) | the finished frame at (530, 369) | counted |
  |---|---|---|
  | 10.89 | the far ridge, inside land | -- |
  | 10.91 to 11.03 | sky: level 3's ground is lower, and the tree is still to the right | no, and rightly: the finished frame changes too |
  | 11.06 to 11.12 | the tree's left edge: land, with sky at (529, 369) | no: on the finished frame's silhouette |
  | 11.14 on | inside the tree | yes |

  The first part is the change of detail #459 allows: what the far terrain
  drew higher than level 3 goes to sky at the move, in the finished frame
  as well. The second is the gap. Land that is drawn before, and that
  shows as nothing where the finished frame has land on the pixel and sky
  beside it, is not counted. A tree a kilometre off is a few pixels
  across, so nearly every pixel of it is its own silhouette. Main's tree
  landed at 11.14 s, the first frame the counter could have confirmed.
  #458's landed two frames later and was confirmed at 11.14 and 11.16 s.
  Closing the gap means counting pixels on the finished frame's edge too.
  That would also count what the rule exists to leave out: a skyline drawn
  a pixel differently, such as a coarser level's lower peak while a swap is
  late, which is a pop held to `POP_P99_PX`. That changes what gate item
  0's FLICKER counts, which is the owner's call. It is not changed here.
- **A crack in a level-1 pit's floor.** The down flight's eye at t 12.33 s
  ([137.11, 191.78, 72.55]) settled from nothing -- only what is seen, no
  history -- shows a line of single see-through pixels across a pit's
  floor about 240 blocks off ((1902, 925) to (1908, 932)), and seven more
  in the frame. The mesh of that node is the same however it is reached,
  so main draws the crack too; the flight cannot count it while the
  finished frame has it as well. Not a streaming rule. **Fixed in
  §9.6.3** (#460): not the seal or a latent riser but a wall the morph
  turned over, which the arena dropped by its built direction.

### 9.14 The max against the mean, side by side (#423's open decision)

#423's decision 1 names the **max**: a coarse top at the highest column it covers. §9.3 builds the **mean**, with a summit lifted, for the reasons there and in §9.4. The issue was never amended, and the choice is the owner's. This section is what he decides with: both rules are built behind one switch, and both were flown and counted on the M3 on 2026-12-01.

**Why it came back: a late split shows the mean's lower skyline.**

- On the way in, a node splits into finer ones. When the split is late (a slow machine), the coarse node is still drawn, unmorphed, where the finished frame has the finer nodes.
- Under the mean, 32, 39 and 45% of a steep slope's columns stand above the coarser cell at the 160, 288 and 512-block edges (`height_rule_study_report`). Where that is a skyline, the slow machine shows sky where the finished frame has land: FLICKER (§9.13).
- The Linux laptop's slow-machine low flight showed 309 such frames, worst 38 px, over `SLOW_SKYLINE_PX`'s 32 (the lead, 2026-11-30).
- Under the max, no column stands above the cell that covers it, so a late split shows land where the finished frame has sky: a pop, not a see-through pixel.
- A late *merge* is not the mirror case. A node past its band is drawn fully morphed to its parent's shape (`morph.wgsl`'s factor clamps at 1), under either rule.

**The switch.** `cubara_world::TopRule` and `TOP_RULE`, behind the cargo feature `top-rule-max`. Build it from the root with `cargo build --release --features top-rule-max`; the app forwards the feature to `cubara-world`.

- **The default is the mean, unchanged.** `the_game_draws_coarse_tops_by_the_mean` pins it.
- **Fixed at build time.** The voxels, the far terrain, the coarse trees and a server cannot be handed different rules. `the_switch_reaches_every_cell_top`, run in both builds, holds `cell_top` and `cell_top_sampled` to the build's rule.
- **One body for both rules.** `WorldGen::top_over_by` holds both. `under_the_max_rule_a_cell_stands_at_its_highest_column` holds the max, and that a coarser cell is never under a finer one it covers.
- **The world does not change.** Level 0 is the same under both rules, so the simulated, saved and edited world is the same, and `WORLDGEN_VERSION` stays.
- **A measurement build says so.** A `top-rule-max` build prints `TOP RULE: Max` when it starts, and fails every test that pins the mean.

**What the max does not close.**

- A far quad wider than 8 blocks takes the highest of its 4 x 4 samples. That can stand under a finer quad, which samples other columns. A guarantee there needs every column (q^2 heights a quad), or the max kept per level of a pyramid.
- The flights below show what else remains.

**Measured on 2026-12-01.** M3, 1920 x 1080, High for the flights, the two builds of one commit. Other agents were running, so the counts mean something and no time does. The flights are single machine-timed runs, two of each.

| | the mean (default) | the max (`top-rule-max`) |
|---|---|---|
| **slow-machine low flight**, x10 (`a_slow_machine_shows_no_land_drawn_before_as_nothing`): FLICKER frames, worst px; run 1, run 2 | **237, 15 px; 226, 14 px** | **26, 7 px; 27, 7 px** |
| ... HOLES (frames with a hole, all under a late swap) | 231 of 1,197; 222 of 1,200 | 17 of 1,200; 18 of 1,200 |
| ... POPS: swaps; silhouette px max | 87, 11; 85, 14 | 96, 12; 92, 2 |
| **the gate's four flights**, this machine's own budget (`the_gate_flights_show_no_land_drawn_before_as_nothing`): FLICKER frames (worst px), low / high / down / peak; run 1 | 2 (1) / 0 / 0 / 0 | **13 (11)** / 0 / 1 (1) / 0 |
| ... run 2 | 1 (1) / 0 / 0 / 0 | **14 (9)** / 0 / 0 / 0 |
| ... POPS on the low flight, run 1: swaps; px p50 / p99; silhouette px max | 315; 1,376 / 39,313; 5 | 289; 1,894 / 43,386; 2 |
| a steep slope at the 160 / 288 / 512-block edges, mean change, px at 1080 rows (`height_rule_study_report`, today's ground) | +0.1 / +0.0 / +0.1 | **+7.9 / +8.7 / +9.2** (it sinks on the way in) |
| ... its outline, mean px | -1.0 / -1.4 / -1.6 | +5.6 / +5.8 / +5.6 |
| ... columns standing above the coarser cell (what a late split shows as sky) | **32 / 39 / 45%** | **0 / 0 / 0%** |
| ... a summit against level 0's, blocks, levels 1 / 2 / 3 | 0 / -0.8 / -2.2 | 0 / 0 / 0 |
| mean column against level 0, steep, blocks, cells of 2 / 4 / 8 / 16 / 32 / 64 (`stepped_top_rule_report`) | +0.01 / +0.02 / +0.06 / +0.36 / +1.92 / +11.07 | +1.23 / +3.65 / +8.21 / +17.01 / +31.32 / +50.37 |
| voxel triangles, the whole selection, radius 64, squash 2 (`geometry_census`): ground eye | 1,882,208 | 1,911,250 (+1.5%: levels 0 to 2 +2 to +4%, the morph's latent risers; level 3 -3.5%) |
| ... hill eye | 1,076,196 | 1,065,152 (-1.0%) |
| far triangles a frame, Medium x2.7, the census's 40 directions (`far_census_by_kind`): hill / ground / flight eye | 147,198 / 136,094 / 96,709 | 147,294 / 119,835 / 97,397 |
| the owner's mountain, stone share of its pixels at 100 / 220 / 400 / 750 blocks (`mountain_pixels`; level 0 from the same eyes: 6.4 / 6.0 / 5.9 / 5.8%) | 6.4 / 5.4 / 3.5 / 1.5% | 6.4 / 5.4 / 4.2 / 2.4% |
| ... the mountain's pixels at 220 / 400 / 750 blocks | 45,788 / 46,775 / 46,355 | 46,834 / 50,028 / 54,621 (+2 / +7 / +18%: the swell) |
| a coarse tree's foot against level 0's, levels 1 / 2 / 3, mean blocks (7,029 trees; a throwaway probe) | -0.04 / -0.08 / -0.19 | +0.35 / +1.04 / +2.35, 83% of level 3's a block or more up |

**The pictures.** The owner's mountain at four distances, on one line of sight through its peak, 12 degrees down, at 100, 220, 400 and 750 blocks (levels 0 to 3 at the peak):

- **under the default rule, as goldens**: `mountain_at_100..750.png` (`golden.rs`, `the_owners_mountain_at_four_distances`). The game's own selection and morph from each eye, cut to the 256-block square round the peak.
- **under both rules, as screenshots of the whole frame**, with the frames cropped to the nearest one's framing: kept with the lead, not in the repo. A golden of a measurement build would be a second truth.

What the table says, without choosing:

- **The max does what the lead expected of it on a slow machine**: about a ninth of the FLICKER frames and half the worst pixel, in both runs. It is not zero. What is left (26 frames, 11 kept) needs its own look; the far quads' sampled max is one candidate.
- **On this machine's own budget it does worse on the low flight, in both runs**: 13 and 14 frames, worst 11 and 9 px, against the mean's 2 and 1 frames of 1 px. Only 35 and 44% of them are under a late swap. A third run, with the frames dumped, gave 15 frames, worst 10 px; nine frames in a row at 10.8 s show one pixel of sky on a skyline, at the foot of a ridge. It is a hole class of the max's own. A candidate, not checked: the distance morph lifts a node further toward a parent that stands higher. As built, the max is not a default to switch to without that look.
- **What it costs is §9.4's study again**: every slope 8 to 9 px higher at each ring edge and sinking on the way in, summits kept, towers on the crests (§9.3: 87 / 53 / 34 at cells of 4 / 8 / 16 against 33 / 12 / 9). It also adds 18% more pixels of the mountain at level 3, and puts coarse trees 2.35 blocks up in the mean.
- **The triangle budget hardly moves**: voxels +1.5% at the ground eye and -1.0% at the hill eye, far terrain flat at the hill eye and -12% at the ground eye. The frame-time cost is the lead's quiet bench.

**The decision (2026-12-01): the mean at rest, the envelope when late.**
The owner left the choice to the lead (*"maakt me weinig uit"*), and the
table above decides it on his own two rules. The max as the resting rule
is rejected: every slope swells 8 to 9 pixels at each ring edge and sinks
on the way in, and the mountain grows 18% at level 3 -- exactly what the
rule of 2026-11-20 ("nothing may shift as I approach a mountain") forbids --
and on this machine's own budget it flickers where the mean does not. What
the max was wanted for -- a slow machine never showing sky where the
finished frame has land, the rule of 2026-11-29 -- does not need the max at
rest: only a node drawn *late* has to stand over what replaces it, and at
rest no node is drawn that near. So the mean stays the resting rule for
every level, and a node drawn late rises toward its cells' envelope, the
max rule's value, by how far its finer nodes would have moved by now
(§9.25). `top-rule-max` stays a measurement build. #423's decision 1 is
amended to say so (the comment of 2026-12-01).

### 9.15 The owner's mountain in pixels (#423's done-when 3)

The owner's play-test of 2026-11-14 was about pixels: "from afar it is mostly stone; right in front of it, much more grass". The harness (§9.2) holds every level's faces to level 0's by area. `crates/app/src/mountain_pixels.rs` holds what the eye sees, with no GPU.

- **The mountain**: the default seed's highest column (-3069, 239, -3236), and the ground within 80 blocks of it, sideways.
- **The eyes**: on one line of sight through the peak, 12 degrees down, at 100, 220, 400 and 750 blocks out. The game draws the peak at levels 0, 1, 2 and 3 from these.
- **The frames**: each frame is the game's 60-degree frame, cropped to the nearest one's framing (the field of view narrows with the distance), at 640 x 360.
- **What is drawn**: the game's own selection (`desired_nodes_3d` at `VERTICAL_LOD_SQUASH`), the game's mesher as built (no morph, no trees), and the tests' one software depth buffer (`far_census::Raster`).
- **A pixel's material**: its face's texture.
- **The comparison**: each frame against level 0 drawn from the same eye.

| eye, blocks out | level | stone | soil | surface | level 0 from the same eye: stone / soil / surface |
|---|---|--:|--:|--:|---|
| 100 | 0 | 6.4% | 28.2% | 65.3% | 6.4 / 28.2 / 65.3% |
| 220 | 1 | 5.4% | 28.4% | 66.2% | 6.0 / 30.3 / 63.7% |
| 400 | 2 | 3.5% | 32.2% | 64.4% | 5.9 / 31.0 / 63.1% |
| 750 | 3 | 1.5% | 27.9% | 70.6% | 5.8 / 31.5 / 62.7% |
| main's material rule before #432, at 220 / 400 / 750 | 1 / 2 / 3 | 9.2 / 28.8 / 45.6% | 45.2 / 39.2 / 27.8% | 45.6 / 32.0 / 26.6% | |

- **The owner's case is reproduced and gone.** Under main's material rule the mountain at 750 blocks was 45.6% stone, against 6.4% up close. As built it is 1.5%.
- **The difference left is the other way: less stone from afar.**
  - The stone missing at level 3 is on the sides: 1.0% of the mountain against level 0's 5.1%. That is the walls of pits and cave mouths. A coarse level draws a pit as a wider, shallower dent with the same volume (§9.9), so it has less wall.
  - On tops, the pit floors, it is 0.4% against 0.7%.
  - The surface term of §9.2 leaves both out, which is why the harness does not see this.
- **The bounds**, all chosen, not derived, just over the measured:
  - against level 0 from the same eye: 0.5, 1.0, 3.0 and 5.0 points at levels 0 to 3 (measured 0.0, 0.6, 2.4 and 4.3);
  - against the nearest frame: 5.5 points (measured 4.9).
- **Seen red.** Main's material rule is 23 and 40 points over at levels 2 and 3. `the_mountain_pixels_see_the_old_material_rule` keeps that true: a coarse side by its depth below its cell's own top, a coarse top the surface block. Since #475 it asks for each bound by its kind (`mountain_pixels::Bound`), against level 0 and against the nearest frame, at levels 2 and 3 both; it matched the near-against-far message's text before, and the bound against level 0 could be deleted with every test green.
- **What it does not see**: the distance morph, trees, the far terrain, light and texture. It counts materials, not colours.

### 9.16 Trees past the voxel rings (#433 item 1)

The voxel rings end at 1,024 blocks, and until this section the far terrain
beyond them drew bare ground: a strip of wood appeared and disappeared at
the ring's edge as the ring moved. The far terrain reaches 262 km, and some
18 million trees stand in view beyond the edge (the world grows one tree in
twelve chunk columns where a tree may grow, about 325 a square kilometre),
so they cannot all be drawn one by one. **A far tree is drawn one by one
while it is large enough on screen to be seen as one, and then its ground
shows it instead, as a tint of the far terrain's tops** -- the two crossed
by its size on screen, never cut at a ring or a distance.

**Where a far tree stands** (`cubara_world::far_trees`). The trees are the
world's own: `WorldGen::tree_site`, one per chunk column at most, no second
placement (Rule 5). A far patch carries the trees whose trunks stand in it
(`patch_trees`, from `far::generate_with` with `WithTrees`), each **on the
top of the far quad its trunk is in** (`quad_top`): the ground the far
terrain draws there, so a far trunk neither floats nor sinks. At quads of 8
a far quad is a level-3 cell, and a far tree stands exactly where level 3
stands it (`node_trees`: the cell's top plus one;
`a_far_tree_at_quads_of_8_stands_where_level_3_stands_it`); on a wider quad
it moves with that quad's ground, which is the far terrain's own business
(§9.8). Only patches near enough to hold a tree drawn one by one carry
them: the coarsest such level is worked out from the quality's split ratio
and the fade (`cubara-app`'s `far_trees::tree_level`, the same for every
screen height) -- level 6 at Medium and High, 7 at Low. Placing them costs
next to nothing: every tree of every patch up to level 8 around a gate eye,
326,000 of them, in about 60 ms.

**What a far tree is drawn as** (`cubara_render::far_trees::StandIn`): the
oak as three boxes -- its canopy as two crossed arms, its bounds a block
narrower on either side across each, and its trunk below the canopy -- in
the flat colours the level-3 silhouette has per face direction and texture
(the texture's mean, shaded by the oak's openness there: `trees::oak_shades`,
the one table both read). Each box draws only its faces that face the eye,
chosen in `far_trees.wgsl` from the eye's side of the box: eight face slots
a tree, 16 triangles, one instanced draw for all of them, no model vertex
buffer (a vertex index is a slot and a corner). The crossed arms are the
oak's lower canopy exactly, from along an axis, along a diagonal and from
above; at the diagonals of its upper canopy, which the oak narrows, a block
wider.

| at the 1,024 m edge, far tree against level 3's silhouette (48 trees) | one box for the canopy | **two crossed boxes (built)** |
|---|--:|--:|
| top, foot (blocks) | 0, 0 | **0, 0** |
| outline, worst view: mean / worst (square blocks; silhouette 23.5) | 8.4 / 8.7 | **3.4 / 3.5** |
| colour seen, worst view: mean / worst (/255) | 0.9 / 1.0 | **0.6 / 0.7** |
| T3, worst direction: mean / worst (/255) | 0.0 / 0.0 | **0.4 / 0.5** |
| on screen, a wood a kilometre off (`a_wood_swaps_nothing_where_the_voxels_end`): tree pixels drawn by one side only | 33.3% (2,208 far tree pixels against 1,679) | **12.6% (1,860 against 1,679)** |
| triangles a tree | 10 | **16** |

At the ring's edge a square block is 0.83 square pixels at 1080 rows: one
box changed a third of each tree's pixels there (its corners, which the oak
trims), the crossed boxes an eighth. The rest is the upper canopy's
diagonals and pixels on a five-pixel tree's edge that round the other way.

**The fade by screen size** (`tree_scale`, CPU and `fade.wgsl`, one
function both shaders include). A tree is drawn whole while it stands
`FULL_PX` = 3.5 pixels tall or more -- its own height, at the screen's
height in pixels -- shrinks about the foot of its trunk to nothing at
`GONE_PX` = 3, and is not drawn below that: at 1080 rows, whole to 1.3 to
1.9 km and gone at 1.6 to 2.2 km for trunks of 4 to 6, a tree shrinking over
220 to 310 blocks. A taller screen draws them further out. Both are chosen,
not derived; the issue asked for "about 1 to 2 pixels", and the cost decided
3 (below: the owner's choice between 2.5 and 3, on a quiet bench of both).
Shrinking, not thinning: a tree never leaves the screen in one frame, and at
under a pixel it covers a pixel's centre in proportion to its area, which is
what the tint makes up.

**The tint** (`far.wgsl`'s `tree_tint`, `FarTreeTint`). What a tree no
longer drawn whole covered -- `1 - s^2` of its area at scale `s` -- its
top shows instead, in the colour that area shows: so a quad's colour on
screen is the same however much of its trees is drawn one by one. A top
carries how wooded it is (`QuadGround::trees`, the share of the columns its
top is judged on that a tree may grow on: `WorldGen::top_cover`, one pass
with what the top wears) in the fourth byte of its face's third word, which
was free; with the world's density per trunk height
(`cubara_world::far_trees::density`, held to what the world grows within
3% by `the_density_is_what_the_world_grows`) that is trees per square
block. **The share is measured along the line of sight** (the lead's
decision, 2026-11-26, on the estimate that the share canopies cover from
above -- 0.7% -- would leave a fading wood lighter; measured below): a stand-in seen
along `v` hides its top's area of the ground under it and its sides'
facing area over `v.y` behind it -- a shadow as long as the tree is tall
over the slope of the line of sight -- and trees standing at random leave
`exp(-n * hidden)` of the ground in sight. The areas are **a calibration,
the stand-in's faces summed** (#476, below): the crossed arms' overlap is
counted twice, 30 square blocks from above where the canopies cover 21.
Seen straight down the tint is then 0.97% where every column may grow a
tree, where the canopies cover 0.7%; seen low, much more, as a wood is.
**So far wooded land reads darker
green at grazing angles, as a wooded plain does**, and more so the lower
the eye; seen from above it is as before. **The shadow is held to the top's
depth**: only the trees standing on a top can hide it, so of shadows `L`
long on a top `quad` deep the share `1 - L / 2 quad` falls on it, or
`quad / 2 L` when they are longer than the top. Without that the tint
overshot on the far terrain as it is -- stepped every block or two at quads
of 32 and 64, its walls most of what a low eye sees -- where most trees
stand on tops hidden behind the next wall.

**How far out it shows.** The tint is the far tops' everywhere past the
fade, out to the far terrain's edge, and it grows as the line of sight
flattens. Worked out by the same formula (not measured on screen), with
the crossed boxes' faces summed: from the gate's hill eye, a top 2.2 km off shows
4.5% tree colour, 5 km off 8%, 20 km off 27% under 53% haze, 60 km off two
thirds under 90% haze; from a low flight 60 blocks over the ground, 15% at
10 km; from 660 blocks up, 3% at 2.2 km. (The two 2.2 km figures were
worked out with the fade ending at 2.5 pixels, the tallest trees there
still partly drawn; gone at 3, every tree there is tint, which adds a few
tenths of a point.) So near the horizon the tops are mostly the trees'
colour, and the haze is most of what is seen there.

Measured (`a_fading_wood_keeps_its_colour`): wooded land 2.2 km off,
the middle 600 x 30 pixels of 1920 x 1080 all land, drawn with every tree
whole and no tint against no tree and all tint; the largest channel of the
mean colour, on the image's 0-255 scale:

| eye over the spawn | no tint | the share from above (#433's first wording) | line of sight, not held to the top's depth (first built) | **line of sight, held (built)** | held, with the area a stand-in shows (#476) | the game's own fade |
|---|--:|--:|--:|--:|--:|--:|
| hill (300) | 0.5 | 0.5 | 0.8 | **0.3** | 0.4 | 0.2 |
| low flight (100) | 0.4 | 0.4 | 1.1 | **0.4** | 0.4 | 0.0 |
| high flight (700) | 1.2 | 1.0 | -- | **0.1** | 0.4 | 0.1 |

From the hill and the low eye a wood's trees change the land little at
this distance (walls, and trees hidden behind them); from the high eye,
which sees the tops, the trees are 1.2 off bare ground and the share from
above leaves 1.0 of it: that eye is what holds the test to seeing a missing
tint. The bound is 0.6. With the trees gone at 3 pixels rather than 2.5
(the owner's choice, below) the game's fade is the same to a tenth at all
three eyes, and `forest_fading.png`, drawn at 2.5, is within its tolerance
(0.03% of its pixels differ, where 0.5% may): at this distance only the
tallest trees still fade -- they are gone at 2.2 km -- and what they no
longer cover, the tint shows.

**The areas are a calibration (#476).** The stand-in's faces summed
(`StandIn::by_direction`, `TintArea::FacesSummed`) count the crossed
arms' overlap twice: 30 square blocks from above where the canopies cover
21, 33 to 35 from each side where 21 to 23 show. What the stand-in shows
along each axis (`StandIn::seen_by_direction`, `TintArea::Seen`) is the
geometry -- yet drawn against every tree whole it leaves a fading wood
lighter, at every distance measured. So the summed faces are kept as a
calibration, **chosen, not derived**: something else in the model counts
the drawn trees short by about what the overlap adds, and it is not found.

Measured (`fading_wood_by_distance_report`; the far terrain the game
selects round each eye at High and 1080 rows, its trees up to quads of 512
whole against all of them tint, looking along the diagonal 5 degrees down;
each distance a band of ground found by a frame whose fog ramp is the
distance): of the colour the whole trees give the band -- on the channel
they move most, on the image's 0-255 scale -- the share the tint shows,
with the faces summed and with the area a stand-in shows.

| eye over the spawn | 2.2 km | 5 km | 20 km |
|---|--:|--:|--:|
| high (700): the trees move it | -0.94 | -0.99 | -1.54 |
| ... the tint shows, faces summed (built) | **94%** | **98%** | **115%** |
| ... the area a stand-in shows | 63% | 65% | 78% |
| hill (300): the trees move it | -1.17 | -0.68 | -0.65 |
| ... faces summed | **51%** | **24%** | **13%** |
| ... the area a stand-in shows | 33% | 15% | 8% |
| low (100): the trees move it | -2.21 | -0.80 | (not in sight) |
| ... faces summed | **5%** | **2%** | |
| ... the area a stand-in shows | 4% | 1% | |

From the steep eye, which sees the wooded tops the tint is drawn on, the
summed faces show the trees' colour at all three distances and the area a
stand-in shows two thirds to three quarters of it. From the lower eyes
both fall far short, and that is not the areas: there the far terrain is
mostly walls, and a tree standing over a wall is not tinted ("Trees over
walls" below), nor is the share of a tree's shadow that leaves its top
(the hold). The summed faces are the nearer at every distance and eye.
Where the shortfall the overlap makes up comes from -- the colour a drawn
tree shows against the tint's, or what it covers -- is open; a frame with
the density raised until every wooded top is all tint would give the
tint's colour beside the drawn trees' coverage, and tell the two apart.
`a_fading_wood_keeps_its_colour_out_to_20_km` holds the steep eye's share
at 85% to 130% at all three distances (chosen, not derived) and sees the
area a stand-in shows fall short of it; `a_fading_wood_keeps_its_colour`
sees it further from the trees than the summed faces at 2.2 km.

**What is guaranteed** (every claim a test):

| | test |
|---|---|
| a far tree is the world's tree, on its quad's top, in exactly one patch of a level | `cubara_world::far_trees` tests |
| at quads of 8, where level 3 stands it, the same trunk and height | `a_far_tree_at_quads_of_8_stands_where_level_3_stands_it` |
| a quad's wooded share is the share of its columns the placement's own rule lets a tree grow on | `a_quads_share_is_the_columns_a_tree_may_grow_on` |
| the stand-in against level 3's silhouette at the ring edge: foot and height exact, outline, T3 and seen colour within bounds | `a_tree_is_the_same_tree_at_every_distance` (`trees.rs`'s `bounds::FAR_*`) |
| that check fails for a far tree a block up, on another quad's top, of one height, a block wider, unshaded, in the log's colour | `the_far_tree_check_sees_a_wrong_far_tree` |
| on screen at the ring edge, 15% of the trees' pixels at most, colour within 1.0 | `a_wood_swaps_nothing_where_the_voxels_end`, goldens `forest_far_edge_level_3`, `forest_far_edge_far` |
| the fade keeps a wood's colour within 0.6, nearer the trees than the share from above | `a_fading_wood_keeps_its_colour`, golden `forest_fading` |
| the tint's areas are the stand-in's faces summed, a calibration: from the steep eye the tint shows 85% to 130% of the trees' colour at 2.2, 5 and 20 km, where the area a stand-in shows falls short | `a_fading_wood_keeps_its_colour_out_to_20_km` |
| the stand-in's faces summed and what it shows, per direction: 30 and 21 square blocks from above | `the_tint_carries_the_stand_ins_by_direction` |
| a frame draws the trees in view, in reach and not in the voxels' box | `a_frame_draws_the_trees_in_view_and_in_reach` |
| the trees handed to the GPU hold every tree a frame from an eye within the margin shows, over random eyes and views at 1080 and 1664 rows | `the_trees_in_reach_hold_every_tree_a_frame_within_the_margin_shows` |
| they are worked out again only when they can change: never for a standing eye or a patch beyond reach | `the_trees_in_reach_are_worked_out_again_only_when_they_can_change`, `the_far_trees_are_worked_out_again_only_when_they_can_change` |
| a frame hands over every tree it shows, and few it does not | `a_frame_hands_over_every_tree_it_shows_and_few_it_does_not` |
| each form of tree has its own stand-in on the GPU, and is drawn as itself | `every_form_of_tree_has_its_own_stand_in_on_the_gpu`, `every_form_of_tree_is_drawn_as_itself` |
| by view or all round, with shared corners or without: the same picture | `a_frame_is_the_same_however_its_far_trees_are_drawn`, `shared_corners_make_the_same_faces` |
| the window's frame hands the trees in reach to the GPU, at the frame's own height | `a_frame_hands_the_far_trees_in_reach_to_the_gpu` |
| none is drawn while none of the far terrain is: the frame is the one with no far trees | `the_far_trees_are_not_drawn_while_the_far_terrain_is_not` |
| a tree is whole to 1.3 to 1.9 km at 1080 rows and gone at 1.6 to 2.2 km (`FULL_PX`, `GONE_PX`) | `a_tree_fades_between_full_and_gone_by_its_size_on_screen` |
| the shader drops only trees off screen: never one whose box the frustum can see, at either aspect | `the_shader_drops_only_trees_off_screen` |

**What it costs.** The first build culled the trees on the CPU every frame
(squares of 128 blocks, then each tree) and uploaded the ones in view
whenever they changed -- every frame the camera turned. The lead's quiet
bench of it (M3, Medium, 1920 x 1080, 2026-11-27): the gate's ground and
hill eyes at 992 and 935 FPS against 1,106 and 1,064 with `--far-trees
off`, CPU/frame +0.052 and +0.069 ms; at 2560 x 1664, 17 and 19% fewer
FPS; the flight eye, which draws no far tree, 9% fewer -- the tint. The gate
fell to Low. Three changes since:

- **Nothing a frame does on the CPU scales with the trees.** The trees
  within their reach plus `REACH_MARGIN` (64 blocks, chosen, not derived)
  of where the eye stood are worked out (`FarTreeSet::in_reach`) and
  uploaded only when `ReachCache` says they can have changed: the eye moved
  past the margin, the anchor, the screen's height or the fade changed, the
  voxels' box moved, or a patch came or went within reach of where they
  were worked out. A standing eye -- every gate eye, however the camera
  turns -- works them out once; a flight, every 64 blocks it flies.
  `far_trees.wgsl` drops, in its first lines, a tree faded out or off
  screen: a sphere about its middle that holds it at every size it fades
  through (`StandIn::radius`) behind the eye or past a side plane, by a
  bound on the plane's normal read from the view-projection.
  `FarTreeSet::visible`, the per-tree definition of what a frame shows, is
  now what the drawing is held to and what a census counts; no frame works
  it out.
- **The tint reads three faces, not five, with no local array**: a
  stand-in's top and, along each horizontal axis, its side towards the eye
  (the other faces away: a projected area of nothing), and the distance
  within which every tree is whole is worked out once (`TintGpu`'s
  `view.y`), not per vertex. The same arithmetic: `forest_fading.png` and
  the fade's numbers are unchanged.
- **The far trees' shader compiles on DX12**: the first wrote a corner's
  coordinates through a varying index (`p[axis] = ...`), which DX12's shader
  compiler cannot address; the corner is now a mask.
- **Not underground** (#477): the trees stand on the far terrain, so while
  none of it can be seen (`Renderer::set_far_shown`, #424) they are neither
  worked out nor drawn. Before, an eye shut in underground still handed the
  GPU every tree in reach each frame -- 2,000 to 7,000 at the gate's eyes
  (the table below), 70,000 to 225,000 vertex shader runs -- all hidden.

**Since #365 a frame hands over the trees in its view, 20 vertex runs each.**
The lands' woods hold three to four times as many far trees as the open land
the counts below were made on, and at every eye most of those in reach stood
beside or behind it. They are worked out and uploaded as above, no oftener,
but lie in the buffer square by square (`TILE_BLOCKS`), the squares in the
order they lie round the eye; each frame asks the view about those squares --
some 700 at most, however many trees stand on them -- and draws the ones in it,
neighbours in one run (`TreesInReach::in_view`, `RUN_GAP`). And a tree's faces
share their boxes' corners, the light and haze of a face those of its middle
(`vs_corner`): the same 16 triangles from 20 vertex runs for 32. The
counts are in `docs/BIOMES.md` 11. `Drawn` still draws the old way, for the
bench to weigh the two (`CUBARA_TRY`), until the lead has measured them.

**Where the fade ends: the owner's choice after the second quiet bench
(2026-11-30).** The lead benched the cost cut quietly (M3 on AC, Medium,
1920 x 1080) with the far trees gone at 2.5 pixels and at 3, each against
`--far-trees off`, at the gate's hill eye -- the eye that holds 1,000 FPS
by the least. Gone at 2.5 they cost it 5.6% and left about 1% over 1,000
FPS (1,011 and 1,006 in two runs); gone at 3, 3.9% (1,030 and 1,022). The
two pictures look nearly the same. The owner chose 3: `GONE_PX` is 3 since,
and the counts below are at 3.

Counted along the bench's camera path (`far_trees_census`'s
`far_trees_drawn`, Medium; High hands over and shows the same):

| screen, gate eye | far trees held | handed to the GPU (vertex shader runs) | shown a frame (most) | triangles shown |
|---|--:|--:|--:|--:|
| 1920 x 1080, ground | 29,359 | 2,280 (72,960) | 481 (539) | 7,704 |
| 1920 x 1080, hill | 29,359 | 2,217 (70,944) | 489 (547) | 7,818 |
| 1920 x 1080, flight | 20,362 | 0 | 0 | 0 |
| 2560 x 1664, ground | 80,411 | 7,046 (225,472) | 1,453 (1,491) | 23,256 |
| 2560 x 1664, hill | 80,411 | 6,987 (223,584) | 1,481 (1,516) | 23,702 |
| 2560 x 1664, flight | 76,534 | 1,065 (34,080) | 0 | 0 |

A tree handed over but not shown costs its 32 vertex shader runs up to the
drop (the fade, one matrix product and four comparisons); one shown, the
whole shader, as before. A taller screen draws trees whole further out, so
three times as many at 1664 rows as at 1080. The fade is what decides the
count (`GONE_PX`, one constant): at the 1080-row hill eye, gone at 2 pixels
drew 1,587 trees in the first build's count; gone at 2.5 the census above
counted 3,712 handed over and 854 shown (910 at most, 13,672 triangles);
gone at 3, 2,217 and 489 -- 40% fewer handed over and 43% fewer shown. One
box for the canopy would be 10 triangles a tree for the third of each
tree's pixels changing at the ring edge measured above.

No FPS here: the gate and flight rows are the lead's, on a quiet machine
(`--bench gate`, `--bench flight`). `--bench` logs the trees handed to the
GPU and their vertex shader runs. `--far-trees off` draws the same commit's
bare far ground -- the window, the benches, a flight and `--screenshot` --
for an A/B without a second build, as `--fog off` does.

**What is left, and why.**

- *A strip handed over* (§9.11). While the strip the voxels' box gained
  loads, the far terrain is holed at the box the voxels want, so none of
  its own trees stand in the strip: the strip's trees are the stand-in's
  to draw, and they are #459's (§9.11, "its trees") -- level 3's own
  silhouettes, through the nodes' pipeline, so the hand-over to the
  strip's nodes changes no pixel. This section's first build drew them as
  far trees (the crossed boxes at quads of 8 where level 3 stands them, a
  hair behind); a node of the strip drawn meanwhile kept its silhouettes
  in front, but where the crossed boxes reach past a silhouette -- an
  eighth of the trees' pixels, 12.6% at the ring's edge above -- they
  showed until the strip's last node was drawn: a change at the
  hand-over. They were dropped for #459's (the lead, 2026-11-30: one
  implementation per concern, and nothing visibly changes at a
  hand-over).
- *Trees over walls.* The tint is the tops'; a tree standing behind a wall
  and showing over it is not a wall's colour, so the far terrain's walls
  are never tinted. Measured above as what is left at the low eye.
- *Cheaper.* A box's three faces share seven corners; with the face's
  normal taken from the screen derivatives in the fragment shader a tree
  would shade 20 vertices where it shades 32.

### 9.17 A late swap slides: R6 on the morph (#380)

**What the morph leaves.** The distance morph makes a swap that happens
where the selection makes it move nothing (§9.6 to §9.6.3): at that frame
the finer node draws its parent's heights and colours. But a swap happens
when its meshes have landed, and that is later than the selection asked
-- on a slow machine, under a fast camera, after a long search (§9.13) --
and then the finer node arrives at a factor short of 1 and its difference
from its parent appears on one frame. So does whatever the morph does not
move at all: ground beside caves and pits, across a node's floor, the
trees (§9.6's floor). #380's R6 is for those: **a detail swap slides over
250 ms instead of trading places on one frame**, on top of the morph.
(Amendment H's measurement, at the end of this section, kept the game's
slide on; `--swap-fade-ms 0` turns it off, for an A/B.)

**The rule** (#380 decisions 1 to 6 and amendments A to F; `crates/render/src/fade.rs`):

- **The incoming nodes rise.** A node that replaces drawn ones -- a held
  node over its space, coarser (it split from it) or finer (they merge into
  it) -- arrives its swap's `delta` below its place and rises to it over
  the first half (`MeshedNode::rise`; `streaming::rises_of`).
- **The outgoing nodes hold, then sink.** A node whose Remove is ready
  holds at full height for the first half -- everything that replaces it
  arrived no later, so it finishes rising under it -- then sinks by its
  `delta` over the second and only then leaves (`Leaving::sink`;
  `streaming::sink_of`). A node nothing selected replaces (its space left
  the render distance, or the search is sure it is hidden) leaves at once
  -- out of the render distance, once the far terrain draws its ground
  (§9.22 rule 3), and then without sinking.
- **`delta` is one vertical cell of the coarser level** (decision 2): 1
  block at levels 0 to 2, 4 at level 3 (`NodeKey::cell_height_blocks`),
  worked out by `cubara-app`, whose level rule it is (amendment A).
- **Edits never slide** (decision 3): an Insert for a node drawn and not
  sliding stands at once, whatever its `rise`.
- **Time is passed in** (decision 4): `Renderer::advance_fades(step)`,
  the game's `dt`, the flight's real frame time, the pop measure's fixed
  1/60 s. A node's slide is a pure function of its own times
  (`fade::lift`).
- **Overlaps are defined** (decision 5, amendment B): a node asked to
  leave while still rising rises on through its hold and sinks from full
  height; a node wanted back while it sinks rises from where it is, over
  one half; one wanted back while it holds simply stays -- its rise goes
  on as it was. That last is not the issue's wording ("cancels its sink
  and returns to full height") made literal but the reading the property
  test forced: a fresh rise from where it stood ended later than the nodes
  it had replaced were told, and they sank from under it (seed 1, frame
  79: a column with nothing at full height over it).
- **Trees** (amendment C): a node's tree instances go in when its rise is
  complete and out when its hold ends, so the same oak drawn by old and new
  hands over at full height.
- **Cost** (decision 6): only the sliding nodes' origins change, and
  they go up from the arena's own copy (`ChunkArena::flush_lifts`);
  nothing on a frame where nothing slides. Slots are reused
  last-in-first-out, so the sliding nodes' slots are scattered -- on the
  low flight 31 of them (p50; 115 at p99) in 26 runs (101) over a range
  of 1,400 slots (1,788) -- and one write of the range writes mostly
  slots that did not change. Writing each run alone would write only
  those, **but wgpu makes a staging buffer for every `write_buffer`**, so
  a write costs something of its own (#477). Measured on the M3
  (`render::tests::lift_flush_cost_report`, release, one run, not a quiet
  machine), CPU a frame: a write a run 0.072 ms at the low flight's p50
  and 0.258 ms at its p99, one write of the range 0.013 ms (22 KB, 28
  KB); with 2,000 nodes sliding over all 16,384 slots -- the case #380
  budgets at 0.05 ms -- 4.97 ms against 0.037 ms (256 KB), and the GPU
  done 2.3 ms after the submit against 0.16. So runs of sliding slots at
  most `LIFT_MERGE_GAP` = 1,024 slots apart go up in one write (chosen,
  not derived: a write costs 2.3 to 5.7 us, a slot's 16 bytes about 1.7
  ns, so closing a gap is the cheaper up to some 1,400 to 3,400 slots):
  one write a frame on every slide measured, and clusters further apart
  than that written apart. `--bench flight` prints a `LIFTS` line: per
  frame, the bytes of the origins the slides changed, the bytes written
  and in how many writes, and the bytes one write of the range covers,
  p50/p99/max. On the low flight: the slides change 512, 1,952 and 2,176
  bytes, and 22,432, 29,360 and 29,520 go up in 1, 1 and 2 writes -- the
  range #470 wrote, but split on the rare frame whose slides lie in two
  clusters; written a run at a time (the first try) the same flight took
  26, 101 and 113 writes, and the uploads its frames spent 0.28 ms on
  average against 0.14 (not a quiet machine). On a
  full arena a swap's Remove applies at once -- and, so that nothing it
  covered is left below its place, every node still rising stands at once
  too (`Fades::stand_all`; the issue said only the first half: a hole on a
  full arena would be a see-through pixel that depends on loading).

**Three changes from the issue, and why.**

1. **No node holds below full height** (the lead's amendment of
   2026-12-01 to decision 2 and amendment B, posted on #380 as amendment
   G; `fade::HOLD_BIAS = 0`). The
   issue held a leaving node 0.01 block low to keep it from z-fighting with
   a replacement that had finished rising. But the held node is the cover
   over ground whose replacements are still rising under it -- the last of
   a swap's children lands with its parent's Remove, so for most of every
   hold -- and a cover a hundredth of a block low opens a slit that high at
   every seam it shares with a node that is not sliding: two columns of one
   height draw no face between them, so a grazing ray that passes over the
   held node and reaches the neighbour's side of the seam below its top is
   inside the neighbour's ground, where no face looks back, and shows
   whatever lies beyond. At 0 the cover stands exactly where the node is
   drawn when nothing slides, so no seam moves. What 0 costs: a
   replacement that has finished rising is coplanar with the held node
   until the hold ends -- the coexistence the streaming already had (a
   swap's first children drawn with their held parent until the last one
   lands), 125 ms later and never longer. Shown both ways: by geometry
   (`fade::slit::a_held_node_below_full_height_opens_a_slit_at_its_seam`, a
   fan of grazing rays over a real slide: the 0.01 lets rays through, 0
   none), on the GPU
   (`swap_slide::a_held_node_below_full_height_shows_the_sky_through_its_seam`,
   the window's renderer at 512 x 384, a block from the seam: a line of
   sky across the whole view, up to 2,048 pixels in a frame, at 0.01; none
   at 0), and in the decision-5 property test, where with 0.01 a
   column has nothing at full height over it for most of a hold
   (`with_the_issues_bias_a_held_node_is_the_only_cover_and_is_low`). The
   coexistence against main's, from the issue's fixed-camera setup: below.
2. **The shaders find a sliding node's floor by rounding** (decision 2 said
   "no shader change"; it was written before the morph). Since §9.6.3
   `mesh.wgsl` and `trees.wgsl` find the morph's slab from the node's
   origin, and a sliding node's origin is lowered by its lift: read as the
   floor, it would put every sliding node whose floor is a slab's in the
   slab below, with another factor than its neighbours. `morph.wgsl`'s
   `node_floor` rounds the lifted height to a multiple of 16 blocks -- a
   node's floor is one, from an anchor that is a multiple of 4,096 -- which
   is exact for any lift under 8 blocks (`MAX_LIFT`; the largest `delta`
   is 4, asserted in `streaming`'s and `fade`'s tests and refused by
   `ChunkArena::set_lift`). No discard, so hidden-surface removal on the
   M3 stays on, which is what decision 2's "no shader change" protected.
   Its CPU twin is `cubara_render::node_floor`
   (`a_lifted_nodes_slab_is_its_floors`, seen to fail with the unrounded
   origin).
3. **A node below its place loses every depth tie** (#380 amendment H;
   `mesh.wgsl`): a lifted node's clip `z` is moved back by
   `LIFTED_DEPTH_SCALE`, so a slide's lifted copy never wins a pixel
   against the copy at its place. Another shader change decision 2 did
   not foresee, and why it is needed: below, after the measurements that
   found it.

**Measured: the pop measure** (#380 decision 7, amendment D;
`flight::tests::print_swap_pop`). The camera stands at the low flight's
start, (8, 120, 8) looking (1, -0.15, 0.3), while the streaming eye moves
16 blocks in x eight times, each step drawn until nothing loads or slides;
every frame is handed 1/60 s; 1920 x 1080. The number is the most pixels
over the goldens' tolerance that change between two frames, inside the
union of the screen boxes of every node that left the arena during the
step -- in either arm, the same union for both -- over every frame of the
eight steps. Three runs of each arm, the slide on and off, alternating,
from one binary. The morph is measured from the camera while the
selection moves ahead of it, so the measure's swaps are **on time at
steps 1 to 4 and early at steps 5 to 8** -- there a level-1 node 224 to
288 blocks from the camera, in or past its own band (drawn partway to
fully as level 2), splits into children drawn as level 1 is built, and
up to a whole level-1-to-level-2 morph is undone on one frame. (This
section said "a late swap by construction" until amendment H: a late
swap is the mirror, children arriving short of factor 1, which the game
makes and only the late arm below does.)

| run | fade on: changed px max | fade off: changed px max | land/nothing flips max, on / off | land-to-land share at the max frame, on / off |
|---|---|---|---|---|
| 1 | 3,116 | 7,230 | 31 / 57 | 1.000 / 0.993 |
| 2 | 3,267 | 7,230 | 31 / 53 | 1.000 / 0.993 |
| 3 | 3,288 | 7,230 | 31 / 57 | 1.000 / 0.993 |
| **median** | **3,267** | **7,230** | | |

**2.2 times fewer, not 4: decision 7's done-when is not met.** The worst
frame of either arm is all land to land: no silhouette moves (its shift is
0 in every run) and almost no pixel goes between land and nothing (31
against 57). What changes on it is not the texture's tiling: since #432
every level lays one texture tile per block on the block grid, and at an
on-time swap the colour morph (§9.6) has made both levels draw the same
texels in the same light. (This paragraph blamed "the coarse cell tiles
its texture once per cell" -- amendment D's known limit, which predates
#432 -- until amendment H.) Amendment H's per-step runs (below) say what
it is instead. Fade off, the maximum is the early splits of steps 5 to 7,
which undo a level-1-to-level-2 morph's layer and openness on one frame
over ground at one height in both levels. Fade on, it is the slide's
own: the walls of a lifted node z-fight the cover's, a different texel
every frame, in every swap, on time or not.
(Not the hold's
bias: at the issue's 0.01, `CUBARA_HOLD_BIAS=0.01`, one run measures 3,236
against 7,230 -- the same.) A texture cross-fade would spread what the
early splits switch, and is a shader change outside decision 2: the
owner's eye decides whether it is worth an issue (amendment D). "Nothing
got worse" held for the maxima as they were compared -- every frame of
the slide at most the worst frame without it, in the coexistence window
too (the frames in which a held node is drawn beside its replacements:
the worst of them is the worst of all, 3,116 to 3,288 with the slide
against 7,230 without -- the lead's condition 2), and all eight steps of
all three runs end on the same frame, byte for byte, in both arms -- but
not step by step: the slide's worst frame was an on-time step's, and it
made every on-time step worse than the swap at once (amendment H, below).

**Measured: the flights** (`flight::tests::the_gate_flights_show_no_land_drawn_before_as_nothing`
and `a_slow_machine_shows_no_land_drawn_before_as_nothing`, this branch's
release test binary, M3, not quiet -- counts, not timings; the slide off is
`CUBARA_SWAP_FADE_MS=0`, the same binary):

| flight | slide on: HOLES / FLICKER / STALE | slide off: HOLES / FLICKER / STALE |
|---|---|---|
| low | 2 of 1,197 / 2 frames, 1 px / 3; again: 3 of 1,173 / 3 frames, 1 px / 3 | 5 of 1,169 / 5 frames, 1 px / 3; again: 2 of 1,196 / 2 frames, 1 px / 3 |
| high | 0 of 1,197 / 0 / 0 | |
| down | 0 of 900 / 0 / 0 | |
| toward the peak | 0 of 1,800 / 0 / 0 | |
| low, slow machine (x10) | 219 of 1,200 / 225 frames, worst 13 px / 58 | 225 of 1,200 / 230 frames, worst 14 px / 58 |

Every hole of the low flight, with the slide and without, is §9.13's: the
stand-in's tree at pixel (530, 369), t 11.14 to 11.21 s (#459, not merged
here); main counts one or two a flight on a quiet machine. Amendment F's
STALE on the low flight, two runs each from one binary: 3 and 3 kept
frames with the slide, 3 and 3 without -- not more. The slow machine's worst frame is the old
detail's skyline while a swap is late (§9.13: 14 and 16 pixels measured on
main; it may show 32).

**A node below its place loses every depth tie** (#380 amendment H).
The pop measure with two more arms beside it, which never decide
(`flight::PopArm`): **aligned**, the morph measured from the streaming
eye, so every swap happens where its bands put it -- the game's on-time
swap; and **late**, the streaming eye starting the whole walk behind the
camera, so step k's rings stand 128 - 16k blocks nearer than designed --
the game's late swap. One binary (main `5fef8e8` with the arms), M3,
three runs each, medians of the worst frame's changed pixels:

| arm | what its swaps are | fade on | fade off | |
|---|---|---|---|---|
| base | on time at steps 1-4, early at 5-8 | 3,022 | 4,208 | 1.4x better |
| aligned | on time | 2,990 | 1,051 | **2.8x worse** |
| late | 112 to 0 blocks late | 6,697 | 11,480 | 1.7x better |

Per step, the slide made every on-time step worse -- the base arm's steps
1 to 4 and every aligned step -- and the late arm's steps 48 blocks late
or less as well; it made the early steps and the very late ones (64 to
112 blocks) better. With the slide on, base and aligned agreed step for
step within 13% although their fade-off maxima differ up to 9x. So the slide's worst frame was not what is left of the switch it
spreads but something it does in every swap. **What it is:** at an
on-time hand-over the finer node (factor 1) and the coarser (factor 0)
draw the same surface -- tops, walls row on row (`cubara_voxel`
`Morph::target`), colours (§9.6). The slide draws the two together for a
quarter second with one of them up to `delta` below its place. That
parts their tops -- the lower is under the cover -- but not their walls:
a riser of the lifted node lies in the plane of the cover's riser, its
texture `l` rows lower. The mesh pipeline tests depth `Greater` on
`Depth32Float`, and two meshes' triangles in one plane interpolate its
depth only up to rounding, so which wall wins a pixel is arbitrary and
changes every frame as `l` does: the walls flicker. In a split the
lifted children even win every exact tie, since the arena draws finer
levels first (`NodeId` order, #81) and `Greater` keeps the first of two
equal depths. The streaming slides every swap (`rises_of`, `sink_of`), on
time or not.

**The rule.** `mesh.wgsl`'s `vs_main`: a node whose origin is not its
floor (`node_lifted`, beside `node_floor` in `morph.wgsl`) has its clip
`z` multiplied by `LIFTED_DEPTH_SCALE` = 1 - 2^-18 (**chosen, not
derived**: 32 to 64 ulps of a depth value against the few by which two
interpolations of one plane differ; 0.0008 blocks at 200, 0.004 at
1,000). Reverse-z, so the node moves that far back; `x`, `y` and `w` are
untouched, so is what it covers: no crack, no slit. Decision 5 keeps a
node at its place over every column at every instant, and with
`HOLD_BIAS` 0 the cover is always at its place, so the cover wins every
face it shares with a lifted node, and a lifted node shows only where it
stands above it -- what the slide is for. An on-time swap then shows
nothing the swap at once would not, but for a level-0 tree's canopy edge
moving up a block as it rises (amendment C's known limit).

- **Exact.** A node at rest stands on a multiple of 16 blocks from the
  anchor, an exact `f32`, and `node_floor` returns it unchanged; a lifted
  one rounds back to its floor (under `MAX_LIFT`). So the predicate is
  true exactly while a lift moves the origin's `f32`; a lift too small to
  move it draws the node at its place anyway. CPU twin
  `cubara_render::node_lifted` (`a_node_is_lifted_exactly_while_it_stands_below_its_place`).
- **At rest nothing changes**, bit for bit: no node is lifted and
  `select` hands `clip.z` back untouched. No data, no buffer, no CPU, no
  time (Rules 1 and 2: the lift is already in the origin); no discard and
  no fragment depth (decision 2's concern, the M3's hidden-surface
  removal).
- **One rule, one shader** (Rule 5): only `mesh.wgsl` draws lifted
  geometry. A node's tree instances are not drawn while it rises or sinks
  (amendment C), and the far terrain never slides.
- **Cost**: a compare, a select and a multiply per vertex of `mesh.wgsl`
  (`node_floor` is the morph's already); nothing else. The gate before
  and after is the lead's quiet bench.
- **Pinned by** `swap_slide::an_on_time_swap_shows_nothing_while_it_slides`
  (CI, 512 x 384, 1/60 s): a slab a block above the ground in front of
  it, its wall toward the camera, replaced by the same slab (`rise` 1,
  `sink` 1) -- the arrival a level finer, so drawn first, as a split's
  children are, and the test asserts it sorts first: a cover drawn first
  would win the exact ties by itself and hide the flicker. Every frame of
  the slide is byte-equal to the settled one.

- **Seen to fail** (by hand, the CI test above): with `LIFTED_DEPTH_SCALE`
  = 1.0, and again with `node_lifted` always false, frames 2, 8 and 18 of
  the slide differ from the settled one by 2,046, 4,926 and 2,046 pixels;
  with `node_lifted` always true -- every voxel moved back, the cover with
  it -- frames 2, 8, 12 and 18 differ (2,046, 7,358, 3,902, 2,046
  pixels), while the golden images see it only in their printed deltas:
  26 of their 49 comparisons change by a few pixels (terrain from 0 to
  0.0001% of its pixels, max delta 64), and all pass within tolerance.
  Built as it is, the rule leaves `terrain`, `cave_mouth`, the four
  `forest_level` images and most others byte-equal to their committed
  images (max delta 0): at rest nothing changes.

**Measured with it.** The three arms again, one binary (this branch's
release test binary), M3, 1920 x 1080, 1/60 s, three runs each, 22:01 to
23:43 under `gpu-serial` -- counts, not timings. Medians of the worst
frame's changed pixels (each run's in brackets):

| arm | fade on | fade off | | before the rule |
|---|---|---|---|---|
| base | 1,579 (1,629, 1,573, 1,579) | 6,003 (6,003, 8,229, 5,022) | 3.8x better | 3,022 / 4,208, 1.4x better |
| aligned | 873 (876, 873, 843) | 1,066 (1,092, 1,051, 1,066) | 1.2x better | 2,990 / 1,051, 2.8x worse |
| late | 4,744 (4,744, 5,018, 3,707) | 14,503 (11,480, 15,633, 14,503) | 3.1x better | 6,697 / 11,480, 1.7x better |

Per step, medians on / off (before the rule in brackets):

| step | base | aligned | late (rings nearer by) |
|---|---|---|---|
| 1 | 473 / 660 (2,041 / 639) | 522 / 710 (2,039 / 639) | 1,630 / 2,202 (1,660 / 3,336) (112) |
| 2 | 625 / 1,051 (1,309 / 1,051) | 602 / 1,051 (1,286 / 1,051) | 1,531 / 2,952 (1,600 / 1,826) (96) |
| 3 | 669 / 845 (3,022 / 859) | 671 / 859 (2,990 / 824) | 4,744 / 14,503 (6,697 / 11,480) (80) |
| 4 | 736 / 920 (1,497 / 981) | 514 / 528 (1,587 / 519) | 536 / 1,711 (772 / 1,711) (64) |
| 5 | 1,509 / 2,801 (2,672 / 3,986) | 454 / 954 (2,770 / 954) | 414 / 1,050 (875 / 575) (48) |
| 6 | 1,579 / 6,003 (2,014 / 3,871) | **847 / 757** (1,997 / 767) | 730 / 782 (2,574 / 1,410) (32) |
| 7 | 1,409 / 5,172 (1,800 / 4,076) | 541 / 604 (1,976 / 458) | 925 / 1,183 (3,542 / 1,133) (16) |
| 8 | 914 / 2,543 (1,427 / 3,116) | 766 / 781 (1,266 / 725) | 528 / 701 (3,814 / 640) (0) |

Amendment H's predictions: base, steps 1 to 4 fade-on at most fade-off
and steps 5 to 8 under 1,427 to 2,672 -- met; late, steps 5 to 8 no longer
worse and step 3 under 6,697 -- met; aligned, every step fade-on at most
fade-off -- **met in 7 of 8**: step 6 is 847 against 757, and it is so in
every run (847 / 767, 873 / 757, 843 / 757). Its worst frame is in the
same place in all three: 15 to 23 rises ended on it, 3 to 5 holds, nothing
arrived and nothing left -- children reaching their place beside parents
still holding, the coexistence at their places that the rule leaves by
design, and their trees going in (amendment C); every fade-off maximum is
an arrival or a removal. The deciding base number is 3.8x (1,579 x 4 =
6,316 over 6,003): #380's 4x is not met, and its denominator moved
again, 5,022 to 8,229 within one binary. The **total** over a step
(decision 7's second half) is 2 to 8 times the swap at once's in every
step of every arm (aligned step 1: 6,000 against 1,105): a slide changes
a textured surface's pixels on every frame it moves it, which is what
spreading a pop costs in that sum.

**The game's default stays the slide** (amendment H, decision 6, as amended
2026-12-14). The pre-registered rule was that the game slides only if no
step of the aligned arm got worse, and step 6 did (847 against 757 px, in
every run), so the first version of this amendment turned the slide off.
The owner's direction of 2026-12-14 -- finish the engine, put in the
improvements already known, accept it is not perfect -- and the numbers
over the whole measurement decide it the other way: with the rule, the
slide has 3.8x fewer jumping pixels at the worst frame in the base arm, 3.1x
for late swaps (a slow machine, the case the owner's standing rule is for),
and 1.2x for on-time swaps; turned off, the game would be worse than main
today for the late ones. So **nothing about the default changes**:
`--swap-fade-ms` and the flights' `CUBARA_SWAP_FADE_MS` default to
`cubara_render::FADE` (250) as before, 0 swaps at once, and the rule is
what this amendment adds. The decision-6 criterion is **not met in one
step** and that is recorded as an open point, not hidden: the aligned arm's
step 6 is 873 against 816 px in the run dumped for it (2026-12-14, run
with `CUBARA_POP_ARM=aligned`), its worst frame is the one where 29 rises
and 11 holds end together (nothing arrived), and 670 of the 873 pixels lie
inside boxes of level-1 nodes short of their band -- the nodes' trees going
in at the rise's end (amendment C) beside parents still holding. That is
the design (trees hand over at full height), not a defect with a small
fix; making it smaller means spreading the trees' arrival (a dither or a
staggered end), which is new work and not taken here. The step-6 frames were
not dumped as images.

**Not measured here: the cost.** The gate, the flights' frame times and
`fade_cost_report` are the lead's quiet bench (the PR's commands). The
flush's own, by gap, is `lift_flush_cost_report` (#477, above).

**Pinned by**: `fade::tests` (each phase of a slide; an edit stands; no
sink or no room leaves at once; the trees' two moments; a node wanted back
rises from where it is; a full arena stands every rise);
`fade::property::at_every_instant_some_node_over_every_column_is_at_full_height`
-- decision 5's property over the real queue and slides, driven by a
streamer that keeps the streaming's contract, 300 seeded random flights of
splits and merges with frames of 1 to 70 ms: every column has a node at
full height over it on every frame, no node moves faster than a delta a
half, a node leaves only once sunk by its sink, and everything settles
where it is selected -- and decision 9's two interleavings by name
(`a_child_still_rising_that_splits_again_rises_on_and_sinks_from_full_height`,
`a_node_wanted_back_while_it_sinks_rises_from_where_it_is`);
`streaming::tests::a_node_replacing_a_held_one_rises_by_the_coarser_levels_cell`,
`a_swapped_node_sinks_by_the_coarser_levels_cell_and_a_dropped_one_not_at_all`,
`a_mesh_replacing_a_held_node_is_handed_over_to_rise` and
`no_swap_slides_a_node_further_than_the_renderer_can_follow`;
`arena::tests::a_lifted_nodes_slab_is_its_floors`,
`the_shaders_find_a_sliding_nodes_slab_from_its_floor`,
`a_node_is_lifted_exactly_while_it_stands_below_its_place` and
`the_terrain_shader_moves_only_a_lifted_nodes_depth_back`;
`render::tests::a_lift_lowers_the_origin_and_the_culling_box_and_survives_a_rebase`
(the lift lives in the slot, §7's S2);
`render::tests::a_flush_writes_the_sliding_nodes_origins_and_only_the_gaps_it_may`,
`arena::tests::a_flush_closes_only_the_gaps_it_may` and
`the_lifted_slots_are_the_runs_of_the_slots_set` (#477); and three GPU tests
(`crates/render/tests/swap_slide.rs`): the issue's CI test of the
mechanism (`a_one_block_step_slides_instead_of_popping`: one synthetic
swap, a one-block step against the sky, 1/60 s a frame, 512 x 384: 9,592
pixels flip between land and nothing on one frame at once, at most 1,336
in a frame of the slide's 18 -- 7.2 times fewer, and the test asks for 4 --
and no frame shows nothing where the frames before and after the swap both
show land), the slit, and amendment H's on-time swap
(`an_on_time_swap_shows_nothing_while_it_slides`: below). The measurement
is `flight::tests::print_swap_pop` (ignored, minutes), its arms named by
`CUBARA_POP_MORPH_EYE=stream` or `CUBARA_POP_ARM=aligned|late`
(`flight::PopArm`).

### 9.18 No crack between two faces of one plane (#469)

**What showed.** Single see-through pixels in the coarse meshes, each where
a riser seen almost edge-on meets a step: (704, 716) and (748, 981) on the
high flight, (1134, 967) and four neighbours on the down flight, found in
the quiet bench of 2026-11-30/12-01 (`BENCHMARKS.md` ¹¹¹) and drawn by main
at the same eyes when the selection is settled before a chunk crossing (the
sweep, below). A flight counts one only when a frame lands in the 0.06 ms
between a crossing and its swap; the pixels are drawn far more often than
that, wherever a coarse plane is seen edge-on with nothing behind it.

**The edge that opens** -- pinned on the CPU, not guessed: the game's own
mesh of the node, `mesh.wgsl`'s seal, the projection, corners snapped to
the rasterizer's 1/256-px grid and coverage decided on the snapped edges
(`crates/world/tests/watertight.rs`'s `raster`). It is **not a
T-junction** at either level-3 eye:

- **High** (node (3, 5, 0, 0), t 5.5530-5.5560 s): the pixel centre falls
  through at **(752, 24, 40)**, a vertex of the +z riser plane z = 40 that
  four quads share, `[744, 752] x [20, 24]`, `[752, 760] x [19, 24]`,
  `[744, 752] x [24, 27]` and `[752, 760] x [24, 27]` (2 pixel centres
  over the window's 151 eyes, at (704, 716) itself).
- **Down** (node (3, 0, 0, 0), t 0.893-0.907 s): it falls through along
  **y = 11 on the +x riser plane x = 16**, the whole edge from z 88 to 96
  that `[2, 11] x [88, 96]` and `[11, 12] x [88, 96]` share (15 pixel
  centres over 701 eyes, at (1127-1139, 964-971)).

Each quad's copy of a vertex is its own vertex, and the crack seal
(`face.wgsl`'s `CRACK_SEAL`, block 3.0a) pushes each out of its own quad
along the quad's two axes: at the high eye four copies, four directions;
at the down eye the two rows of the edge pushed down and up. The high
riser is seen 0.37 degrees from edge-on, the down one 0.19: the plane is a
band a few hundredths of a pixel wide on screen, and every push *along*
the plane moves a corner almost only along that band. Across any of its
edges a push shows `sin(angle) * push` -- at the high eye 0.0065 x 0.056
px, about 0.0004 px, a tenth of the snap. The snapped copies land a few
1/256 px apart in no particular order, and a pixel centre falls between
them. With no seal at all, 23 pixel centres fall through in the high
window (the seal's own work, at every junction); no push *along* the plane
-- of any size, in blocks or in pixels -- shows across its edges (#394's
floor, `SEAL_FLOOR_PX`, closes the down eye, whose vertical axis is seen
nearly end-on, and not the high one).

**The rule: one seal direction per plane vertex, and every T-junction it
would leave short of main's overlap split** (`cubara_voxel::watertight`
with `Split::Weakened`, run on every coarse node's mesh in
`cubara_world::mesh`, `Watertight::SplitWeakened`).

1. **One push per plane vertex.** Every copy of a vertex in one plane takes
   the same seal direction (`Vertex::with_corner`): out of the plane's faces
   where they cover it on one side. The copies are one position, bit for
   bit, and the rasterizer closes the edges they share at any angle: it
   snaps both triangles' corners alike and gives each pixel centre on the
   edge to exactly one of them. The plane's outline still moves out of it
   as each quad moved out of itself -- which is what overlaps the faces of
   the **other** planes at an edge: each face's push across the edge runs
   along the other's normal, and when one of them is seen edge-on its
   normal is across the line of sight, so the other face's push shows
   whole.
2. **The T-junctions that costs, split.** The per-quad push put every
   T-junction's point two pushes inside the long edge: the point into the
   long quad, both ends of the edge out of it. One push per vertex keeps
   the point's (only quads beyond the edge have a corner there) but can
   turn an end back: where the plane's other faces cover more around it,
   out of them is into the long quad. With one end back the point is less
   than two pushes inside; with both, none at all -- on the long edge only
   before the snap, **in any view**, not only edge-on. Those are split: the
   long quad becomes a polygon, drawn as the fans of its two triangles with
   the points on their edges -- each piece inside the triangle it came
   from, so whatever the quad interpolated (its shade, its texture, the
   colour morph's parent) it still does, exactly. A point inside a shade
   ramp is not a whole third, so the vertex put there carries the ramp's
   value (`Vertex::with_own_openness`, word 3's bits 21-29, to 1/255;
   `mesh.wgsl` lights it by that, and every quad corner by its AO bits as
   before). A T-junction is judged on the edge as drawn -- between the
   nearest split points or corners either side of it -- and a split changes
   the directions around it, so the pass judges again until none is short
   (each round takes every short one at once: the order is not the
   answer's). And where the plane leaves an axis free -- both sides covered
   alike, so the outline stays where it is either way -- the push goes out
   of a long quad whose T-junction edge ends or is split there: the same
   overlap with a third fewer splits (below). The mesher's quads stay
   readable off the mesh (`Mesh::quads`: their corners first, the points
   after).

**The variants weighed** -- one switch, `cubara_world::mesh::WATERTIGHT`,
set at build time like `TOP_RULE` (features `watertight-seal`,
`watertight-split-l3`, `watertight-split-all`; the default is
`SplitWeakened`), so the lead's bench can fly each:

| | triangles, ground eye | hill eye | high eye (CPU, 151 eyes) | down eye (CPU, 701 eyes) | grazing sweep: holes inside land | leaves open |
|---|---|---|---|---|---|---|
| main (the mesher's quads) | 1,882,208 | 1,076,196 | 2 px | 15 px | 2 | shared vertices and edges, edge-on |
| `Seal`: one push, no split | +0.00% | +0.00% | 0 | **6 px, new** | 27, 18 of them at 1.5-30 degrees | T-junctions short of main's overlap, at any angle |
| **`SplitWeakened`** (the game's) | +1.15% | +1.88% | 0 | 0 | 4, at 0.2-0.7 degrees | T-junctions with main's overlap, edge-on |
| `SplitLevel3`: `Seal` + every level-3 T-junction | +3.05% | +5.33% | 0 | 0 | -- | `Seal`'s, at levels 1 and 2 |
| `SplitAll`: every T-junction | +5.15% | +6.10% | 0 | 0 | 0 | nothing in a still plane |

The triangles are the whole selection at the gate's ground and hill eyes
(squash 2, the default rings; vertices rise by about half as much), as
#482 weighed them -- the rest corner (below) adds 0.33 and 0.55 points to
`SplitWeakened`'s, to +1.48% and +2.43%, and 0.51 and 0.75 to
`SplitAll`'s, to +5.66% and +6.85%; the
CPU eyes are the raster above at #469's windows; the grazing sweep aims
89,280 eyes at T-junctions and shared vertices of 36 seeded nodes of
levels 1-3, from 0.1 to 30 degrees off their plane, at 250 and 700 blocks,
and counts pixel centres the surface covers and no triangle does that have
land on all four sides (the GPU sweep's "inside land"). `Seal` is the one
`SplitWeakened` refines: at the down eye it closes the shared edge and
opens (1135, 941) -- a T-junction on the -z plane z = 96 whose long edge,
x = 24 from y 14 to 20, has both ends pushed back into its quad -- and in
the grazing sweep its holes stand at 1.5 to 30 degrees as well; on the GPU
the down flight's sweep shows 491 of them in 354 of its 700 eyes, across
the frame (below), where main shows 11 and `SplitWeakened` none. Every
T-junction `SplitWeakened` leaves has main's overlap (the test below holds
that over seeded nodes, the census over every node at both gate eyes), and
behaves as main's do: it opens only seen within a degree or so of edge-on
-- the sweep's four holes (main: two), each where `SplitAll`, with no
T-junction left, has none. That is what drawing a quarter to a third of
`SplitAll`'s extra triangles leaves open: `SplitAll` is watertight in every
still plane by construction for +5.15% and +6.10% at the gate's ground and
hill eyes, against +1.15% and +1.88% -- and the hill eye stood 3% over the
gate (`BENCHMARKS.md` ¹¹³).

**In the morph's band, each quad's own push; at rest, the plane's.** The
distance morph moves a riser with its column's top and a top with its
parent's; two faces of one plane that move apart -- the risers of two
neighbouring columns, each with its own top -- cannot share a vertex inside
the morph's band. There the pass leaves them as the mesher made them: where
a moving face touches a vertex, its copies keep their own quads' pushes
(`Vertex::corner`) -- the overlap the morph needs when they part, since a
shared push would part them with nothing between. But a band is only 32
to 64 blocks of its ring in the morph's metric, and short of it the factor
is 0: the copies are one position, and pushed apart along a plane
seen edge-on they let a pixel centre through as the level-3 copies did.
That is #469's third eye -- (748, 981) on the high flight, the vertex
(680, 24, 136) of a level-2 -z riser plane seen 0.65 degrees from edge-on,
at factor 0 (the node's vertices are 218-289 blocks out in the metric;
level 2's band starts at 416), so the morph, `--no-morph` and
`--transition dither` all draw it alike. So every copy also carries a
**rest corner** (`Vertex::with_rest_corner`: word 3's bits 30-31, as its
XOR with the corner, so a vertex given none is sealed by its corner at
every factor), and `mesh.wgsl` seals toward it in a node at rest -- every
vertex of it at factor exactly 0:

- **The plane's one push at rest**, found as above over every face with
  area at rest -- all but the latent risers, which have none -- with the
  T-junctions judged at rest too. A short one on a still quad is split. On
  a quad the morph moves, a split point has to stay on the edge at every
  factor: it does on an edge along a column (one column, one factor) where
  the delta it takes there, between its ends', is a whole number of the
  morph's quarter-block steps, and is split there; anywhere else the
  points that leave it short keep their own push at rest as well -- the
  residual below.
- **Per node, not per vertex.** `node_at_rest` (`morph.wgsl`; its CPU
  twin `cubara_world::morph::node_at_rest`) holds where the node's farthest
  corner from its level's eye, horizontally, is short of the band -- the
  metric's vertical part is the node's slab's, one for the whole node. A
  node the band starts inside is sealed by its own pushes everywhere, as
  main seals it. Switched per vertex, a corner short of the band turned in
  toward its face's middle while the face's far corners, past it, had
  sunk; the top beside it, still at the old height, no longer covered the
  strip the turn gave up, and on the gate's low flight a pixel showed sky
  for one frame -- #469's **low eye**: (176, 731) at t 10.64 s, a level-1
  top face at (454, 23, -12) 232 blocks out, level 1's band starting at
  224 (FLICKER 1, one pixel for one frame, in two of five low flights
  flown with the switch per vertex; none in the two flown on main).
- **A step, not a blend.** Part-way between the two directions a
  T-junction keeps only part of its overlap -- at small factors less than
  the snap, short in any view, not only edge-on.
- **A copy turned at rest carries its node's level**: the pass gives it
  the node's morph level, which the copies the morph moves carry, and
  `mesh.wgsl` reads the node's level off it -- `node_origins.w`, which once
  held a node's scale, is 1 at every level.

The parent faces the colour morph reads (`ParentFaces`) are the mesher's
quads; the watertight mesh drawn of them is the same surface, shaded the
same.

**What it does not close.**

- **T-junctions that keep main's overlap**, seen within a degree or so of
  edge-on, as on main: 38,759 of level 3's 57,377 at the ground eye are
  left so, and the grazing sweep shows them (above); no flight or GPU
  sweep has. `SplitAll` closes them by construction, for four points more
  of the triangles -- one feature away for the bench.
- **Levels 1 and 2 in every node the morph's band reaches**: a node any
  part of which is past its band's start keeps each quad's own push, as
  main draws it -- in the band, past its end (factor 1: the ring reaches
  beyond the band, most of all in its corners), and at factor 0 too, in
  the part short of the band -- and a plane seen edge-on there can show
  what the third eye showed at rest. That is most of the copies the pass
  turns. At the gate's eyes (squash 2, the default rings):

  | eye, level | copies turned | in a node at rest: sealed at rest | at factor 0 (what a per-vertex switch reached) | between 0 and 1 | at factor 1 |
  |---|---|---|---|---|---|
  | ground, 1 | 81,665 | 13,018 (15.9%; 240 of the 1,641 nodes drawn) | 22,031 (27.0%) | 17,564 (21.5%) | 42,070 (51.5%) |
  | ground, 2 | 155,145 | 27,937 (18.0%; 56 of the 322 drawn) | 47,361 (30.5%) | 42,527 (27.4%) | 65,257 (42.1%) |
  | hill, 2 | 206,983 | 78,640 (38.0%; 117 of the 467 drawn) | 97,957 (47.3%) | 41,821 (20.2%) | 67,205 (32.5%) |

  The transition #492 weighs decides how much of that there is:
  `--transition dither` draws no morph, so every coarse node is at rest
  and every copy turned is sealed at rest.
- **At rest, the points no one direction keeps whole** -- a T-junction on
  the edge of a face the morph moves that its rest direction would leave
  short and no split can stay on: 12 and 23 at levels 1 and 2 at the
  gate's ground eye and 34 at level 2 at the hill eye, against 81,665,
  155,145 and 206,983 copies turned. Drawn as main draws them; the test
  below holds them under one in a hundred turned copies and prints the
  count.
- **The seam between two nodes**: two meshes, made apart, meet there with
  the seal's per-node push as before.
- **Level 0**, drawn as the mesher makes it. Making it watertight is the
  same call; with every T-junction split it would cost 5.05% more triangles
  at the ground eye.

**What it costs**, triangles of the whole selection at the gate's ground
eye, per level, with the rest corner (vertices rise by half as much:
+0.74% in all for `SplitWeakened`, +2.83% for `SplitAll`; at the hill eye
+2.43% / +1.22% and +6.85% / +3.42%):

| level | main | `SplitWeakened` | `SplitAll` |
|---|---|---|---|
| 0 | 591,928 | the same | the same |
| 1 | 385,136 | 388,308 (+0.82%) | 422,358 (+9.66%) |
| 2 | 407,902 | 413,882 (+1.47%) | 419,826 (+2.92%) |
| 3 | 497,242 | 515,860 (+3.74%) | 554,619 (+11.54%) |
| all | 1,882,208 | 1,909,978 (+1.48%) | 1,988,731 (+5.66%) |

The rest view's splits are 6,164 of `SplitWeakened`'s at the ground eye
(1,294 at level 1, 4,870 at level 2: before it, 387,014 and 409,012) and
5,961 at the hill eye (1,096,403 before it); `SplitAll`'s 9,527 at the
ground eye. Level 3, which does not morph, is drawn as before.

Every point put on an edge is one vertex and one triangle more -- the
least a triangulation of that polygon can have -- and level 3's risers,
cut into rows by material and shade that the next column does not share,
hold most of them. Of the 28,038 level-3 T-junctions `Seal` leaves short
at the ground eye, `SplitWeakened` splits 18,618; the free axis gives the
rest main's overlap back.

**What holds it.** `crates/world/tests/watertight.rs`:
`a_coarse_node_shares_every_edge_in_a_plane_whole` (seeded nodes at levels
1 to 3, meshed as the game meshes them, the morph baked in, and the game's
mesh checked to be its faces drawn by `WATERTIGHT`: no shared edge whose
copies differ -- position, seal corner and morph -- and no T-junction short
of main's overlap, wherever nothing the morph moves touches it, and at rest
in every face with area by its rest corners; a copy turned at rest
carrying its node's level; drawn by `SplitAll`, no T-junction at all where
nothing moves; both residuals counted and printed, the one at rest held
under one in a hundred turned copies),
`the_check_sees_a_t_junction_short_ones_and_split_copies`, and the CPU
raster at #469's eyes: `the_high_eyes_riser_shows_no_sky_through_it`
(2 pixel centres on the mesher's mesh, none drawn as the game draws it),
`the_down_eyes_riser_shows_no_sky_through_it` (15 on the mesher's mesh, 6
with `Seal`, none drawn as the game draws it) and
`the_third_eyes_riser_shows_no_sky_through_it_at_rest` (level 2 at factor
0: 1 pixel centre with each copy sealed by its own corner, none by its rest
corner) and `the_low_eyes_top_shows_no_sky_through_it_where_the_band_starts`
(a level-1 node the band starts inside: 35 eyes put a pixel centre through
with the rest corner switched per vertex, none per node);
`morph::tests::a_node_is_at_rest_exactly_where_every_vertex_of_it_is`
holds the node's answer to its vertices'. In `cubara-voxel`, `watertight::tests` hold the split, the push
rule and its free axis, which T-junctions `Weakened` leaves and which it
splits, the shade on a ramp, the pieces' cover and winding, the moving
faces' own pushes and their one direction at rest, which T-junctions on a
moving face's edge are split at rest and which keep their own pushes, and
the quads still read off;
`mesh::tests::a_vertex_keeps_its_own_openness_beside_its_parent` and
`a_vertex_keeps_its_rest_corner_beside_the_rest_of_word_3` the bits; in
`cubara-render`, `mesh_wgsl_reads_a_vertexs_own_openness_where_the_cpu_packs_it`
and `mesh_wgsl_seals_toward_the_rest_corner_only_in_a_node_at_rest` the
shader's shifts against the packing, and `tests/morph_parity.rs` the
shader's `node_at_rest` against its twin, on the GPU. On the GPU too, the
sweep of #469's four eyes (the selection settled before each crossing, drawn from the flight's
eyes every 0.02 ms; a hole is a pixel the frame of the selection before the
crossing shows as nothing where the finished frame shows land on it and on
its four sides, counted over the whole frame):

| eye | eyes | main | `Seal` | `SplitWeakened`, no rest corner (#482) | `SplitAll` | `SplitWeakened` with the rest corner (the game's) |
|---|---|---|---|---|---|---|
| high, t 5.5530-5.5560 s | 150 | 4 eyes, 4 px, all (704, 716) | -- | 0 | 0 | 0 |
| down, t 0.893-0.907 s | 700 | 11 eyes, 11 px, all within 60 px of (1134, 967) | **354 eyes, 491 px across the frame** | 0 | 0 | 0 |
| high, t 18.975-18.985 s | 525 | 2 eyes, 2 px, near (748, 981) | -- | 3 eyes, 3 px: (748, 981) twice, (725, 1014) | -- | **0**; 0 with `--no-morph`, 0 with `--transition dither` |
| low, t 10.630-10.650 s, the selection of 10.40 s | 41 | -- | -- | 0 | -- | **0**; switched per vertex, 1 eye, 1 px: (176, 731) at 10.6400 |

The third eye's row is the rest corner's: the same build with `mesh.wgsl`'s
select taken out (each copy sealed by its own corner at factor 0, the
pass's splits kept) shows its three pixels again, at the same eyes.

`Seal` at the down eye is the by-construction weakness made visible: the
T-junctions whose long edges have both ends pushed back open all over the
frame, not at the CPU model's (1135, 941) alone -- the model's f64 is not
the GPU's f32 bit for bit, and which side of a zero-overlap edge a pixel
centre lands on is exactly that rounding.

### 9.19 What the level of detail moves on screen, measured (#492)

**What the owner saw** (play test, 2026-12-05), flying toward terrain:
"blokken langzaam wisselen tussen deze niveaus ... verschuivende en
springende blokken valt gewoon heel erg op". With the distance morph (§9.6)
the blocks *shift*; with `--no-morph` they *jump*; `--swap-fade-ms 0`
changed nothing, so it is not §9.17's slide. Nothing in `--bench flight`
saw either: `HOLES`, `POPS`, `STALE` and `FLICKER` are all about land that
is missing, and this land is all there -- somewhere else than a frame ago.
This section is the measure of that, and the flag that moves the rings
under it. **It decides nothing**: which transition the game gets is the
owner's (#492); what follows makes the candidates comparable without him
looking.

**The measure** (`crates/app/src/lod_motion.rs`; `--bench flight
--lod-motion [only|frozen]`, the line `LOD MOTION`).

- **Each frame is drawn twice from the same camera**: once with the level
  of detail the frame before had, once with its own. What differs is what
  the level of detail did in that frame. The camera's motion is in neither
  drawing's difference -- by construction, not by subtracting an estimate
  of it.
  - *The frame before's level of detail*: the nodes that frame drew (the
    renderer applies no upload, drop or slide while held,
    `Renderer::hold_streaming`), their morph measured from that frame's
    eye (`Renderer::set_morph_eyes`).
  - Rejected: comparing each frame against a level-0 drawing of the same
    camera. Level 0 out to the voxels' reach is 16 times the arena, and
    the difference from it is the *error* of a level, which is there
    while nothing moves; the motion would still have to be taken between
    two frames with different cameras.
- **Read from the depth buffer** (`Renderer::read_depth`), not the colours:
  two depths on one ray are a distance in blocks. Per pixel whose depth
  changed, the displacement is the smaller of the **height between the two
  surface points** on its ray (exact for a top face that rose or sank, and
  for a wall that moved along the ray) and the **drop** -- how far the
  nearer point falls before it meets the other drawing's surface, which is
  what a ridge that got lower moved by, however far behind it the ground
  it uncovered lies. On a top face the drop is exact, on a wall the step
  before the one that met it: a lower bound wherever the two disagree. In
  pixels it is that many blocks at the nearer depth.
- **A jump** is a pixel that moved 4 blocks a second or more in one frame
  (`JUMP_BLOCKS_PER_SECOND`; 0.067 blocks at 60 frames): a swap, or its
  slide at 8 blocks a second. **A shift** is less: the morph. The line
  gives, for each: pixel-frames a second, the pixels moved per frame
  (p50/p99/max), and their sum a second (*travel*) -- and both by depth.
- **Every frame is streamed until nothing is left to load.** The swaps
  land where the selection asks for them, as on a machine that is never
  late, and the run reads the same on a busy machine as on an idle one
  (twice: identical). What lateness adds is `SWAP LAG`'s.
- **Not in it**: colour (a swap that only recolours reads zero -- `POPS`
  has those); a displacement along the ray itself; what the renderer
  selects from the camera alone (the far trees' reach, the seal pushes).
  And pixels are judged one by one, so a dithered cross-fade reads as each
  pixel jumping once on the frame its mask flips: a hard cut's jump sizes,
  spread over the fade. For that candidate the *travel* is the same and
  the question is one this measure does not answer.

**`--ring-schedule 0:10,1:18,2:32,3:64`** (`crates/app/src/ring_schedule.rs`)
sets the rings for the window, `--bench N`, `--bench gate` and the flights.
A diagnostic: the game's schedule is `DEFAULT_RING_SCHEDULE` and without
the flag nothing changes. It is a `Rings` value handed to each streamer,
which derives the selection, the far terrain's hole, the morph's bands and
the arena from its own copy (Rule 2). Refused, not defaulted: text that
does not parse, levels other than 0 to 3, a ring less than two of its
level's node widths past the one inside it (neighbours would differ by two
levels), a last ring that is not the game's reach, a ring with no room for
its morph band.

**What it reads** (Windows laptop, RTX 4060, 1920x1080, 20 s at 60 frames;
the machine was not quiet, which the motion columns do not see -- every run
repeated gives the same line -- and the cost columns do: indicative, both
runs given). Levels 1 and 2 keep the game's widths (8 and 14 chunks), the
reach stays 64. *Low* is the owner's flight, `--eye 8,120,8 --look
1,-0.15,0.3`; *peak* is `--toward-peak`. Travel is in thousands of pixels a
second, summed over the pixels that moved.

| `--ring-schedule` | flight | morph: shift travel | morph: px/frame p50 / p99 | morph: jump travel | `--no-morph`: jump travel | `--no-morph`: jumps of a pixel or more /s |
|---|---|---|---|---|---|---|
| `0:10,1:18,2:32,3:64` (the game's) | low | 108.2 | 0.046 / 0.120 | 24.7 | 57.9 | 7,469 |
| `0:12,1:20,2:34,3:64` | low | 91.4 | 0.039 / 0.092 | 17.7 | 35.1 | 4,386 |
| `0:16,1:24,2:38,3:64` | low | 60.8 | 0.018 / 0.055 | 9.3 | 12.7 | 1,704 |
| `0:20,1:28,2:42,3:64` | low | 24.7 | 0.013 / 0.042 | 5.7 | 7.3 | 1,031 |
| the game's | peak | 34.5 | 0.015 / 0.071 | 8.5 | 46.6 | 10,811 |
| `0:12,...` | peak | 33.1 | 0.013 / 0.071 | 10.4 | 51.5 | 10,672 |
| `0:16,...` | peak | 35.8 | 0.013 / 0.055 | 16.0 | 47.6 | 8,394 |
| `0:20,...` | peak | 32.6 | 0.012 / 0.046 | 11.7 | 30.8 | 4,752 |

- **The level of detail frozen, the camera flying** (`--lod-motion frozen`,
  both flights, 300 frames): 0 pixels moved on every frame.
- **The morph trades jumps for shifts, and more of them**: the game's low
  flight shifts 2.0 million pixel-frames a second, each by a twentieth of
  a pixel; `--no-morph` shifts 49 thousand and jumps 66 thousand, on 536
  of the 1,200 frames. `--swap-fade-ms 0` on top of `--no-morph` puts the
  same swaps on 39 frames (p50 1.5 px); with the morph on it changes the
  shifts by under 1% -- the slide is not what the owner saw, as he found.
- **Level 0's radius is the lever near the ground, and not on a mountain
  ahead.** On the low flight 16 chunks takes 44% off the morph's travel and
  78% off the hard cut's, 20 chunks 77% and 87%. Toward the peak the land
  that moves is 200 to 800 blocks away -- in levels 1 to 3 -- and the
  morph's travel does not change at any of the four.
- About 2,700 (low) and 2,300 (peak) pixel-frames a second of jumps lie
  768 blocks out and further at every schedule, morph or none: not the
  rings'. Unexplained here; it is the floor of the jump columns.

**What each schedule costs** (same machine; `--bench gate` at High, and the
plain `--bench flight` on both flights; run 1 / run 2):

| `--ring-schedule` | gate ground: triangles | gate ground: FPS, CPU/frame ms | gate hill: FPS, CPU/frame ms | flight low: work p99 / p99.9 ms | flight peak: work p99 / p99.9 ms | most nodes resident, low; peak |
|---|---|---|---|---|---|---|
| the game's | 1.53 M | 273¹, 3.622¹ / 2,724, 0.348 | 3,078, 0.299 / 2,952, 0.312 | 23.8 / 43.4, 19.2 / 21.6 | 27.2 / 41.3, 13.1 / 24.6 | 16.2 k, 13.7 k; 19.8 k, 16.0 k |
| `0:12,...` | 1.75 M | 1,318¹, 0.750¹ / 2,905, 0.324 | 2,667, 0.368 / 2,330, 0.409 | 26.8 / 46.9, 22.7 / 31.5 | 20.3 / 29.9, 15.2 / 27.4 | 20.9 k, 18.8 k; 22.4 k, 21.9 k |
| `0:16,...` | 2.18 M | 2,354, 0.409 / 2,324, 0.402 | 2,708, 0.348 / 2,125, 0.467 | 26.4 / 30.6, 21.3 / 31.7 | 24.7 / 38.4, 18.5 / 29.7 | 34.7 k, 33.8 k; 42.4 k, 40.3 k |
| `0:20,...` | 2.77 M | 2,362, 0.386 / 2,372, 0.401 | 2,068, 0.450 / 2,479, 0.319 | 36.9 / 56.0, 30.0 / 37.3 | 35.6 / 52.6, 34.4 / 40.8 | 51.6 k, 48.3 k; 75.8 k, 75.2 k |

¹ Something else had the machine (CPU/frame p99 28 ms and 5 ms); the gate
fell to Medium on the first and met there. Not the schedule's: run 2.

The gate is met at High by every schedule. What grows is what is resident
and streamed: 2.1 to 2.5 times the nodes at 16 chunks, 3.2 to 4.7 times at
20, where the flight's work p99 leaves the others' range and the flight
toward the peak is loading on over half its frames (mean 1.5 to 2.1% of the
screen, against 0.1 to 0.4%).

### 9.20 A swap that dissolves: the A/B against the morph and the slide (#492)

*Since 2026-12-24 the dissolve is the game's, and three things below are no
longer so: there is no backstop, the skyline and the trees dissolve with the
rest, and the default is `--transition dither`. §9.33 has how it is now.*

**Why.** The owner's play test of 2026-12-05, with the morph (§9.6), the
slide (§9.17) and `--no-morph` in front of him: *"ik denk dat iets van
overgang goed is, maar verschuivende en springende blokken valt gewoon
heel erg op"* -- and, of a cross-fade: *"Denk dat het beter is als er een
soort detaillaag over blokken voor komt, dan dat er blokken verdwijnen."*
So a third way to show a change of detail, for him to hold beside the
other two: **`--transition dither`**. The default, `--transition morph`,
is the game as it was; nothing below is drawn, built or written unless
the flag is given (no golden changed, `mesh.wgsl` is byte for byte what it
was).

**What it does** (`crates/render/src/dissolve.rs`, `dissolve.wgsl`).

- **Every level at its own heights.** No distance morph (the renderer is
  not handed the bands) and no slide (no node is ever lowered): a block of
  a level is drawn where that level has it, always.
- **A swap is two levels drawn at once, for a time.** The streaming's
  contract is the slide's, unchanged: a mesh that replaces drawn nodes says
  so (`MeshedNode::rise`), and a node's Remove is pushed once all that
  replaces it is handed over, with a `sink` when something does
  (`streaming::rises_of`, `sink_of`). Dissolving, the renderer reads both
  as yes or no. An incoming node comes in over the fade; an outgoing node
  is **held and drawn until its fade is over** (`Fades::leave`), then let
  go. 400 ms (`DITHER_FADE`), in time handed in by the caller as for the
  slide (`Renderer::advance_fades`); `--swap-fade-ms N` sets another.
- **Which of the two a pixel shows is an ordered-dither mask.** A node has
  a cover `[shown, hidden]`; a pixel has a threshold, an 8 x 8 Bayer matrix
  on the framebuffer's pixels (64 levels: at 400 ms and 60 frames a
  second, two or three levels a frame); the node is *picked* where
  `hidden <= threshold < shown`. An incoming node raises `shown`, an
  outgoing one `hidden`. One threshold and two comparisons: a swap whose
  two sides began on one frame -- the streaming's one push -- picks every
  pixel exactly once
  (`a_node_coming_in_and_the_one_going_out_pick_every_pixel_exactly_once`;
  on the GPU, pixel for pixel, `the_gpu_picks_the_pixels_the_cpu_twin_picks`).
  Bayer rather than interleaved gradient noise: integer arithmetic that is
  the same on every backend and on the CPU, so the mask has a CPU twin a
  test can hold the GPU to.
- **One render path.** The arena lists the nodes whose cover is not full
  after the others in the same indirect buffer (`ChunkArena::prepare`); the
  scene draws them in the same pass through a second pipeline
  (`SceneRenderer::encode_scene`), `mesh.wgsl`'s own vertex and fragment
  code with a wrapper round each (`haze::dissolve_wgsl` makes the source
  from `mesh.wgsl`'s text, and refuses to if a line it edits is no longer
  there exactly once). The covers are a storage buffer by node slot,
  written only for the slots that changed, in one `write_buffer` a frame.
  On a frame in which nothing dissolves: no pipeline bind, no draw, no
  write -- the list is empty. The pipelines are built only when the flag
  is given, and again with the mesh pipeline on a resize or a change of
  lighting.

**Land over a hole: a node that is not picked at a pixel is still there,
behind everything.** This is the decision, and it is the owner's two
sentences made literal. A dissolving node is drawn twice: by
`dissolve.wgsl` at its own depth where the pixel picks it (and discarded
where it does not), and once more, whole, by `mesh.wgsl` itself through a
viewport whose depth range ends at 2^-20 -- the **backstop**
(`PUSH_BACK`; depth is reversed, so that is behind all land the frame
draws out to 100 km and in front of the cleared sky; a power of two, so
the pushed fragments keep their order among themselves; the pipeline's two
depth constants are scaled with it, `backstop_constants`, so its fog is
the fog of where the land is). The backstop is drawn after the far
terrain, when nearly every pixel already holds land in front of it and
its fragments are dropped before they are shaded. One draw that wrote the
pushed depth itself (`frag_depth`) was built first and measured: with no
early depth test every layer of every dissolving node was shaded, and the
low flight drew 925 frames in its 20 s where the two draws draw 1,000 to
1,150, with single frames at 15 a second. What follows, per pixel:

| the old level has | the new level has | behind them | the pixel shows |
|---|---|---|---|
| land | land | anything | the picked one of the two: **the dissolve** |
| land | nothing | other land | the old level, dissolving to the land behind |
| nothing | land | other land | the land behind, dissolving to the new level |
| land | nothing | sky | the old level for the whole fade, then sky |
| nothing | land | sky | the new level from the first frame |

So **no pixel shows the sky where either level has land, on any frame**
-- and that holds whatever the two covers are. It does not depend on the
two fades being in step, on a mesh landing in time, on the arena having
room, or on the streamer not changing its mind: a pixel neither node picks
shows the nearer of the two from the backstop. That is the property the
owner's rule of 2026-11-29 asks for ("als een traag proces doorschijnende
pixels oplevert, is dat niet goed"): nothing here can open a hole by being
slow. The alternative -- complementary masks that discard, and nothing
behind them -- is exactly as good while the two fades are in step and
shows the sky through land the moment they are not; `fade::property`'s
random flights, in which the streamer splits and merges again mid-swap,
leave up to 272 of 512 (column, threshold) pairs picked by no node in a
frame
(`dissolving_every_column_has_a_node_drawn_over_it_until_its_replacement_is_in`).

**What that costs, said plainly: a skyline against the open sky still
changes on one frame.** Where the new level stands higher than the old
against the sky it appears on the swap's first frame; where the old stood
higher it stays for the fade and leaves on its last. The GPU test measures
it: of 34,233 pixels a swap changes, at most 4,971 change on one frame
(the new level's own skyline, all of it), where the swap at once changes
all 34,233 on one. Against other land -- nearly every edge seen from
above, and every edge in front of the far terrain, which is drawn at its
own depth -- the edge dissolves like the rest. Letting a skyline dissolve
too means showing sky, for part of a fade, where a level has land; whether
that is worth it is the owner's to say with this in front of him, and it
is the backstop's draw in `scene.rs` and nothing else.

**Trees.** A node's tree instances go in when it is all the way in and
out when it leaves the arena. What it replaces leaves no earlier than it
is in, so the same oak is drawn by one of the two, or by both in the same
place, throughout (`a_dissolving_swap_shows_each_pixel_through_exactly_one_of_its_two_nodes`).
The trees themselves do not dissolve.

**Overlaps** (`Dissolve::step`). `shown` only rises; `hidden` rises while
the node is asked to leave and falls back at the same rate when it is
wanted again, so no cover ever steps by more than the frame's share of the
fade (`an_overlap_never_jumps`, and over 300 random flights of the real
queue). An edit stands at once; a Remove with nothing replacing it, or on
a full arena, applies at once -- and a full arena shows every node still
coming in everywhere on that frame (`Fades::stand_all`), as it stands a
rising node at its place. A fade made shorter while a swap dissolves has
the next step say every cover again: a node the new length puts all the
way in was otherwise forgotten with the old length's cover still in the
renderer's buffer, and drawn by the backstop alone from then on
(`a_fade_made_shorter_mid_swap_still_says_the_incoming_node_is_in`; found
by a GPU assertion that passed with the backstop's fog broken).

**What is not changed, and so is as with `--no-morph`.**

- *Where two levels meet at rest.* Without the morph a ring edge is a
  seam between two levels at their own heights, as it was before §9.6.
  The dissolve is about the moment of a swap, not the seam.
- *The old detail's skyline while a swap is late* (§9.13, #484): a coarse
  node standing in for finer ones that have not landed is lower than their
  peaks. The dissolve neither opens nor closes that; #484's cover pass is
  built on the morph's factor and would need its own lateness here.
- *The far terrain's hand-overs* (the strip, the stand-in) do not dissolve.

**Measured** (RTX 4060 laptop, Vulkan, 1920 x 1080, release; **indicative
only** -- other work was building and running on the machine throughout,
and two of the eight flights below drew a third to a half of the frames
of their twins for that reason alone: the morph's own second low flight
drew 397 frames where its first drew 1,139. No `BENCHMARKS.md` row.)
`--bench flight --eye 8,120,8 --look 1,-0.15,0.3 --seconds 20` (low) and
`--bench flight --toward-peak --seconds 30` (peak), each with and without
`--transition dither`, two rounds; the round with the more frames of each:

| | low, morph | low, dither | peak, morph | peak, dither |
|---|---|---|---|---|
| frames drawn | 1,139 | 1,008 | 1,653 | 1,666 |
| HOLES (frames) | 0 | 0 | 0 | 0 |
| FLICKER (frames) | 0 | 0 | 0 | 0 |
| STALE (kept frames) | 0 | 0 | 0 | 0 |
| POPS: swaps | 353 | 341 | 459 | 458 |
| POPS: pixels p50 / p99 / max | 1,322 / 40,586 / 45,473 | 904 / 46,512 / 74,260 | 365 / 23,105 / 71,240 | 61 / 23,847 / 30,274 |
| POPS: silhouette px p50 / p99 / max | 0 / 0 / 6 | 0 / 0 / 7 | 0 / 0 / 0 | 0 / 0 / 0 |
| loading, mean / worst | 0.04% / 0.35% | 0.43% / 1.53% | 0.04% / 0.43% | 0.45% / 2.40% |
| work p99 / p99.9 / max, ms | 4.1 / 10.4 / 13.8 | 6.6 / 16.8 / 33.9 | 6.6 / 19.0 / 20.6 | 5.5 / 22.3 / 50.5 |
| swap lag p50 / p99, ms | 123 / 351 | 139 / 357 | 145 / 363 | 144 / 360 |
| nodes resident, mean / max | 1,553 / 1,817 | 1,578 / 1,828 | 1,404 / 1,907 | 1,407 / 1,907 |
| nodes drawn, mean / max | 371 / 491 | 373 / 501 | 272 / 421 | 273 / 417 |
| frames with a fade under way | 797 | 911 | 1,180 | 1,426 |
| fading nodes, mean / max | 70.9 / 188 | 110.9 / 266 | 43.5 / 132 | 77.6 / 215 |
| dissolving nodes drawn, mean / max | -- | 69.7 / 190 | -- | 25.5 / 69 |
| work with a fade / without, ms | 1.15 / 0.80 | 1.24 / 0.94 | 1.10 / 0.95 | 1.04 / 1.19 |

The other round, on a busier machine: low 397 (morph) and 531 (dither)
frames, peak 1,477 and 1,360; HOLES, FLICKER and STALE 0 in all eight.

Read with care:

- **HOLES, FLICKER, STALE: 0 either way**, in every flight flown.
- **Nodes resident and drawn are the same.** The dissolve holds no node
  the slide does not hold; it holds it for 400 ms where the slide holds
  it for 250, which is the whole of the difference in fading nodes.
- **The doubled draw.** A dissolving node in view is drawn twice: once
  where it is picked, once behind everything.
  On the CPU that is two more indirect draws of the same list and one
  buffer write: 0.09 ms a frame with a fade under way on the low flight
  (1.24 against 1.15) and nothing measurable on the peak flight -- both
  inside what this machine's noise was. On the GPU the low flight drew 11%
  fewer frames in the pair above (1,008 against 1,139) and the peak flight
  the same number (1,666 against 1,653); with the machine as it was, that
  says the cost is somewhere between nothing and a tenth, and no more. A
  quiet run is what settles it.
- **POPS and `loading` do not mean here what they mean for the morph.**
  POPS counts the pixels that change, inside the boxes of the nodes that
  leave the arena, on the frame they leave. Dissolving, that is the last
  frame of a fade, on which a node shown nowhere is let go: what is left
  to count is the camera's own movement, the other swaps still under way
  in those boxes, and an old level's skyline leaving against the open sky.
  The change itself is on the 24 frames before, which POPS does not look
  at -- so the lower medians (904 against 1,322, 61 against 365) say less
  than they seem to, and the maxima are single frames. `loading` counts pixels that differ from the finished frame,
  and a pixel showing the old level through the mask differs from it for
  the length of the fade: 0.4% of the screen, on average, is in a dissolve.
  Neither is the measure of what the owner asked about -- blocks that move
  and jump. The motion metric built for #492 is; this PR does not have it.

**Pinned by**: `dissolve::tests` (the matrix; the masks complementary at
every fade value; the fade in time whatever the frames; no jump in an
overlap; the pushed depth behind all land and in front of the sky; the
backstop's constants; the shader's lines against the CPU's); `fade::tests`
(the hold until all the way out; a swap in step picks each pixel once; an
edit, no sink, no room; a full arena; a node handed over again; a fade
made shorter mid-swap) and `fade::property` (the random flights; a swap left to finish picks every
pixel on every frame);
`haze::tests::the_dissolve_shader_is_mesh_wgsl_with_its_five_edits`; four
GPU tests (`crates/render/tests/swap_dissolve.rs`: no sky where either
level has land, on any frame; the GPU's mask against the CPU's, in fog
set after the pipelines were built; a node picked nowhere shows against
the sky only, fogged as where it stands; the outline of a block on
dissolving land is in front of it); and in `cubara`, the
flag (`the_swaps_dissolve_unless_the_morph_is_asked_for`) and the
`TRANSITION` line's numbers
(`a_fades_cost_is_read_off_the_frames_that_had_one`). **Not pinned by a
test that runs by default**: the two lines that hand the flag to the
renderer (`flight.rs`, `main.rs`: every flight test is an ignored,
minutes-long one). The flights above are what shows them.

### 9.21 The fog ends where the drawn land ends (#491)

**What the owner saw** (2026-12-05, main `518cfbd`, a fresh world): the
voxels' box ending in a straight line against the sky about a kilometre out,
until the far terrain had loaded. F3 read `Fog 157248-262080`: the edge fog
was set for the far terrain's reach on every frame, drawn or not, so while
none of it was drawn nothing faded the box's cut face.

**The rule** (`crate::streaming::drawn_reach`, beside the far terrain's hole,
the same question asked of the voxels): the fog's radius is how far out the
frame draws land -- the voxels' edge, or as far as the far terrain is drawn
without a gap, whichever is farther. At rest, with all of the far terrain
drawn, that is its reach: the number every frame was handed before, so a
loaded world is fogged exactly as it was.

**"Drawn" is the distance to the nearest gap, not a yes or a no**
(`far_streaming::drawn_to`): the nearest patch the selection wants that
nothing drawn covers -- not itself, no coarser patch over it, no finer ones
under it (#262's two cases, `draw_set`). A cold start's patches arrive, so
the fog moves out with them; and a patch missing at the horizon while the eye
flies pulls the fog in by the last few kilometres of 262, not back to the
voxels. A yes-or-no would have pulsed the whole sky on one late patch.

**The fog moves, it does not switch** (`streaming::FogFade`): a critically
damped spring on the radius's logarithm, `FOG_FOLLOW_PER_S` = 4 -- nine
tenths of the way in a second, at rest in under three. On the logarithm
because the radius has a kilometre to 262 km to cross and a straight line
would leave the voxels in its first hundredth. It is a value stepped by the
time handed in, by the spring's exact solution over that time, so the fog is
where it is whatever frames the time was cut into (Rules 1 and 2: no clock,
no state but the value, which `NodeStreaming` holds beside the far hole and
drops with the world). A frame longer than 100 ms counts as 100: the far
terrain arriving is when a hitch happens. A target that moves bends the
path; it does not start it again. `NodeStreaming::settled` waits for it, so
a finished frame is never one with the fog on its way.

**Why the renderer takes two radii** (`cubara_render::FogReach`).
`mesh.wgsl` has its fog as pipeline constants (the occupancy cliff,
`BENCHMARKS.md`'s package-4 footnote), and a pipeline is built in the
background: a radius that moved every frame would ask for one every frame
and none would land. So the pipeline is built for the radius the fog *rests*
at -- on its way, for the far reach, one pipeline for every frame of every
fade -- and the radius it is at *now* goes into the frame's uniform, which
the far terrain, the trees and the figures read anyway. While the two
differ the uniform's fog is flagged (`fog.w`) and `mesh.wgsl`'s **vertex**
stage carries it with the haze; the fragment stage takes the thicker of that
and its own, and still reads no uniform. Unflagged -- every frame at rest --
the vertex stage adds exactly 0.0. It is flagged too while the pipeline for
the radius the fog has arrived at is still being built
(`FogReach::vertex_range`, `SceneRenderer::lighting_landed`): a fog that has
come in to the voxels' edge would otherwise be gone for the frames the
window draws with the last pipeline. A fog evaluated at a quad's corners is
off by what a smoothstep bends over one quad: under 0.2% of a frame's pixels
past a 12-level tolerance on 16-block quads
(`crates/render/tests/moving_fog.rs`).

**What it costs**: per frame, one spring step; per far selection, one pass
over the wanted patches (and their ancestors only while some are missing);
per vertex, one `select` -- and a `smoothstep` on the frames a fade lasts.
Not benchmarked in the PR that added it (the lead's measurement).

**What is not decided here.** After a jump the fog comes *in* over the same
seconds, during which the new box's edge can stand against the sky; whether
a jump should place the fog at once, as it places the far hole
(`next_far_hole`: "a loading moment, not a flight"), is the owner's. So is
how dense the near fog may look, and the rate. With the far terrain off
(`FarQuality::Off`) the fog now rests at the voxels' edge for good, as it
did before the far terrain existed.

**How long the edge fog stands at the voxels** is `--bench walk`'s first
line, `COLD START:` -- a fresh world loaded through the game's own loop:
from the first frame until the far terrain is drawn to the horizon, and
until everything has loaded and the fog is at rest.

### 9.22 After a jump: the far hole opens behind the voxels ([#465](../../issues/465), [#466](../../issues/466))

**What the owner saw (2026-11-22).** Back from far away with F4, a farther
layer of terrain was there before a nearer one. A jump (F4 out of
Spectator, `/tp`, a new world) keeps none of the voxels' old box, and
`next_far_hole` then handed the whole new box to the voxels at once. The
far terrain was complete outside it within half a second; the voxels
filled it from the camera outward over seconds: the horizon round an empty
box. `--bench reload` (`crates/app/src/reload.rs`) measures it: a frame is
*outside-in* when a nearer band is over 2% hole while a farther one is at
least half drawn.

A shorter jump, of 1 to 1.5 km, showed the other half (#466). The boxes
overlap, so the hand-over is a strip's (§9.11) and the voxel bands never
hole; but about 6% of the far band showed nothing for 4 to 8 s on the
Windows laptop, and for about a second and a half on the M3 (below). That is the old box's
ground past the new one: its nodes left the render distance and were let
go with the first answer, and the far terrain had nothing generated there
-- it had been the old box's hole -- and asked for it after every finer
patch nearer the eye.

**Four rules.**

1. *The far hole opens behind the voxels' frontier*
   (`streaming::opening_far_hole`, the one place it is decided). While the
   box opens from nothing, the far terrain is selected and holed at the part
   of the box the voxels have *completed*, and draws the rest of it at its
   own selection, finer the nearer the eye. §9.11's stand-in is for a strip
   and does not apply (`far_streaming::standin_possible`: on each ground
   axis the drawn part must still reach one side of the box).
   - *The frontier* (`frontier_box`, `frontier_gap`) is the box round the
     camera's node that reaches no node the voxels still owe: neither a node
     the search saw and could not see through (`SearchDone::ground_known`,
     worked out on the search thread) nor one it sees that is not drawn yet.
     A search never turns back on an axis (§9.13), so what lies behind such
     a node is outside the box as well. Nodes over or under every height the
     ground can have (`far::ground_range`) do not count: the far terrain
     draws ground only. The box is half as high as it is wide, as the rings
     are squashed, and moves in steps of `FRONTIER_STEP` chunks.
   - *It never falls back* except with the box itself, and nothing opens
     while a mesh is still on its way to the renderer.
   - *The end* is §9.13's: the search final and all it sees drawn
     (`strip_drawn`) hands over the rest. From then on a move of the box is
     a strip again (§9.11), untouched by this.
2. *The far terrain asks for what it keeps first, and generates nothing of
   no use* (`far_streaming::ask_order`, `Step::cancel`). Its missing
   patches used to be asked for by key, finest first, and after a jump the
   finest patches over the box -- ground the voxels were about to draw --
   went ahead of the horizon's, and were generated whether or not the
   frontier had passed them by then. Now, in order: ground no drawn patch
   covers any of, at any level up to the roots (a hole until it comes); the
   far terrain's own ground outside the box; and the box's ground last, in
   the prefetch's queue. And a patch asked for that is no longer of use --
   not wanted, not deciding a split, not walked by the prefetch, not the
   ring's or the strip's: the rule the plan holds heights by -- is taken
   off the queue if no worker has started it.
3. *Ground that leaves the voxels' box stays drawn until the far terrain
   draws it* (`NodeStreaming::hand_over`, `FarStreaming::takes_over`). A
   node whose space has left the render distance used to leave at once
   (§9.13, "what is left"). It waits now, until a patch the far terrain
   draws holds all of its square -- asked after the far terrain's update,
   so the node leaves in the frame that patch is drawn -- or until the far
   terrain never will draw there (off, the square in its hole, or past its
   reach). §9.13's rule, across the last hand-over it did not cover.
4. *While the box opens, a search starts the frame after meshes arrive*
   (`search_every`), not every ten: ground nothing is known about is seen
   but not searched through, so the visible set grows one wave per search.
   Still one search at a time.

**§9.11 and the opening: the tension, settled.** §9.11 keeps the far
terrain from standing in for ground the voxels draw: its outline is not
level 3's, and a sliver of sky between two of its ridges over ground the
voxels had drawn was flicker. Rule 1 keeps the far terrain drawn over the
voxels' box beyond their frontier, and over nodes already drawn there. The
two are kept apart by what each is about:

- §9.11 is a **strip's** hand-over: ground drawn from this eye, which a
  move of the box hands from one drawer to another every few seconds of
  flight. Nothing drawn may go to nothing there, at any speed.
- The opening is **first load**: after a jump nothing of the box has been
  drawn from this eye. The owner allows that once (§9.10: "het mag bij het
  orginele inladen 1 keer doorschijnend zijn"); the far terrain over it is
  land instead of sky, inside-out. Nothing the voxels draw is handed to the
  far terrain during it: the hole only grows (but with the box, whose
  ground rule 3 holds), so what the far terrain stands in for is replaced
  by voxels already drawn, and a change of the far terrain's own selection
  there keeps its ground covered (#262's rule, `draw_set`).

**What the opening does not do: the overlap is bounded, not removed.**
Where nodes beyond the frontier are drawn and the far terrain is too, a far
quad's top can stand in front of the finer ground: a change of detail when
the frontier passes, never a hole. #465's decision 1 asks for no overlap at
all. The lead's decision (2026-12-01): this section bounds it to beyond the
frontier, and the clip that would remove it -- the voxels drawn only inside
the frontier box and the far terrain only outside it -- is a renderer
change of its own, a follow-up issue; #465 stays open for it. What the clip
needs is why it was not built here: the box's sides would have to lie on
the coarsest nodes' lines and hold every height of ground, as the finished
box does (a frontier half as high cuts cliffs, and a far wall is in the
hole or out of it whole, `far::wall_in_hole`), and so the frontier would
wait for every node over and under the camera before it moved at all --
the near ground drawn by the far terrain for seconds longer. How many
pixels the overlap shows has not been measured apart: the bench's stand-in
share counts them together with ground not loaded yet.

**Measured** on the M3 while the owner worked on it and other agents
built: counts are the result, times are a busy machine's and only roughly
comparable run to run. `--bench reload` at its default 1920 x 1080, main
`5fef8e8` against this branch, one run each:

| Away | | Outside-in frames | No holes from, L0 / L1 / L2 / L3 / far (s) | Nodes waiting for the far terrain | Settled (s, busy) |
|---|---|---|---|---|---|
| 1,000 | main | 0 of 296 | 0 / 0 / 0 / 0 / **1.48** | -- | 5.19 |
| 1,000 | branch | 0 of 296 | 0 / 0 / 0 / 0 / **0.00** | 56 frames, to 1.15 s | 5.54 |
| 1,500 | main | 0 of 426 | 0 / 0 / 0 / 0 / **1.75** (6% of the far band from 0.25 s) | -- | 7.13 |
| 1,500 | branch | 0 of 436 | 0 / 0 / 0 / 0 / **0.00** | 126 frames, to 2.13 s | 7.54 |
| 5,000 | main | **270 of 425**, the last at 4.50 s | 3.31 / 3.63 / 4.36 / 4.51 / 0.34 | -- | 7.08 |
| 5,000 | branch | **0 of 316** | 0 / 0 / 0 / 0 / 0.34 | none | 5.41 |
| 20,000 | main | **118 of 435**, the last at 4.57 s | 3.35 / 3.68 / 4.47 / 4.59 / 1.89 | -- | 7.30 |
| 20,000 | branch | 0 of 328 | 0 / 0 / 0 / 0 / 2.46 | none | 5.54 |

No frame of any of them took over 100 ms (`STALL:`, #466). At 5 and 20 km no
node waits for the far terrain: its coarse patches over the old box were
generated at the old eye, deciding the splits there, and are drawn from the
first frame. The far band at 20 km was without holes at 2.46 s on the
branch against 1.89 s on main, one busy run each; the replay below has the
far terrain as quick there as with the box handed over at once.

What rule 2 changes in the far worker's load, replayed without a GPU at
the game's radius (`far_jump_report`, deterministic): with the box opening
and the old order, the far band at 5 km was finished at 2.57 s against
1.77 s with the box handed over at once (one patch a frame), and 200
patches generated against 162. With rule 2: 1.77 s and 174 patches (at two
patches a frame 0.88 s, as at once); at 20 km 3.32 s and 267 patches, as
at once. On a machine ten times slow as many patches as at once (162 and
267), the far band finished at 20.5 s against 17.7 s at 5 km and 36.0 s
against 33.2 s at 20 km (a worker does not stop, below).

The GPU tests (`reload::tests`, 480 x 270, release, the busy M3). Besides
the bands they measure **the ground a jump leaves behind**
(`reload::left_behind`): the pixels whose ground the old box drew and the
new one does not -- #466's symptom, which the far band's 2% bound cannot
see at this size: with rule 3 off, 100 of its 8,356 pixels showed nothing
for 1.5 s, 1.3% of the far band. With it, at most 4 did, and only in frames
while nodes still waited: ground the old box's nodes had not drawn
themselves -- most likely hidden from the old eye, so first load (§9.10) --
and the far terrain not yet either. The test allows 0.25% (`LEFT_HOLES`,
chosen, not derived). At the machine's own thread
budget, other tests running beside them: 5 km 0 of 506 frames outside-in,
the far band without holes from 0.19 s; 1.5 km 0 of 556, the far band's
worst frame 29 of its 9,576 pixels, nodes waiting for the far terrain to
3.7 s. On the slow machine (`ThreadBudget::slow_machine`: one mesh worker,
one far worker, every job of the pools and the search worked out ten
times): 5 km 0 of 5,536 frames outside-in, the far band without holes from
1.15 s, settled at 92 s; 1.5 km 0 of 5,379, the far band without holes from
the first frame, while nodes waited for the far terrain until 17.8 s.
In a debug build both pass as well -- the app crate's tests in 4.5 min on
the quiet M3. They run one at a time: side by side, each loading the world
twice, they starved the strip test's settle past its 120 s deadline in
debug (alone it took 14 s). Since the merge with main at `da604d2` that is
#497's `gpu_lifecycle::lock()`, which every test that makes a device holds
(the lock of their own they had before it is gone), and the strip test's
settle is #489's: two minutes *without progress*, not two minutes in all.

**What is left.**

- *The overlap beyond the frontier* (above): bounded here, not removed.
  §9.26 removes the voxels' part of it and adds #465's probe for the far
  terrain in front of drawn voxels (its done-when 4).
- *The last step* hands the rest of the box over at once: the far
  terrain's own quads to level 3's cells, the change of detail §9.11
  measured for a strip, here over what the frontier had not reached.
- *A worker does not stop*: a far worker that has taken a patch of the
  box finishes it, and a refinement of the far band asked for meanwhile
  waits behind it.
- *The hold has a cost.* A node waiting for the far terrain is still
  resident -- in the arena beside the new box's nodes; no run here logged
  `chunk arena full` -- and every waiting node is checked against the far
  terrain's drawn patches each frame: the bench's `voxel box` phase
  averaged 0.40 ms a frame at 1.5 km against under 0.1 ms on main (busy
  machine; 9,822 nodes waited, up to 2.1 s). In flight the trailing nodes
  wait as well, for the far terrain to draw what the box left behind.
- *A short jump loads by the search's waves.* At 1.5 km the hand-over is a
  strip's and the search runs every ten frames: the mesh workers sat idle
  in 229 of the 434 frames before the voxels were finished, on main and on
  this branch alike. Rule 4 covers the opening only.
- *The search's CPU cost per frame* while it runs every frame (#465's
  decision 2 asks for it) is not measured here: the `STALL:` line's phases
  in the lead's quiet runs.

**Tests.** Rule 1: `streaming::tests::after_a_jump_the_far_hole_opens_behind_the_voxels_frontier`
(the pure rule), `the_frontier_stops_at_the_nearest_node_seen_and_not_drawn`
(the streamer's frontier, the game's `voxel_box` after a jump, and
`search_every`), `the_frontier_is_measured_as_the_rings_are_shaped_to_nodes_that_hold_ground`,
and `the_far_hole_grows_only_when_the_voxels_are_drawn_and_shrinks_at_once`
(a jump starts over). Rule 2:
`far_streaming::tests::the_far_asks_for_uncovered_ground_first_and_the_voxels_box_last`,
`the_pool_forgets_only_the_cancelled_jobs_no_worker_has_taken`, and
`after_a_jump_the_far_terrain_is_as_quick_as_with_the_box_handed_over_at_once`
(replayed without a GPU: the far band finished no later than with the box
handed over at once, and on a slow machine no more generated). Rule 3:
`the_far_terrain_takes_over_a_nodes_ground_once_it_draws_all_of_it` and
`streaming::tests::a_node_out_of_the_render_distance_stays_until_the_far_terrain_draws_its_ground`
(it replaces `a_node_out_of_the_render_distance_leaves_at_once`). On the GPU
(`reload::tests`, each from afar: settled at the away eye, then the jump
back measured frame by frame against the last, settled frame,
`reload_from_afar`): `a_jump_back_never_shows_a_farther_band_behind_a_hole`
(5 km, no frame outside-in) and `a_short_jump_back_leaves_no_hole_in_the_far_band`
(1.5 km, the far band never over 2% hole, the ground the old box left
behind never over `LEFT_HOLES`, nor a frame outside-in), both run in a
debug build as well; and the two on the slow machine,
`a_slow_machine_jumping_back_never_shows_a_farther_band_behind_a_hole` and
`a_slow_machine_short_jump_back_leaves_no_hole_in_the_far_band` (ignored:
minutes). `the_runs_of_nothing_count_the_holes_band_shares_counts` holds the
tests' measure to the bench's. The report: `far_streaming::tests::far_jump_report`
(ignored).

### 9.23 Water exists: a sea level, flooded and sealed caves, not solid (block 3.1b, [#340](../../issues/340))

*(Since worldgen 11 no cave floods: under a sea lie eight blocks of rock and then a dry cave,
[`CAVES.md`](CAVES.md) §4.7. The seal beside water is as it is told here.)*

**What is built.** `cubara:water` (`assets/blocks/water.ron`): not solid,
of the render pass `Water` (`Material.pass`, absent = `Opaque`), no item, no
hardness. `SEA_LEVEL = 20` (§1). Every column whose surface is below it
holds water from its ground up to it; a cave under such a column is
flooded; a cave cell in a dry column beside a cell of water is not carved
(the seal). Water is walked and aimed through, a block placed into it replaces
it, and nobody spawns in a column of it. **Nothing draws it yet**: the
mesher draws a face only for a solid cell, so until #341 a sea is a dry
basin on screen. `WORLDGEN_VERSION` is 4; `FORMAT_VERSION` is unchanged
(nothing new is saved: water is generated, and an edit that replaces it is
an edit like any other).

The issue was written on 2026-11-10, before block 3.0b rebuilt the coarse
levels (§9.3 to §9.12). Its decisions stand; where its words name code
that has since changed shape, this is how they were carried over.

**The column record is the one that was there** (§2). #423 had already
given every level one record of a level-0 column, `GroundColumn { surface,
top }` from `WorldGen::column`. #340's `Column { surface, water_top }` is
that record with a field added, renamed `Column`: `surface`, `top` (the
highest ground the sky sees, §9.9) and `water_top`. Two records of one
column would have been two answers to one question (Rule 5).
`WorldGen::water_top(surface)` is the one place the world decides where
water stands: `Some(SEA_LEVEL)` iff `surface < SEA_LEVEL`, an integer
compare (no float added). `Column::whole`, the hand-made column of the
ground's own tests, is dry at any height.

**The cell rule is `WorldGen::level0`**, one function returning `Ground`,
`Sealed`, `Water` or `Air`, and *every* question about a level-0 cell reads
it: the block paths the issue lists (`generate`, `block_at`,
`terrain_block_at`) and the solidity paths it does not (`is_solid`,
`solid_on`, `pit_floor`, and through that `Column::top`). The seal turns a
cave cell into ground, so a cell rule read by the blocks alone would have
drawn a block the player walks through, and stood a column's top under a
block that is there. `density` stays the field before water and says so.

**The seal asks four neighbours, and only where it can matter.** A cave
cell in a dry column at or under `HIGHEST_WATER` is sealed where one of its
four neighbour columns holds water at that `y` in a cell that is not solid.
`generate` works out an apron of 18 x 18 surface heights for that, as the
issue says, but only for a chunk whose lowest row is at or under the
water: one above it works out its own 256 as before. The single-block paths
work out the four neighbours' surfaces once, when the first is asked for,
which is only for such a cave cell. **The game's level-0 chunks come
through the single-block path** (`World::chunk_with` asks
`terrain_block_at` block by block; `generate` at step 1 is called by tests
alone), so that is the cost the game pays: nothing above the sea or in a
wet column, up to four more surface heights for a cave cell under sea
level beside none. Building level-0 chunks through `generate` would pay
324 surface heights a chunk instead of one a block; it is a lever, and
not pulled here, where it would be measured as water.

**A sealed cell is made of what its column is made of at that depth,
not always stone: the one place this departs from the issue's words.**
Decision 5 says the cell "becomes `stone` instead of air". Under the soil,
where nearly every cave is, it is stone. But a cave that reaches a shore
carves soil and the surface block too, and stone there needs every reader
of a column to know the seal: what a coarse top shows from above
(`from_above`), the far terrain's layer of the same top (`top_cover`), and
whether a tree may grow on it (`tree_may_grow`) all read "the surface
block is there, so it is the surface block". The first version did write
stone, and the first thing it broke was that: a coarse top wore grass over
a column whose level-0 surface block was the seal's stone. So the seal is
"the cave is not carved here", and the cell is `material_at` like the
ground around it: grass at a surface, soil under it, stone below. No
reader needs to know. If stone is wanted at the surface after all, it is
one line in `WorldGen::block_of` and those three readers.

**A coarse cell holds water from its top up to its columns' water.** The
issue's rule for a coarse cell ("their middle row, `y + (v-1)/2`, the same
rule density uses") was written when a coarse cell was a cube sampled at a
point. A coarse cell is now the level-0 columns it covers (§9.3), so:

- its water top is the **highest among its columns'** (`NodeGround.waters`,
  `CellGround::water_top`). Its top is the mean of their tops, so a cell
  stands under its water exactly where it holds water: a shore cell whose
  mean is at sea level is land, one whose mean is under it is sea, and
  there is no gap between a cell's ground and its water;
- a stored row that `coarse_block` leaves open is water where its middle
  block is at or under that (the issue's rule, as written: levels 1 and 2
  store rows one block tall, so there it is the row itself);
- **a node cut at exact tops carries exact water** (`AnisoChunk::with_water`,
  level 3). Above a column's top nothing stored is drawn (§9.3), so the
  water over a seabed would be cut away with the rest of the row, and the
  middle-row rule on rows of four would stand the sea at 19. The node
  carries, per column, the block row of its water's top, as it carries its
  ground's: `drawn` is water above the ground's top and at or under it;
- **the seal is level 0's**: a carved row stays ground where level 0 seals
  any block of it, asked before water (a cell can cover a dry column beside a
  wet one). A coarse row left open therefore holds no block level 0
  sealed, in that cell or a finer one inside it, and caves still nest
  (`coarse_caves_nest`, `a_coarse_cell_is_cave_only_where_all_its_ground_is`).
  A first version sealed any carved row beside a cell that holds water at
  that height, whether or not that cell is open there; it closed dry caves
  21 blocks under the seabed next door, and that test caught it.
  `cell_draws_solid` reads the same rule, so a neighbour judges a node by
  what it draws. What it costs in caves: over the two squares
  `no_level_opens_a_cave_through_level_0s_ground` sweeps, level 3 draws
  2,344 cave rows where it would draw 2,724 without the coarse seal (a
  level-3 cell is 8 x 8 columns and four rows, and one sealed block among
  them keeps the row whole); they open on approach, as a cave narrower
  than a cell does.

**Solidity without a registry.** `TerrainBlocks.water`, resolved by name
(`cubara:water` is a required core block), and `TerrainBlocks::is_solid`:
anything but air and water. `World::is_solid_at` and `certainly_solid_at`
ask it of an edit (the latter gained the `blocks` argument for it). Every
test that took "not air" for "solid" asks it too.

**What is not decided here**, and is left as it was: a tree still grows
on a seabed column (the placement rule is untouched), and a player in
water falls as through air (#343). Both are the owner's. (He decided the
second on 2026-12-22: §9.32.)

**Pinned by** `water_fills_every_column_below_sea_level` (10,092 columns,
3 seeds), `no_generated_water_faces_air_below_its_top` (300 coast chunks:
36,908 water cells, 21,743 of them in flooded caves, 1,489 cave cells
sealed), `generate_agrees_with_block_at_on_water`,
`a_coarse_cell_holds_water_from_its_top_to_its_columns_water` (steps 2, 4
and 8, worked out from the columns and not by the rule's body: the water
over a cell's top, and under it the cave rows a coarse level leaves open,
flooded where their middle block is at or under the cell's water -- 469,
61 and 15 such rows at levels 1, 2 and 3; solidity alone cannot tell a
flooded cave from a dry one),
`a_level_3_node_above_the_sea_is_empty` (a cut node keeps a column's water
top only where that water draws one of its rows, so a node over the sea
that is all air is `None` as it is without a sea),
`water_is_the_same_in_any_chunk_order` (nodes of every level, two orders,
block for block and by hash; nothing is kept between two calls today, so
it guards the cache rule of §3 against a memo a later block adds),
`a_columns_top_is_its_highest_solid_block_the_seals_included`,
`an_edit_of_water_is_not_solid`, `cross_platform_water_is_bit_identical`
(§8.5's pin on coast chunks; the older pin's chunk holds no water and its
constant did not move), `water_stands_over_a_cut_column_to_the_block`,
`water_is_a_block_of_the_water_pass_and_every_older_block_is_opaque`, and
in `crates/server/tests/water.rs` `spawn_is_never_under_water` (200
seeds), `rays_pass_through_water` and `a_block_placed_into_water_replaces_it`.
On seed 0, 9.9% of a 4 km square around the origin is under the sea
(`the_flooded_fraction_of_a_4_km_square`; the issue estimated a tenth).

**The default seed's origin is under the sea**, by a block or two: its
columns stand at 18 and 19. So the spawn moved from the origin column to
the nearest dry one, (-6, 0), and the survival replay's script runs from
there (its pinned hash moved, with the determinism fixture's and the save
fixture's; each constant says why). One golden moved,
`ring_edge_288m`: 460 pixels that were sky inside two of its pits are
ground, where a dry cave ran into what is now a flooded one and the seal
closes it.

**That sky was the golden's scene, not a hole in what the game draws.**
The scene is a slab, chunk layers 0 to 2 (`render_frustum_nodes`: y 0 to
47), and both pits go down through its floor, in the level-1 ring 11 to
13 chunks from the eye. Level 0's own ray through each of the 460 pixels
(`World::raycast` from the eye at (8, 300, 8), on main): 419 hit ground
under y = 0, at y -1 to -19, where the slab has no node to draw it; 39
hit a block of a pit's rim at y 17 to 19, which a level-1 cell stands
under (its top is the mean of its columns', §9.9, and some of those are
the pit's floor), and go on into the same shaft; 2 are on the far
silhouette, beyond the region. The game selects its nodes in three
dimensions and has the nodes under y = 0. The same reading holds for the
143 pixels of sky still inside two pits of the new image. A golden over a
slab shows sky in any pit deeper than the slab; that is the scene's, and
it is why a pit's floor moving can move such a golden.

**Cost budget** (§6; issue #340): generation at most 30% slower, frame
time within noise. **Both met** (`BENCHMARKS.md` ¹²⁵, the Windows laptop):
the radius-64 scan +17%, a cold start +9%, the swap lag of the low flight
+19% at p90, and the gate eyes' frame time inside main's spread. The cost
is the seal's: up to four more surface heights for a cave cell at or
under sea level in a dry column.

**No node is kept that main does not keep.** Counted on the CPU over the
gate's three scenes (the game's selection at 64 chunks; ground, hill and
flight eye), main `ea71df6` against this block with main merged:

| | main | water exists |
|---|---|---|
| nodes selected | 17,156 / 17,156 / 16,722 | the same |
| nodes that hold anything (`node_at` is `Some`) | 8,732 / 2,762 / 0 | the same, at every level |
| nodes with a mesh | 3,834 / 902 / 0 | the same, at every level |
| triangles meshed | 1,909,978 / 1,102,364 / 0 | 1,924,947 / 1,098,987 / 0 (+0.8% / -0.3%) |
| nodes with a mesh in sight of the eye's node | 1,509 / 790 / 0 | 1,497 / 779 / 0 |
| their triangles | 1,536,787 / 1,100,121 / 0 | 1,540,349 / 1,096,589 / 0 (+0.2% / -0.3%) |

Water only adds cells and the seal only adds ground, so equal counts are
the same nodes. The triangles that moved are in ground the seal changed
(sealed cave cells, and the pit floors that moved with them; not broken
down further), and fewer nodes are in sight because a sealed cave ends a
sight line (`crate::visibility` follows open cells, and water is open).
A first version did keep more:
a level-3 node above a sea came back non-empty because it carried the
water tops of the columns under it, and was meshed to nothing
(`AnisoChunk::with_water` now keeps a water top only where it draws a row
of the node). What is left that main has not is a level-0 chunk of open
sea over a bed below it: it holds water and no ground, none stands at the
gate's eyes (the lagoon at the origin is a block or two deep), and it is
what block 3.1c draws the sea's surface from.

### 9.24 A tree across a chunk's floor is held as any other (#433)

§9.7 left three things open at the 160 m edge. This closes one, by
measurement and a test, with no change to what is drawn: **no image
moves, and no golden.**

**What §9.7 said**: the level-0 mesher baked a chunk's AO without looking
into the next chunk, so a tree whose blocks cross a chunk's floor (15 of
the 48) came out up to 4.2/255 more open there than its instance; "reported
and not held". The tree check (`trees.rs`'s `check`) left every such tree
out of its colour bounds -- 15 of 48, and 6 of the 16 on level ground.

**What is true now** (main at `cef14d7`). #430 made the level-0 mesher
shade a face by the blocks across its chunk's border (§9.3), after §9.7 was
written. The trees' report still showed those trees apart -- 4.4/255 on the
faces pointing up for most, 6.7 for one -- while every view of them saw
**0.0**. So it was not shade. Level 0 draws, where a tree crosses a chunk's
floor, **the faces on both sides of the floor between the tree's own
blocks**: a border face is left out only against what every neighbour its
chunk could have draws solid there (`border_samples`), and for that
question a tree's blocks do not count ("for covering it can only keep a
face"). Those faces lie back to back, each behind the block it belongs to
from every side, and a tree has no see-through block (no discard, no
alpha), so no eye reaches them. The per-direction colour (T3) is an area
mean over every face drawn, and counted them: leaves' undersides and
tops shaded as deep inside a canopy, that the model, meshed whole, does
not have.

**The rule: a tree is compared by the faces an eye can reach.**
`DrawnTree::shown` takes out of a drawing every face lying back to back
with one facing the other way, block by block, and `draw` compares level 0
without them. With that, and nothing else changed:

| 160 m: level 1 against level 0 (mean / worst tree) | seen colour, /255 | T3, worst direction |
|---|--:|--:|
| all 48, before | 0.4 / 4.2 | 1.3 / 6.7 |
| all 48, now | 0.4 / 4.2 | **0.4 / 3.4** |
| the 16 on level ground, before | 0.0 / 0.0 | 1.6 / 6.7 |
| the 16 on level ground, now | 0.0 / 0.0 | **0.0 / 0.0** |
| the 15 across a chunk floor, now | 0.3 / 1.1 | 0.3 / 1.1 |

So the trees across a chunk's floor are shaded as their instances are,
exactly on level ground, and **the check now holds all 48 to the bounds it
held 33 to** (`FLAT_COLOUR`, `MEAN_COLOUR`, `WORST_COLOUR`, none loosened):
`crosses_a_chunk_floor` is no longer an exemption, only a label in the
report. What that buys is seen by breaking #430 for the trees' sake: with
level 0 made blind across its borders again, a tree across a floor is
4.0/255 off its instance **in what a view sees**, and
`a_tree_is_the_same_tree_at_every_distance` fails with 8 failures -- where
main's check, which left those trees out, stays green.

**What level 0 draws for nothing.** Of the 48 trees 15 cross a chunk's
floor and 14 of them bury faces: 16.9 square blocks a tree on average, 11.4%
of the face area level 0 draws of such a tree. Never seen, so not a look;
a cost in triangles only, and small (three trees in ten, a tenth of each).
Leaving them out is the level-0 mesher's: it would have to know that the
chunk across the floor draws the tree's blocks too whenever this one does,
which `border_samples` does not assume of any neighbour. Not done here, and
not measured in frames.

**Tests.** `a_tree_is_the_same_tree_at_every_distance` (all 48 now);
`a_tree_across_a_chunk_floor_differs_only_in_faces_no_eye_can_reach` (level
0 buries faces only in a tree across a chunk's floor; what is taken out is
that area, half facing each way; no model buries any; and with the buried
faces counted the check fails on the colour per direction, so they are what
set those trees apart); `the_tree_harness_sees_a_wrong_tree` now takes one
tree in one chunk and one across a floor.

**What is left of §9.7's list, and whose it is.**

- *The ground under a tree at 160 m* (12 of 48 trees move one block with
  their ground at the swap). This is the morph's rule at level 0, and the
  owner has that edge open in #492 (a hard cut, or a farther level 0): the
  tree follows whatever is decided there.
- *A slope's own blocks* (up to 3.4/255 per direction, 4.2 seen, on the
  steepest trees; outlines the ground itself hides). An instance is one
  model per height; matching level 0 here means a model per tree's
  surroundings, or level 0's trees shaded without their ground. Not
  settled by #433's decisions.

### 9.25 A late node stands on its envelope: the cover pass (#423)

**The decision** (the owner, asked "the mean or the max" with §9.14's
table, 2026-12-01: *"maakt me weinig uit"*; the lead's call). **The resting
rule stays the mean** (§9.3): at normal speed it shows no flicker on the
gate flights, slopes neither swell nor sink at a ring edge (+0.1 px against
the max's +8 to +9 px), and summits are kept without towers -- the max as a
resting rule is what the owner's rule of 2026-11-20 forbids. **What a slow
machine shows is fixed separately, by construction: a node drawn in place
of finer ones is never lower than what replaces it** -- the owner's rule of
2026-11-29, that no see-through pixel may depend on loading speed, made
impossible rather than rare.

**What flickered, measured before anything was built.** A throwaway probe
in the flight harness recorded, on every frame of the slow-machine low
flight (`a_slow_machine_shows_no_land_drawn_before_as_nothing`, x10, the
M3), the drawn coarse nodes standing late (below), the late merges and the
far strip, and followed each FLICKER pixel's line of sight on the CPU
through the generator's columns. Two runs:

| | run 1 | run 2 |
|---|---:|---:|
| FLICKER frames (worst px) | 224 (12) | 227 (15) |
| ... every pixel under a late split, covered by its envelope | 223 frames, 804 px | 226 frames, 782 px |
| ... of which under late level-3 nodes | 803 px | 782 px |
| ... a cell whose top is in the node's own rows / under them | 803 / 0 (1 not placed) | 782 / 0 |
| far strip, under level 3's mean (§9.11's stand-in not generated yet) | 1 px, 1 frame | 1 px, 1 frame |
| late merge / anything else | 0 / 0 | 0 / 0 |
| largest rise a covered pixel needed; how late its node stood | | 8 blocks; every one at r >= 0.8 |
| drawn nodes standing late at the settled eyes | 0 of 1,180 eyes | 0 of 1,179 eyes |

So §9.14's mechanism is all of it but one pixel: level 3's mean skyline
while its level-2 children are late, on a machine whose swaps are seconds
late (swap lag p50 3.5 s).

**How late a node stands** (`cubara_render::late::late_rise`, the one
implementation): one minus the morph factor the next *finer* level's band
gives at the node's nearest point -- the horizontal distance to its
footprint, or the squashed vertical distance to its rows, which is a finer
vertex's slab (§9.6.3). 0 for level 0 and for a finer level with no band.

- **At rest it is 0.** The finer band ends `outer_margin` before the ring's
  edge (§9.6), exactly the margin the selection's chunk leaves, so a node
  the selection draws is never inside it: `no_node_drawn_at_rest_stands_late`
  asks every node of every selection along the four gate flights, every
  quarter second. So at normal speed nothing below is drawn and nothing
  changes -- no golden, no gate flight, no resting frame.
- **Late, it is at least what the finer level has moved.** In the finished
  frame the finer nodes over the node's footprint stand at their own top
  moved toward the node's by their factor `f`, at least the factor at the
  nearest point. So the finer surface over a column is at most
  `top + (1 - f_min) * (highest - top)`, and that is what the node rises to.
  One number for the whole node, at its nearest point, and not one per
  vertex: two interpolations of a per-vertex factor over cells of different
  widths differ to second order, and the bound would hold only to a
  fraction of a pixel.
- **Whatever the transition** (2026-12-14, from the review of 2026-12-09).
  As first written the rise was read off the bands the frame *draws* its
  morph with, and the game sets those only for the morph: under
  `--transition dither` (§9.20) and `--no-morph` no node ever stood late,
  the cover pass drew nothing, and -- every level standing at its own
  heights there -- a late split was the wholly-late case at every distance.
  The slow machine's flicker was back in full with no test red, and #492's
  A/B on a slow machine would have charged it to the dither. Now the game
  hands the renderer **the schedule's bands for lateness beside the morph
  it draws** (`Renderer::set_late_bands`, `LateBands`; one helper,
  `streaming::set_lod_bands`, for the window and the flight harness, so
  neither sets one and forgets the other). It turns no morph on and moves
  no vertex. Where the frame morphs the finer level the rise is what it
  was, to the bit; where it does not, the rise is **a step: 1 inside the
  finer band's end, 0 from there out** -- the finer nodes stand wholly at
  their own tops the moment they are due, so anything less would leave them
  over the cover. At rest it is still 0, by the same margin
  (`no_node_drawn_at_rest_stands_late` asks under all three: the morph,
  dither, `--no-morph`).
- **A node a swap is dissolving does not stand late** (dither only: under
  the morph no node dissolves). What replaces it has landed, and the
  dissolve shows the change, against the sky too (§9.33). A cover is drawn whole, not dithered: left standing it would
  hide the dissolve under it and go on one frame at its end.

**What it rises to: the envelope** (`WorldGen::cell_envelope`): per cell,
the highest column top under it -- `TopRule::Max` through `top_over_by`, the
max rule's one body, whatever the build draws by. A finer cell stands at a
mean of the columns it covers or the mean of one of its halves, and a morph
moves it toward the cell that holds it, so nothing finer stands above the
envelope at any factor (`a_cells_envelope_stands_over_every_finer_level_at_every_factor`).
A tree stands on its trunk's column at every level, so the same bound holds
its foot.

**How it is drawn: the cover pass** (`cover.wgsl`). The node's top faces
that rise are drawn a second time, each as a box: the face raised by
`late * rise` and its four walls down to where the face stands -- of which
three pipelines draw what can face the eye, the raised face and the wall
across x and across z on the eye's side, each only where it does.

- *Closed on its own.* A box's foot is the face it rises from, which the main
  pass draws, and its walls close it on every side, so it needs nothing of
  the nodes beside it, above or below -- no seam to keep, whatever level or
  lateness they have. A ray that reaches ground the finished frame has
  enters a box or the node's own surface first. Seen from outside, a box
  shows only the faces that face the eye; from inside it needs none: a ray
  from there meets the face the box stands on, which the main pass draws,
  or leaves the box where no finer ground stands over it.
- *Its walls wear the block's side* (`cubara_voxel::WallLayers`, the upper
  half of a cover vertex's word 3), as the risers of what replaces the node
  do: soil under a rim of grass. Until 2026-12-17 they wore the top's
  texture, and a hillside whose finer nodes had not landed turned a flat
  bright green. In a flight at 125 blocks a second over steep land, a
  hillside still loading had the mean colour (54, 90, 61) against the
  finished frame's (57, 71, 49); with the side on the walls (60, 75, 51).
  `what_a_late_node_raises_looks_like_the_block_standing_there` draws both.
- *Its own copy of the corners* (`cubara_voxel::LateCover`, 16-byte
  `CoverVertex`): for every top face that rises the cover keeps the face's
  four corners and six indices -- **88 bytes a top that rises**, nothing for
  one that does not -- behind the node's own vertices in the arena
  (`ChunkArena::insert_covered`: one allocation, so a node and its cover come
  and go together). A corner carries its place, shade and morph as the
  mesher made them, the face's extent, which side of the face it stands on,
  and the rise in whole blocks: to the highest envelope row over the cells
  the face covers, less its own row (a merged face rises by its highest
  cell). The mesh job reads it off the node's envelope, which its generation
  works out over the columns it reads anyway (`AnisoChunk::with_envelope`).
  `a_coarse_node_rises_to_the_worlds_envelope` holds both to the world's
  rule on #432's steep mountain at levels 1 to 3. Why a copy, and not bits
  of the vertices the main pass draws: below.
- *Only a column's own top rises* (2026-12-14, the review's point 3). The
  envelope is the cell's highest *ground*, so what it stands over is the
  cell's top. As first built every top face under the envelope rose -- a
  cave's floor, every top of a node wholly under the ground -- which never
  showed sky but cost its 88 bytes and its share of the pass, and at full
  rise stood in the surface: over the raised top beside it wherever the two
  cells' highest columns differ. The envelope now carries each cell's own
  top beside its highest column (`Envelope::tops`), and a face rises only
  over the cells it stands on the top of (`only_a_columns_own_top_rises`;
  on the mountain, every cell whose own top lies in the node and under its
  envelope still has its cover, `a_coarse_node_rises_to_the_worlds_envelope`).
- *Its walls from its own corners.* The extent and the side at every corner
  are enough to find the whole face from any one of them, so a wall needs
  no vertex of its own.
- *Picked on the CPU, drawn like the terrain.* The arena lists the resident
  nodes standing late and in view once their box is grown by their rise,
  writes how late each stands into a buffer by slot (the origins group's
  second binding), and lists one draw per node -- its cover -- after the
  main pass's in the same indirect buffer; the scene draws that list three
  times, once per pipeline (`ChunkArena::encode_late_covers`). At rest the
  list is empty: no draw, no state change, no write. The main pass sees
  nothing of it: its vertices, its indices and their order are the
  mesher's and the watertight pass's, to the bit.
- *Lit as the trees are*, from the frame uniform: the raised face with its
  own shade, the walls open.

**Why the cover has its own corners** (2026-12-08). As first built the
cover drew the main pass's vertices: the rise in word 3's spare bits 21 to
30, the face's extent in every top corner's tile fields, the side from the
corner bits, the rising tops put first in their run. §9.18 (#469, #482)
landed on main first and the two could not both stand:

1. *Word 3.* §9.18 keeps a split vertex's own openness in bits 21 to 28 and
   a flag in bit 29; the rise wanted bits 21 to 30. Eleven spare bits, 19
   asked for, and words 0 to 2 are full.
2. *The corner bits.* The watertight pass rewrites them on every still
   coarse face to the plane's seal direction, which is not the quad's
   corner, and gives the vertices it puts on edges an interpolated tile
   coordinate; the cover read the bits as the corner and the tile fields as
   the extent.
3. *Six indices a quad.* The cover walked the tops as whole quads; the
   watertight pass fans a quad whose edge it splits into more triangles.

Three ways out were weighed. (a) Leave rising tops out of the watertight
pass: gives up §9.18's seal on every sloped coarse top, where #469's holes
were. (b) Re-encode word 3 -- an inserted flag, then either the openness or
the rise, the corner's identity from a spare bit of each tile field:
rewrites `mesh.wgsl`, `cover.wgsl` and the five edits `haze::dissolve_wgsl`
asserts, and leaves the watertight pass and the cover sharing bits for
good. (c) **The cover draws its own copy of each rising top's corners**:
taken. Nothing is shared: `Vertex`, `mesh.wgsl`, `watertight()` and its
seal are main's, unchanged, and the cover is read off the mesher's quads
(`Mesh::quads`, which a watertight mesh still leads with), a corner's side
off where it stands -- so it is the same whether it is read before the
watertight pass, as the mesh job does, or after
(`the_cover_of_a_split_quad_is_the_whole_quads`, and on the mountain with
every T-junction split,
`the_cover_is_the_whole_quads_whatever_the_watertight_pass_split`: of
1,423 tops that rise there the pass turned the corner bits of 387
and split 7).

What (c) costs is memory, and it is not nothing: the first design's "0
bytes per terrain vertex" is now 88 bytes per top that rises.
Counted, not timed (`print_what_a_node_costs`): at 64 chunks and squash 2
over the steep mountain the selection has 143,168 tops that rise -- 12.6 MB
of covers beside 132.5 MB of meshes, 9.5% more; by level 12.7%, 13.3% and
19.0% more vertices at levels 1, 2 and 3 (level 0 has none). The arena's
rule follows (§10, `COLUMN_COST`'s rows for levels 1 to 3 measured again
with the covers in): the arena the game builds goes from 8,586,438
vertices and 12,879,657 indices to 9,573,375 and 14,414,250, 188.9 MB to
210.8 MB. A shared index pattern would make it 64 bytes a top; not done,
the indirect draw wants the indices where the node's are.

**Why three pipelines and not three instances.** The first version drew
each rising top as three instances and told the box's faces apart by
`@builtin(instance_index)`, in direct draws. On macOS CI (run 46792793166,
a debug build on the runner's virtualized Metal adapter, "Apple Paravirtual
device") `a_late_node_shows_no_sky_where_what_replaces_it_shows_land`
failed at the steep mountain looking east with 4,151 of 4,404 pixels still
see-through, and passed everywhere else, the hills on the same run
included. That number is reproduced to the pixel on Windows by not drawing
the one cover that view depends on while leaving the trees swept (the 253
pixels gained are swept trees): the upper slab's instanced draw came out as
nothing, the lower slab has no top in that view, and the hills' two draws
worked. The CPU side is the same arithmetic on every machine, and the
late slots were written (the trees were swept by them), so what differed
is the adapter's handling of that one direct instanced draw. It is the
adapter that failed #43's instanced fallback "on the complex scene only"
(`docs/PHASE1_ARCHITECTURE.md` §5.3), which is why a vertex finds its node
by a vertex attribute and not by an instance index. **Not reproduced: no
Mac was to hand, and the M3 passed in release**; the cause is inferred
from the pixel count and that precedent, and CI on this PR is the check.
The fix removes the mechanism rather than the symptom: which face a vertex
belongs to is the pipeline's vertex entry point (`vs_cover_top`,
`vs_cover_wall_x`, `vs_cover_wall_z`), every draw has one instance, and
the cover goes through the arena's indirect draws -- the path the terrain
takes on every backend CI runs. `scripts/check-architecture.sh` (Rule 5)
now holds `cover.wgsl` to reading neither `instance_index` nor
`vertex_index`, with its fixture. The cost: three pipelines for one, and
three multi-draw calls a frame while anything is late for one direct draw
per late node; the vertex work is the same (each rising top's four corners,
three times).

**Trees ride it, swept both ways.** A tree stands on its cell's top at
every level, so a late node's tree stands on the node's mean and the same
tree in what replaces it anywhere between the cell's lowest column and its
highest. Raised whole, the tree would leave the finer one's lower canopy
uncovered; so it is drawn swept over every height: the corners on each
quad's upper edge, unless the face looks down, are lifted by `late * rise`
(`TreeVertex::upper`, `mark_upper`), **and every other corner is lowered by
`late * drop`**. Every vertical line through the oak meets it in one run of
blocks, so the swept tree covers it at every height in between
(`a_late_tree_is_drawn_swept_both_ways`, on every model). Its rise
(`NodeTree::rise`) is the trunk's cell's envelope less its foot, read off
the node's own envelope -- the number its top face there rises by, no
column worked out twice -- and its drop (`NodeTree::drop`) its foot less the
cell's lowest column (`WorldGen::cell_floor`, `Envelope::floors`), which
nothing finer stands under at any factor
(`a_cells_envelope_stands_over_every_finer_level_at_every_factor`,
`a_coarse_nodes_trees_rise_to_their_cells_envelope`: every finer level's
foot for the same site lies inside the sweep). While the node stands late
its trees' culling box grows by as much each way, as the cover's does. The
level-3 silhouette is the oak's own outline (§9.7), so it hides what the
finer levels' oak does.

*The drop is of 2026-12-14* (the review's point 2). Swept up only, as first
built, the late tree covered a finer tree that stood higher and not one
that stood lower -- on a slope about half of them: from the top of the
raised ground up to the late tree's lowest leaves the finished frame had
the finer tree's lowest leaves and the late frame its trunk alone. Against
the sky that is the pixel this section exists to rule out. The GPU test
looked down from 24 blocks over the ground and could not see a canopy's
underside; nothing was red.

**The trees are drawn by one of two pipelines** (`TreePipelines`,
2026-12-14, the review's point 4): `vs_main` on every frame in which no node
stands late, `vs_late` while one does (`ChunkArena::any_late`). `vs_main`
reads what a tree vertex read before this section existed: not
`node_late`, not `upper`, not the sweep. As first built the one tree shader
read `node_late` at every vertex of every tree on every frame to multiply
the sweep by a 0, and that was the cover pass's GPU cost at rest (¹²⁴:
+2.2% at the gate's ground eye, +2.4% in `--bench 64`).

**Why not a second morph target in the mesh** (the first design looked
at). The morph's riser machinery (§9.6) with the envelope as a second
target would have needed a latent riser wherever a lower cell can rise past
a higher one, and top faces unmerged at level 3 -- vertices at rest for a
case only a slow machine meets -- and a column whose envelope crosses its
node's ceiling would have needed geometry in the node above, which may be
empty and not drawn at all. The boxes need none of that.

**What it does not do: the open points.** The owner landed this on
2026-12-14 as it stands, with the rest written down here: *"We ronden dit nu
zo goed mogelijk af en mergen de branch. we houden het in de documentatie
als open puntje. afhankelijk van hoe erg het terugkomt later tijdens het
testen, kan er nog aan gewerkt worden."* So: **late nodes on a slow machine
are an open point, to be taken up again if they show in a play-test** -- not
a closed one. What is known to be left, in the order it is likely to show:

- *A cell whose top is under the late node's floor* while the finer ground
  reaches into its rows: the node has no top face there to raise. The node
  below that holds the cell's top raises it if it stands late itself, and
  that is nearly always so: of the 542,342 columns
  `a_late_node_stands_over_all_that_replaces_it` holds over the gate
  flights' late poses (19,160 nodes 1, 3 and 6 seconds late), 1,942 are
  such columns; the late node below holds 1,852 of them, 8 lie under a node
  of another level, and **82 are open: the node below is drawn at rest**,
  the selection keeping it coarse while it splits the node above -- a
  finished frame that stands finer ground over a coarser cell. Not met on
  any slow flight (0 pixels, all three probe runs). Counted, not asserted.
- *A late merge* is not the mirror case: past its band a node is drawn fully
  morphed to its parent's shape (§9.14). The probe found none.
- *The far terrain standing in late*: for a strip before its stand-in is
  generated (§9.11) -- the one pixel above -- or for a finer far patch not
  generated yet, where §9.10's prefetch did not keep up. Its quads are
  sampled means over 16 to 32 blocks and can stand under what replaces
  them. On the probe's first runs one pixel; on its run of the first
  version on battery (below), all the flicker left: the strip 723 pixels
  in 39 frames, a far patch 800 to 1,300 blocks out 55 in 24, the worst
  frame 97 -- over the slow test's `SLOW_SKYLINE_PX`. The same rule there
  needs a quad's highest column -- every column of it, or a max pyramid on
  the far worker -- while it stands in: [#478](../../issues/478). On the
  Windows laptop's slow run of this version (¹²⁴) the 68 FLICKER frames left
  of main's 293 are these rows.
- *A late cover is a pop, and under dither a step.* The guarantee is land
  where the finished frame has sky, never the reverse: a box appears when
  its node is late and goes when it is replaced. Under the morph it grows
  with the finer band; with no morph drawn it stands at full rise from the
  first late frame, and goes on the frame its node starts to dissolve.
  Whether that reads worse than the flicker it replaces under
  `--transition dither` is for a play-test on a slow machine; #492's A/B
  now at least compares the two transitions with the same cover.
- *What a late frame costs a slow machine* (¹²⁴, the Windows laptop): a
  heavier p99.9 in flight toward the peak (about +6 ms; the mesh worker's
  extra pass and 9% to 19% more to upload per coarse node, not split out),
  and about 12% more arena.
- *The frames the slow flight still shows* (below: 4 of 1,200 with 2 px
  under `--transition dither`; under the morph 0 before main's water was
  merged in and 2 with 1 px after) have no cause named: they were not
  dumped and looked at.
- *The slow flights of 2026-12-14 were not quiet* (below): other builds
  shared the machine. The counts with and without the cover are far
  enough apart to stand; the work per frame and the swap lag are not
  timings to quote.
- *`SLOW_SKYLINE_PX`* (32, the slow test's bound on one frame's flicker)
  is left where it was: the far terrain's rows (#478) still count against
  it.

**Measured** (the M3; counts and correctness runs, not timings):

- *At rest nothing changes on screen.* The gate's four flights at normal
  speed show FLICKER 0 and HOLES 0 in every one (low 0 of 1,197 frames,
  high 0 of 1,194, down 0 of 886, peak 0 of 1,779; flown on the first
  version, and on the Windows laptop on this one, ¹²⁴). The goldens all
  pass, and none was made again. At rest this version draws what main
  draws: the mesh, `mesh.wgsl` and the watertight pass are main's, the
  cover list is empty, and the trees are drawn by `vs_main`.
- *At rest it was not free, and the first text here said it was* (the
  review of 2026-12-09, point 4). ¹²⁴ measured the version of 2026-12-08
  against main on the Windows laptop, quiet, on AC: GPU time +2.2% at the
  gate's ground eye and +2.4% in `--bench 64`, beyond either side's spread,
  FPS -2.2% and -3.1%; in `--bench 64` CPU 0.102 / 0.107 ms a frame against
  0.096 / 0.091, which ¹²⁴ put inside the build-to-build spread. It did
  not separate the causes. **What the resting frame did that main's does
  not was two things, and both are gone as of 2026-12-14 -- not measured
  again since: that is the lead's quiet bench.** On the GPU, the read of
  `node_late` and two more attributes at every tree vertex (now
  `vs_late`'s alone, above); nothing else a shader runs at rest differed
  from main. On the CPU, the scan for late nodes, which walked every
  resident node and asked each coarse one with a rising top its rise, a
  `hypot` each (now: level 0 passed by whole, and a coarse node passed by
  on two products and a compare where it is past its finer band's end on
  the ground plane, `late::past_reach` -- nearly all of them at rest).
  What cannot go: that scan over the coarse nodes, every frame, because
  the eye moves; 4 and 8 bytes of stride in the trees' two vertex
  buffers; and the arena's 12% (below). If the bench still shows the 2%,
  the cause is one of those three and not a shader.
- *Late, on the CPU*: `a_late_node_stands_over_all_that_replaces_it` holds
  542,342 columns under 19,160 nodes 1, 3 and 6 seconds late along the
  gate flights; the least headroom is 0.00 blocks (a column that is its
  cell's highest, under a node wholly late).
- *Late, on the GPU* (`crates/render/tests/late_cover.rs`): the level-3
  nodes of #432's steep mountain and of the hills round spawn, drawn late
  against their level-1 nodes, trees and all, looked at from above in four
  directions: 0 pixels of nothing where the finished frame has land; with
  the morph off, 7,118 (4,404 and 2,714). **With no morph drawn and the
  schedule's bands handed in** -- the frame of `--transition dither` and
  `--no-morph` -- 0 as well. One oak seen side-on reaches higher by its
  rise and lower by its drop while its node stands late, and stands as it
  was at rest (`a_late_nodes_tree_is_swept_up_and_down_and_a_resting_ones_stands_still`).
  Back at rest after standing
  late, the frame is the one drawn before anything stood late, to the
  pixel (the level-3 nodes are brought in with the morph off for that:
  brought in late, both resting frames came after a late one and a slot
  never put back to 0 looked the same in both). The arena's side of it,
  without pixels: `a_node_stands_late_only_while_it_is_late_and_its_slot_goes_back_to_rest`.
- *The slow machine's low flight on this version* (x10, the M3 on AC,
  2026-12-14, release, one run each; "without" is the same build with
  `late_rise` giving 0, which is what main draws). **Other agents' builds
  were running on the machine during all four, so these are indicative
  counts and not a measurement** -- the quiet runs are the lead's:

  | | without the cover | with it |
  |---|---:|---:|
  | the morph: FLICKER frames of 1,200 (worst px) | 226 (14) | 0 (0) |
  | the morph: frames with a hole | 221 | 0 |
  | the morph: work per frame, mean / p99 | 0.80 / 3.3 ms | 0.79 / 3.3 ms |
  | the morph: swap lag p50 | 3.5 s | 3.5 s |
  | `--transition dither`: FLICKER frames (worst px) | 268 (15) | 4 (2) |
  | `--transition dither`: frames with a hole | 267 | 4 |
  | `--transition dither`: work per frame, mean / p99 | 0.77 / 3.1 ms | 0.82 / 3.6 ms |
  | `--transition dither`: swap lag p50 | 3.6 s | 3.5 s |

  The dither row is what the review's point 1 was about: before
  2026-12-14 the cover did nothing there, and "with it" read as "without".
  The 4 frames (2 px) left under dither were not looked into: the far
  terrain's rows (above) or the frames between a cover going and its
  dissolve covering -- an open point with the others. `ARENA OVERFLOWS` 0
  in all four.

  **Those four were flown before main's water (§9.23) was merged in.**
  With it in -- other ground along the flight: the sea's level, the sealed
  caves' tops -- the two flights with the cover, once each, the same
  evening: the morph **2 FLICKER frames (1 px)**, `--transition dither`
  **4 (2 px)**, swap lag p50 3.8 and 4.0 s, `ARENA OVERFLOWS` 0. Not flown
  without the cover on that tree, and the 2 frames under the morph were
  not looked into either.
- *The slow machine's low flight on the version before 2026-12-08* (x10,
  on AC, the two builds back to back):

  | | without the cover pass | with it |
  |---|---:|---:|
  | frames in the flight's 20 s | 1,197 | 1,166 |
  | FLICKER frames (worst px) | 228 (13) | 10 (2) |
  | holes: frames | 225 | 10 |
  | work per frame, mean / p99 | 1.12 / 3.7 ms | 1.52 / 5.7 ms |
  | swap lag p50 | 3.5 s | 4.2 s |

  One run each, **of the version before 2026-12-08** (`5d55df9`: three
  instances, direct draws, the main pass's vertices), kept for the cost
  it showed while late. What was left there is the far terrain's (above):
  on the probe's run of the first version, every pixel left over was far
  terrain. On the Windows laptop (¹²⁴, the version of 2026-12-08): 293
  FLICKER frames (13 px) on main, 68 (2 px) with the cover.
- *The first version cost too much.* It drew all of a late node's top
  faces as five instances each -- 1.2 to 1.5 times the node's own
  triangles (`print_cover_geometry`; 32% to 62% of tops rise) -- with no
  face culled: on the slow flight, on battery, it drew 629 frames to the
  1,180 of the build without it, its swaps lagging 7.7 s to 4.5 s, a slow
  machine made slower while it is late. Drawing only the tops that rise,
  and of each box only the faces that face the eye, is the table above.

**Cost** (deterministic; frame times are the lead's quiet bench):

- *Memory.* A terrain vertex is 16 bytes as before and carries nothing of
  this. **88 bytes per top face that rises** -- four 16-byte corners and
  six indices, the cover's own copy -- in the arena beside the node's
  mesh: 12.6 MB at 64 chunks over the steep mountain, 9.5% on its
  meshes, and 21.9 MB more arena for the game (above; counted before only
  a column's own top rose, so both are now upper bounds, and `COLUMN_COST`
  is left at them). A tree vertex 52 to 56 bytes (`upper`), a tree instance
  16 to 24 (`sweep`: rise and drop). `node_late`: 16,384 slots of 4 bytes,
  64 KiB on the GPU and its copy on the CPU; 16 bytes for the stand-in
  trees' slot. Four more pipelines, built at startup: the cover's three and
  the trees' late one. Three `i16` a column of every resident coarse
  lattice (the cell's top, its highest and its lowest column) where there
  was one.
- *At rest*: no draw, no pipeline switch, no buffer write, and no read of
  `node_late` by any shader. On the CPU, the scan above: per resident
  coarse node two products and a compare, every frame.
- *On the mesh worker*: one maximum per cell over the columns the node's
  generation reads anyway, and one pass over the mesher's quads to copy the
  corners of the tops that rise; the trees read theirs off the same
  numbers.
- *While late*: per late node in view, one entry in the indirect buffer --
  its cover -- and every tree drawn by `vs_late`, a late node's swept; per
  frame, three
  pipeline switches and three multi-draw calls over those entries. On the
  slow flight above, as first built: 31 frames fewer in 20 seconds and 0.4
  ms more work per frame on the mean, while hundreds of nodes stand late
  at once.

### 9.26 The clip: while the box opens, the voxels are drawn only inside the far hole ([#465](../../issues/465))

**What §9.22 left.** The far hole opens behind the voxels' frontier, but a
node meshed *beyond* the frontier was drawn the frame it was uploaded -- on
ground the far terrain still drew. Two drawers of one piece of ground: a far
quad's top, sampled over 16 to 512 blocks, in front of the finer voxels
behind it. §9.22 bounded it (the frontier follows the voxels closely) and
did not remove it. `--bench reload --overlap` now counts it (below): on the
5 km jump back without this section, the far terrain stood in front of drawn
voxels of their box in **258 of 339 frames, up to 29,503 pixels of a
480 x 270 frame** (22%).

**The rule.** While the box opens after a jump and the far terrain is
drawn, *a node is drawn only if it reaches into the far hole*. Three parts,
all in `streaming.rs` but the first:

1. *The veil* (`cubara_render::Veil`, `Renderer::apply_node_updates_veiled`
   / `unveil_nodes`). A node that arrives beyond the hole
   (`streaming::veiled_on_arrival`) is uploaded as always -- at the uploads'
   own pace, nothing held back in a queue -- and left out of the draw list:
   one more condition on the one cull the node arena and the tree arena
   each have (`prepare_veiled`). The renderer keeps the set and knows no box
   (Rule 3); a node that leaves the arena leaves the set, and every mesh
   handed over says whether its node is veiled (below, "the two veils").
   A veiled node's *late cover* (§9.25) is not drawn either. It was until
   2026-12-21: the cover pass did not ask the veil, so after a jump of
   1.5 km the lids of the old box's level-3 nodes, near enough to stand
   late, hung over ground the far terrain was drawing.
2. *The veil is lifted in the call that moves the hole*
   (`NodeStreaming::voxel_box` -> `unveil`): the nodes the new hole reaches
   are drawn from the same frame the far terrain is holed there. The two
   change places in one frame; nothing is drawn twice, and nothing is drawn
   by neither.
3. *The frontier is cut back to the selection's nodes* (`cut_to_nodes`). A
   voxel mesh cannot be cut through -- its faces are merged across chunk
   lines inside a node -- so the hole's sides have to lie on node edges: the
   frontier box is moved in, side by side, until no selected node lies
   across it. The side the node sticks out through is cut first (the nodes
   beside it stick out through it too), then the cheapest, a chunk up or
   down counted as `VERTICAL_LOD_SQUASH` across. It never cuts into the hole
   as it is, so the hole still only grows. Measured against the plain
   frontier on a flat selection: under 16 chunks lost on a side, which is
   under two coarsest nodes (a level-3 node is 8 chunks wide).

*Drawn stays drawn* (§9.13): only a node of which nothing has been drawn is
veiled. A mesh replacing a drawn node's own (an edit) is not, and a node
that was drawn before the jump is not. And *nothing is veiled where no far
terrain draws* -- quality off, or none of it in sight of an eye shut in
underground (`FarStreaming::draws`, `far_in_sight`): there is nothing to
draw the ground twice, and veiling would be a hole.

**Why a veil and not a clip in the shader** (the lead's "a clip, or an
equivalent that removes the overlap at no more cost per frame"):

- *A `discard` in the voxels' fragment shader* is the literal clip. It
  takes the mesh pipeline out of early depth rejection on tile GPUs for
  every frame of the game, for the sake of seconds after a jump; the far
  terrain's join declined `discard` for the same reason
  (`cubara_render::far::join`).
- *Clip distances* need an optional wgpu feature the game does not ask for.
- *Moving vertices*, as the far terrain does, cannot cut a greedy-merged
  voxel face that crosses the line.
- The veil is a set lookup in the cull: nothing per fragment, nothing per
  vertex, and a veiled node's draws are not issued -- a frame of an opening
  box draws *less* than before. With nothing veiled (every other frame) it
  is one test of an empty set per node in the frustum.

**What it costs in looks.** Ground beyond the frontier is the far
terrain's until the frontier passes it, where §9.22 showed voxels as they
arrived. On the 5 km jump at most ~1,300 nodes waited behind the veil at
once; the box settled as before (about 5.6 s on the Windows laptop, test
output, not a benchmark).

**The probe** (#465's done-when 4; `reload::probe_overlap`,
`far_in_front`). `--bench reload --overlap` draws each frame twice more,
with the renderer's uploads and slides held and the trees off: once as it
is and once without the far terrain. A pixel counts when the voxels' depth
is finite, the point it shows lies inside the box the voxels want, and the
far terrain is nearer by more than a thousandth of the distance and a
twentieth of a block (`IN_FRONT`: flat ground drawn by both in one plane is
not one in front of the other). The box is convex and the eye is in it, so
whatever the far terrain draws in front of such a point it draws inside the
box. The flag is off by default: the two extra draws and read-backs are not
in the timings of a plain `--bench reload`, which stay comparable with
main's. The `OVERLAP:` line gives the frames, the most pixels, when the
last was, and the most nodes veiled.

It also sizes **the opening's last step** (`ReloadReport::last_step`,
`changed_pixels`): the frame that hands the rest of the box over at once.
On the 5 km jump it changed 1,660 pixels, 1.94% of the 85,483 of land,
where an earlier frame of the same opening changed 15 to 20 thousand: the
last step is not the large one.

**Measured, and what is left.** 480 x 270, the Windows laptop (RTX 4060),
release, from `reload::tests` -- counts of pixels, not timings:

| 5 km jump back | frames with the far terrain in front | most pixels in one |
|---|---|---|
| without the veil (`veiled_on_arrival` off) | 258 of 339 | 29,503 |
| this section, about half the runs | 0 of ~340 | 0 |
| this section, the other half | 7 to 35 of ~340, the last at 3.7 to 3.9 s | 23 or 143 |
| after the box has opened, every run | 0 | 0 |
| control: the settled frame with the far hole taken away | -- | 676 |

- *What is left is the far terrain's, not the voxels'.* The far terrain
  gives way a quad at a time (`cubara_render::far::place`), and a wall is
  the hole's when the middle of it is (`wall_in_hole`). The settled box has
  its sides on the lines of every quad drawn beside it. A box that opens
  has them where the voxels have got to -- and after a jump the far terrain
  near the eye is still partly what it drew for an eye 5 km away: in the
  runs with overlap, patches of level 7 and 9 (quads of 128 and 512
  blocks) were still drawn over the hole at 3.8 s, waiting for all of
  their finer replacements. A wall of such a quad that the hole's side runs
  through stands whole, inside the hole, in front of the voxels there
  (seen: a wall in the plane z = 0 at x 290 to 300, the side at x = 320;
  one in z = 192 with the side at x = 224). Whether a run has it depends
  on how soon the far workers get to those patches.
- *Tried, not kept: the frontier cut back to the far terrain's quad
  lines* (a `cut_to_far` beside `cut_to_nodes`, the drawn patches of quads
  wider than a chunk passed in). It removes those walls and makes the
  voxels wait for the far terrain where it is coarse, and it left overlap
  in four runs of five: 14 pixels at a side that *was* on the lines of a
  level-7 patch, and 995 in one run. What draws there was not found. So the
  remainder needs the far join looked at with coarse quads beside a small
  hole -- or the far terrain near the eye replaced sooner after a jump --
  and neither is this section.
- *The test held a bound, not zero* (`reload::tests::OVERLAP_LEFT`, 1,000
  pixels in a frame, between the 143 seen and the 29,503 without; and zero
  once the box has opened). A test asserting zero would have failed every
  second run for a reason this section does not remove. The bound is gone
  since the rows of cut quads are drawn (below, with the runs that took
  it); "zero once the box has opened" is still asserted.
- *A node across the hole that reaches into it is drawn whole*
  (`reaches`): the selection changed under an opening hole, the eye having
  crossed a chunk. Its part beyond the hole overlaps the far terrain as
  before. Not seen in the standing-eye runs; not measured in flight.
- *The frontier lags by up to two coarsest nodes* (under 16 chunks) where
  the cut moved it in, so the hole reaches a given piece of ground a little
  later than in §9.22.
- *Per-frame cost is not measured here*: the lead's quiet runs, main
  against this, with and without `--overlap`.

**After the lead's bench of `03f457a`** (2026-12-08, the PR's comment;
1080p, A F F A against main `cef14d7`). Four findings, and what was done
about each. None of what follows was benched again here: the reasons are
from the code, and the lead's next runs decide.

1. *20 km: 9 of 558 frames outside-in in one run of two; main 0 in both.*
   A nearer band holed while a farther one is drawn means ground neither
   drew. With the veil the voxels beyond the hole are not drawn, so there
   the far terrain alone has to be the ground -- and where the hole's side
   runs through one of its quads it is not: the quad's corners inside the
   hole are moved as for a quad in the hole (`far::place`), which takes
   the part of it outside the hole with them. Main drew the voxels there
   and never showed it. The longer the jump the coarser the patches the
   far terrain still has near the eye, which is why 20 km shows it and
   5 km did not. **The rule added:** *a node over a far quad that the
   hole's side runs through is not veiled* (`streaming::cut_quads`,
   `over_cut_quad`; the drawn patches of quads wider than a chunk come from
   `FarStreaming::coarse_quads`, asked for only while a box opens). On that
   row of quads the voxels are drawn as on main -- the overlap of §9.22,
   there only -- and a veiled node the row comes to lie under is unveiled
   in the same call that moves the hole. This was the cause *argued*, not
   seen, when it was written; it is tested now, and the runs are below.
   (One functional run of an earlier
   form -- nothing veiled within the widest cut quad's width all round the
   hole -- had 0 of 283 frames outside-in at 20 km and overlap in 94 of
   them, up to 91,347 pixels of 1,371,653 of land; that form unveiled far
   more than the cut rows and was narrowed to this one.)
2. *2 km: overlap in 302 of 304 frames, up to 488,654 pixels (36% of the
   land), and no node ever veiled.* A 2 km jump is not an opening: the
   voxels' box is 2,176 blocks wide, so the old box and the new overlap,
   `far_hole_starts_over` is false and the hand-over is a strip's
   (`next_far_hole`, §9.11) -- the far hole stays the 176-block sliver the
   two boxes share until all of the new box is drawn. The veil is only for
   an opening (`far_opening`), so it never engaged, and this branch draws
   those frames as main does. But it is not §9.11's strip either: that
   stand-in is level 3's cells over a strip one node deep, generated ahead
   and drawn *behind* the voxels (`STANDIN_BEHIND`). Here the "strip" is
   nearly the whole box with the camera in the middle of it; its patches
   are not generated, so the far terrain draws it at its own quads, not
   behind anything, while the voxels load in from the camera. **Not fixed
   here.** The rule that would cover it: a jump whose kept part does not
   hold the camera opens from the camera like a jump that keeps nothing
   (frontier and veil), the kept sliver's drawn nodes staying drawn. That
   changes what #466's rules and the 1.5 km tests measure and needs its own
   runs; it is the first thing left of #465.
3. *20 km: 3 frames of overlap after the box had opened.* Once it has
   opened nothing is veiled and the hole is the settled box, so this is
   the far terrain's alone and main's as well: the box's sides are on
   128-block lines, and the patches a 20 km jump leaves near the eye have
   quads of 512 and more for the first seconds. A wall of one that a side
   runs through stands in the box until its finer replacements arrive.
   The 5 km GPU test still holds zero there; at 20 km it is not zero and
   this section does not make it so.
4. *2 km: the longest frame 25.4 / 30.3 ms against 16.9 / 16.4 ms.* Not
   explained. At 2 km no box opens, so of this section only a lookup in an
   empty set per node in the cull and one `far_in_sight` more per frame
   run; neither is milliseconds. A maximum of one frame in two runs; the
   `STALL:` line's phases of the worst frames would say where it went.

**The two veils are kept one** (the review of #510, its first finding).
The streamer forgets a node it lets go, and the renderer's veil forgets one
only when it is gone from the arena. A node can be back before it has gone:
a newer upload takes the place of its queued drop (`uploads`, newest wins),
or it is handed over again while it slides out (`Fades::arrive` undoes the
leave) -- and the drop never comes. Veiled before, it stayed veiled in the
renderer while the streamer drew it: uploaded, never drawn, a hole once the
far terrain had given way there. So **the veil of a node is what its latest
mesh said**: a mesh is handed over with `Renderer::apply_node_updates_veiled`,
which veils its node or takes it out from behind the veil as the caller
says, every time (`Veil::arrive`). There is no handing a mesh over without
saying which -- `apply_node_updates` is the same call with nothing veiled --
and no call that only veils. (`11b2cae` said it from the streamer, in a
`veil_orders` of its own; the rule is the renderer's hand-over now, where
the two paths it guards are, and where a test can reach them.)

**Nothing is remembered between frames but the veiled nodes** (the
review's second finding). `unveil` kept the hole it had last looked through
its veiled nodes for, to skip the frames the hole had not moved -- and
recorded nothing in a frame with no node veiled. A hole stepping onto the
very box an earlier opening had stopped at was then taken for one already
looked through. The game's frame could not get there (a mesh that arrives
is in the upload queue that frame, and nothing opens while one is), which
was one rule holding up another; the skip is gone. Every veiled node is
looked at in every frame there is one -- a ring's nodes at most, for the
seconds a box opens -- and the far terrain's cut quads are worked out for
the hole in every frame of an opening (`NodeStreaming::open_box`), veiled
nodes or none, so the next mesh to arrive is judged by this frame's.

**The cause of the 20 km frames, tested** (finding 1 of the lead's bench,
above, was argued). `streaming::tests::the_cut_quads_are_the_far_quads_the_join_gives_up_outside_the_hole`
puts a flat patch of 8-chunk quads through the join's own rule
(`cubara_render::far::place`) for boxes with their sides on quad lines and
off them: a quad with ground outside the box has a corner moved -- folded
onto the box's side or sent out of sight, taking the quad's part outside
the box with it -- exactly when `cut_quads` names it. A box thinner than a
quad moves no corner; its quad is named all the same, which costs the
overlap there and never a hole.

**Measured on the Mac (M3), 2026-12-14.** Release, 1080p, `--bench
reload`, one run each on a machine doing other work: counts, not timings.
Main is `e35394b`. "No cut rows" and "no veil" are this branch with one
line broken on purpose (`cut_quads` naming nothing; `veiled_on_arrival`
false), to have the probe on this section as it was before the rows, and
on what main draws. The last two columns are from the runs with
`--overlap`, whose frames are fewer:

| jump back | binary | frames outside-in | settled | the far terrain in front of drawn voxels: frames, most pixels (of the 1,371,653 of land) | most nodes veiled |
|---|---|---|---|---|---|
| 20 km | main | 0 of 355 | 5.94 s | no probe | -- |
| | this | 0 of 349 | 5.83 s | 153 of 235, 280,779 (20.5%) | 488 |
| | no cut rows | 0 of 356 | 5.96 s | 27 of 254, 37 | 1,424 |
| | no veil | -- | -- | 158 of 226, 574,040 (41.9%) | 0 |
| 5 km | main | 0 of 340 | 5.78 s | no probe | -- |
| | this | 0 of 342 | 5.78 s | 126 of 239, 21,538 (1.6%) | 1,071 |
| | no cut rows | -- | -- | 0 of 251, 0 | 1,382 |
| | no veil | -- | -- | 155 of 222, 585,241 (42.7%) | 0 |
| 2 km | main | 0 of 446 | 7.53 s | no probe | -- |
| | this | 0 of 446 | 7.54 s | 384 of 386, 254,345 (18.5%) | 0 |
| 1.5 km | main | 0 of 426 | 7.19 s | no probe | -- |
| | this | 0 of 436 | 7.36 s | not probed | -- |

No run had a frame of overlap after the box had opened, and none of the
probed runs a frame outside-in. The four gate flights on this branch (low,
high, down, toward a mountain): HOLES 0 of 1,200, 1,200, 900 and 1,799
frames, FLICKER 0 in each.

- *The rows of cut quads cost most of what the veil gains at 20 km, and
  some of it at 5 km.* Against what main draws the worst frame of these
  runs has 96% less of the far terrain in front of the voxels at 5 km and
  51% less at 20 km; without the rows it had none at 5 km and 37 pixels
  at 20 km.
  After a 20 km jump the far terrain near the eye is quads of 512 blocks
  and more for the first seconds, a row of them is most of the box, and
  every node over it is drawn as on main.
- *What the rows buy was not seen here.* The 9 frames outside-in of the
  lead's bench (one run of two, 20 km, `03f457a`) did not come back in the
  three runs without the rows above. What is shown is the mechanism
  (`the_cut_quads_are_the_far_quads_the_join_gives_up_outside_the_hole`):
  without the rows that ground is drawn by nobody for as long as the side
  stays in the quad, and whether a frame shows it is a matter of timing.
  The rows are kept for that reason: a hole that depends on loading speed
  is the one thing #465 is about, and the overlap is never more than
  main's.
- *The test's bound went with them* (`reload::tests`, the 5 km jump at
  480 x 270; the far quads beside the box are sized by the screen's
  rows). With the rows the most pixels in a frame were 331 in a debug
  run, 1,705, 1,705, 7,893, 14,650 and 14,650 in five release runs, and
  1,705 on the slow machine (release; 0 of 6,638 frames outside-in). With
  nothing veiled: 17,656 (debug, here) and 29,503 (release, the Windows
  laptop).
  The bound of 1,000 -- chosen when the most seen was 143 -- failed every
  release run, and no bound under what nothing veiled gives holds: a row
  can be all of the box. The test prints the count now and asserts what
  holds by construction: no frame of it once the box has opened, and
  nodes did wait behind the veil. That the veil hides and shows what it
  should is the unit tests' and the renderer's GPU tests'.

**What stays open** (for #465, after this section):

1. *A jump of 1.1 to 2.2 km is not an opening* (finding 2 of the lead's
   bench). The far hole is one box; the sliver the old box and the new one
   share does not hold the camera, the hole stays that sliver until all of
   the new box is drawn, nothing is veiled, and the far terrain stands in
   front of the voxels over nearly the whole box while they load -- as on
   main. Three ways, and it is a decision: (a) open from the camera with
   frontier and veil and give the sliver back to the far terrain, whose
   nodes stay drawn over ground the far terrain then has to generate and
   draws under them -- overlap in the sliver, 900 blocks and more from the
   eye, until the frontier gets there; it changes what #466's rules and the
   1.5 km tests measure. (b) Two holes, the sliver and the frontier box:
   the far join, its shader and `far::place` for a list of boxes. (c) Leave
   it. Recommended: (a), as a change of its own with the 1.5 km and 2 km
   runs before and after.
2. *The overlap left while the box opens* is on the rows of far quads a
   side of the hole runs through: there the voxels are drawn beyond the
   hole, as on main, because the far terrain does not draw that ground --
   up to a fifth of the land in a frame at 20 km (the table). Removing it
   means no quad is cut: the far terrain giving way only on quads that lie
   in the hole whole (its join, `far::place` and `far.wgsl`, or the hole
   it is handed cut back to its quad lines -- the `cut_to_far` tried above,
   which left 14 to 995 pixels of a 480 x 270 frame that were not
   explained and makes the hole wait where the far terrain is coarse), or
   its coarse patches near the eye replaced sooner after a jump. A change
   of the far join, with its own tests; not this section. Taking the rows
   out instead gives the clip back whole and the hole with it, which is
   the owner's to weigh, not an engineering default.
3. *Overlap after the box has opened, at 20 km* (finding 3): the far
   terrain's alone, and main's as well.
4. *Ground that crosses the hole's floor or ceiling.* The cut quads are
   worked out for the hole's four sides across the ground. A far quad inside
   the hole's footprint whose ground crosses its floor or ceiling has
   corners in the hole and corners out of it in the same way, and the nodes
   over or under the hole there are veiled. Not measured.
5. *A node across the hole that reaches into it is drawn whole* (above).
6. *Timings*: the lead's quiet runs.

**Tests.** `cubara_render::veil::tests::a_veiled_node_is_hidden_until_it_is_unveiled_or_gone`
and `a_mesh_handed_over_says_whether_its_node_is_veiled`; on the GPU
`offscreen::a_veiled_node_is_uploaded_and_not_drawn_until_it_is_unveiled`,
`a_veiled_node_back_before_its_drop_applied_is_drawn` and
`a_veiled_node_back_while_it_slides_out_is_drawn` (the two paths of the
review's first finding), and through the streamer's own hand-overs
`streaming::tests::a_node_let_go_while_veiled_and_back_before_it_was_dropped_is_drawn`.
`streaming::tests::the_frontier_is_cut_back_until_no_node_lies_across_it`,
`while_the_box_opens_a_node_beyond_the_hole_waits_behind_the_veil`,
`the_hole_reaching_a_veiled_node_draws_it_whatever_an_earlier_opening_stopped_at`,
`no_node_is_veiled_over_a_far_quad_the_holes_side_runs_through`,
`over_a_far_quad_the_holes_side_runs_through_the_voxels_are_drawn`,
`the_cut_quads_are_the_far_quads_the_join_gives_up_outside_the_hole`, and
`the_frontier_stops_at_the_nearest_node_seen_and_not_drawn` (the streamer's
frontier, cut). The probe: `reload::tests::the_probe_counts_the_far_terrain_in_front_of_a_voxel_of_the_box`,
`a_pixels_depth_is_placed_in_the_world`, `a_changed_pixel_is_one_off_by_more_than_the_tolerance`,
`the_report_counts_the_overlap_and_sizes_the_last_step`, and
`a_runs_bands_are_read_from_the_rings_it_streams_with` (the bands and the
probe's box by the rings a run streams with, `--ring-schedule`; the box is
the same for every schedule the flag accepts, the bands were not). On the
GPU, the 5 km jump of §9.22
(`a_jump_back_never_shows_a_farther_band_behind_a_hole`) now probes every
frame and holds: no overlap once the box has opened, nodes did wait
behind the veil (how much overlaps while it opens is printed), the last
step is sized, and the probe's control sees at least 100 pixels with the
far hole taken away.

### 9.27 Water is drawn: one translucent draw, and the view under water (block 3.1c, [#341](../../issues/341))

**What is built.** The mesher gives every node a second mesh, its water
(`NodeMesh { opaque, water }`); the renderer keeps all of it in one
`WaterArena` and draws it with one direct `draw_indexed` after everything
opaque; `water.wgsl` blends it over what is behind it; and a frame whose eye
is in water is hazed as water hazes and tinted. Until this block a sea was a
dry basin on screen (§9.23).

**The mesher** (decisions 1 and 2; `crates/voxel/src/voxel.rs`). One pass,
two outputs: the slice masks of `greedy_mesh_morph` are built once and each
pair of cells gives the opaque mask a face, the water mask a face, or
neither. A water face stands between a water cell and a cell that is neither
water nor solid; between water and stone the face is the stone's, as before;
between water and water there is none. The opaque mesh is byte for byte what
it was (`r1a_refactor_is_byte_identical_to_pre_refactor_main`).

- *The surface.* Where the cell above a water cell is not water, its top
  face and the upper edge of its side faces are drawn
  `WATER_SURFACE_DROP_16THS = 2` sixteenths of a block lower. The drop is in
  the vertex (word 2 bits 20–23, §5's table) and in the merge key, so two
  faces with different drops never merge; it is in blocks whatever the
  node's cell is, so a coarse node's sea is where the fine one's is.
- *At a node's border* the mesher asks what the cell outside is to the water
  inside: `Beside { Open, Water, Solid }`, answered by the same
  `NeighbourBlocks` that answers "is it solid" for the opaque faces. A face
  belongs to the node that holds the water cell, so a sea is drawn once
  across its nodes and never twice along a seam
  (`a_sea_is_drawn_once_across_its_nodes`, an oracle over generated nodes of
  levels 0–3). The neighbour is taken to be of the node's own level: where
  two levels meet at a shore a thin strip of a side face may be missing or
  extra. Not measured; listed under what is open.
- *A coarse node's water is on that node's own cells*, as wide as its
  blocks' are and on block rows, with its vertices in blocks: the column
  record carries the water's top to the block (§2, §9.23), so a coarse
  node's surface is at the height a fine node's is and does not move when a
  level swaps. Its shore moves by a cell, as the ground's does.

**One draw, not sorted** (decision 3; `crates/render/src/water.rs`).
Every node's water is in one vertex and one index buffer. A vertex finds its
node's origin by the `node_index` it carries, as a block's does, so the
indices are written already offset by where their node's vertices are and
the frame draws the used range of them directly: no draw per node, no
indirect draw (the D3D12 rule in `check-architecture.sh` stays without an
exception). What is not drawn is not left out of the range but written as
zeros -- three times vertex 0, a triangle with no area. `PHASE1_ARCHITECTURE.md`
§11 said "sorted back-to-front"; it is amended there, with the reason. No
frustum cull: the GPU clips.

*Amended by `WATER_FLOW.md` step L1 (D18): water that stands is drawn first,
then the tops of water that runs, then its sides.* The pass writes no depth, so of two
water faces over one pixel the later draw is on top, and since the opacity
grows with the way through the water (below) a deep sea is opaque: a fall in
front of it, or a river's top where one sees the pool below the fall through
it, would be gone wherever the sea's node came later in the buffer, and which
of the two comes later is the order the nodes streamed in. The index buffer
is therefore three regions (`IndexRegions`): a quarter of the buffer for
water that stands, and the rest for the tops and the sides of what runs,
growing toward each other. What stands is one direct `draw_indexed`, the
sides are one, and the tops are one a node, from the lowest up: of two tops
seen from above the higher is the nearer. Water that runs is drawn from its
outside only, by a pipeline that culls its back faces: a face seen from
inside is behind the one it is seen through. For an eye in the water no face
is culled. Water that stands keeps the order it had, walls and all, so a
world where nothing runs is drawn as it was, in one draw. Two falls' sides
over one pixel are still unsorted (W1 there).

*Amended by `WATER_FLOW.md` steps L2 and L8 (D15): water that runs.* A water
vertex also carries how its water runs (§5's table): the way, one of eight
over the ground, down, or out from a fall's foot; one of four speeds; and,
corner by corner, how much it runs, foams and thins out. `FrameUniform::water.z`
is a clock, the caller's own seconds on screen (`WaterView::clock`), started
again every 256, where no tile is halfway at any speed. What runs has a
pipeline of its own (`vs_runs`, `fs_runs`), so a screen of sea pays for none of
it. It reads one tile of four patterns, 8 x 8 blocks and made at start
(`flow_tile.rs`), twice, at two speeds. Where a point lies on the tile follows
from its place in the world and the clock, on tops and on walls by one rule, so
cells that run one way show one pattern and it runs on over an edge; foam lies
where the pattern and the corner's foam together pass one. A side of falling
water takes an opacity of its own in place of the way through to the bed. How
far the water has run is worked out in the vertex stage; the fragment stage
reads no uniform. Water that stands is drawn as it was, to the byte. The faces
of every block that flows or falls are laid by `crates/voxel/src/stream.rs`; a
generated river still stands until step L4. How it looks is
`cubara_voxel::WaterLook`, and `--water-look` sets a field of it for one run.

The arena has its own origins buffer, not the chunk arena's: a node of
nothing but water (the sea's surface over a bed that is another node's) has
no slot there, and a node sliding into place (§9.17) lowers its blocks'
origin, which the sea must not follow.

**Which water is drawn while a swap is on its way.** Not in the issue, and
forced by §9.13: what is drawn stays drawn until what replaces it is drawn,
so a node and its replacement are resident together for some frames. For
blocks that is two nearly identical opaque surfaces. For water it is the sea
drawn twice, a patch 88% opaque where it should be 65%, appearing and
clearing with every swap. So the arena keeps one rule (`Cover`): **a node's
water is drawn unless a coarser node over it is resident with water of its
own.** While a coarse node is held and its finer replacements arrive, the
coarse water is the one drawn; the frame the coarse node leaves, all the
finer water shows at once. The other way round, the coarse node's water
shows the frame it arrives and the finer nodes' is hidden from then on.
Hidden is zeros in the index buffer, as freed is. The renderer does not know
what a level is (Rule 3): the caller names a node's ancestors with its water
(`WaterMesh::coarser`). Water does not slide and does not dissolve; the
sink frees it the moment the node is asked to leave.

**The pipeline and the shader** (decision 4). `vertex_decode.wgsl` holds
what every shader reads alike of a packed vertex and is prepended to
`mesh.wgsl` and `water.wgsl` both (`haze.rs`). The water pipeline is built in
`scene.rs` from the mesh pipeline's own constants (`water::pipeline_constants`:
the same light, fog and viewport, less the AO floor, plus the water's texture
layer and `WATER_ALPHA`), rebuilt wherever that one is and landed with it.
Alpha blend, depth test on, depth write off, no cull. Encoded after
everything that writes depth -- the voxels, the trees, the far terrain, the
figures, the outline -- so water never hides what is in front of it and a
figure behind it is seen through it. The fragment stage reads no uniform.

- *Alpha.* `WATER_ALPHA = 0.65` up to half the far terrain's join distance,
  rising linearly to 1 at the join (the voxels' edge, 1,024 blocks at radius
  64), per vertex: `FrameUniform.water`, which the frame's caller fills
  (`WaterView::join`; the ring schedule is the app's). With no far terrain
  there is no join and the water is 0.65 at any distance.
- *Amended 2026-12-16: the opacity grows with the way through the water.*
  A sea thousands of blocks deep showed what lies behind its surface at 35%
  (the sky through the deep, the shaded wall of the far water at the box's
  edge). The fragment stage now reads the scene's depth: the water is drawn
  in a pass of its own after the opaque one, the depth attached read-only and
  bound as a texture (`water.wgsl` group 3; `Depth32Float`, reversed-Z, one
  sample). The way through is the view depth behind the fragment less the
  fragment's, along the ray, and `alpha = WATER_ALPHA + (1 - WATER_ALPHA) *
  min(path / UNDER_WATER_SIGHT, 1)` (`water::path_alpha`): today's at a path
  of 0, whole from 48 blocks, the distance one sees under water (one
  constant). Nothing behind is the far plane, so a whole way. The result is
  the larger of that and the join's rule above, which stays: it is what
  makes a *shallow* sea far from the eye opaque, so neither is redundant.
  Seen from under water what is behind the surface is air, so the way says
  nothing and the surface keeps today's alpha alone (`alpha_through` with
  no path). A frame with no water in view has no water pass: nothing is
  bound, loaded or stored for it; a frame with water costs one more pass
  (colour loaded and stored once more, depth loaded read-only).
- *No crack seal.* `mesh.wgsl` pushes every corner out of its quad by 0.06
  px to close a greedy mesh's T-junctions. `water.wgsl` does not: sealed
  quads overlap, and where two translucent quads overlap the water is drawn
  twice, a darker dotted line along every seam. What a T-junction can lose
  here is one pixel of water over the bed, not a pixel of sky.

**Under water** (decision 5). The app asks the world whether the eye is
under water (`eye_under_water`: the eye's cell is water, and the eye is
below the lowered surface or has water above it -- without the second half
the view from within would begin an eighth of a block before the eye went
through the surface it sees). `encode_scene` then writes the under-water
haze over the uniform's haze and draws one tint triangle over the whole
frame, last (`tint.wgsl`). *Amended 2026-12-15 (the owner chose the look
from images; decision 7):* the haze is **per fragment** while the eye is in
water, because per vertex a merged quad wider than the sight distance took
its far corners' haze and the bed under the eye was gone. A second set of
pipelines (`mesh_uw`, `water_uw`, and the dissolve's two) is built beside
the first and chosen **once a frame** by whether the eye is in water; an
eye in air draws with the pipelines it always did and pays nothing
(`under_water_pipelines` in `Encoded`, asserted by
`the_view_is_the_airs_again_once_the_eye_is_out_of_the_water`). The haze is
uniform with height (`1 - exp(-density * radial distance)`, the radial
distance the fragment stage already has) and leaves
`UNDER_WATER_REMAINDER = 1/256` of a thing at `UNDER_WATER_SIGHT = 48`
blocks (24 in the first build). Its **colour** goes from
`UNDER_WATER_SURFACE_COLOUR` to `UNDER_WATER_DEEP_COLOUR` with the depth of
the eye under the surface (`UNDER_WATER_DEPTH_SCALE` = 6 blocks;
`eye_water_depth` reads it from the world's blocks, continuous in the eye's
position), and **everything fades into that colour**: the two per-fragment
pipelines by `haze.wgsl`'s constants, the far terrain, trees, cover and
figures through the frame uniform's `fog_color` (replaced by the water's
haze colour for the frame), and the sky through the clear colour -- so no
ridge stands against a lighter sky at distance
(`the_far_ground_under_water_ends_in_the_haze_colour`,
`the_sky_under_water_is_the_haze_colour`). The colours, the scales and the
sight are chosen, not derived (as is `UNDER_WATER_TINT`); the cover pass
hazes per fragment already and needed no variant. A frame whose fog moves
(#491) drops that term under water: the slot that carries it carries the
depth instead.

**Pinned by.** Each of these was seen red with the defect it is for put in
(the PR's table).

- *The mesher* (`crates/voxel`, no GPU): which faces water has and has not,
  the drop on the surface and the sides' upper edge, the merge key, the
  node's border in both directions, a coarse lattice;
  `a_sea_is_drawn_once_across_its_nodes` over generated nodes of four levels.
- *The arena's bookkeeping* (`water.rs`, no GPU): indices offset by their
  node's vertices, a freed allocation zeros, the three cases of the
  coarser-node rule, a full arena's refusal; the alpha by distance and the
  haze's density as the functions the shader mirrors; that the shader
  declares exactly the constants its pipeline is given.
- *On a GPU* (`tests/mesh_arena_integration.rs`, the window's own renderer):
  `a_freed_water_allocation_draws_no_pixels`,
  `the_sea_is_drawn_once_while_a_node_and_a_coarser_one_are_both_resident`,
  `a_nodes_water_comes_and_goes_with_its_blocks`,
  `the_ground_hides_the_water_behind_it`,
  `the_water_is_drawn_lower_by_its_drop`,
  `the_water_is_opaque_by_the_join_on_screen`.
- *Goldens* (`tests/golden.rs`): `the_seabed_shows_through_shallow_water`,
  `the_water_surface_seen_from_below`, `the_screen_is_tinted_under_water`,
  `the_lakes_from_the_hill_eye`. The first three also assert what they are
  named for without the reference image.
- *The app*: `the_eye_is_under_water_below_the_surface_it_sees`,
  `a_nodes_water_names_every_coarser_node_over_it`.

**What is open.**

- The far terrain drew no water when this landed: beyond the join a lake
  was its bed. It does since [#342](../../issues/342), §9.29.
- Water takes no part in the distance morph (§9.6): where the ground under a
  shore moves with the morph, the water's edge does not move with it.
- `WaterArena::VERTICES` and `INDICES` are chosen, not derived from the
  selection as the chunk arena's are (§10): 1,048,576 and half as many again,
  16 MiB and 6 MiB, twice what the largest flood measured on a prototype
  needs (`WATER_FLOW.md` §8). An insert past them is refused, counted
  (`WaterUsage::refused`) and warned about, and **the node keeps the water it
  had** (since step L1; before it, a sea re-meshed in a full arena was gone).
  Not yet measured against a sea-wide view.
- The neighbour across a node's border is taken at the node's own level
  (above).
- The mesher's faces between water and a solid block are the block's, with
  the block's own ambient occlusion and no account of the water over them:
  a bed is lit as dry ground is.

### 9.28 A far patch standing in stands on its envelope (#478)

**What was left of the slow machine's flicker** (§9.23, #478's table of
2026-12-02): the far terrain drawn in place of something finer that is
late. Two cases, one shape:

- *The strip before its stand-in exists.* The voxels' box has moved and the
  level-3 patches of §9.11 are not all generated: the far terrain draws
  the strip with its own quads of 16 to 32, sampled means, where the
  finished frame has level 3's cells.
- *A far patch drawn for its finer ones.* The selection wants a patch
  split, the finer patches are not generated, and #262's rule keeps the
  coarser one drawn (`draw_set`).

Holding the box (option 2) was measured and refuted in the issue: the same
quads draw the same strip on the same frames. What is drawn has to change.

**The rule** is §9.23's, for far quads: **a far quad standing in is drawn
at its envelope, never lower than what replaces it.** At rest a quad stands
at `quad_top` as before -- the mean stays the resting rule.

**The envelope** (`far::quad_envelope`, the one place): the highest column
top among the columns the *next finer level's* quads over the quad are
judged on, and never under the quad's own top. A finer quad's top is a mean
of its sample columns or of a half of them (`top_over_by`), so it is at
most its highest sample; the four finer quads' sample grids together are
one grid of twice the count over the coarser quad (`WorldGen::sampling`:
the same spacing from the same lead), and that grid is what the envelope
reads (`envelope_samples`).

| quad | reads | holds against |
|---|---|---|
| 16 (level 4) | every column, 256: it is `WorldGen::cell_envelope` | everything finer: level 3's cells, those cells standing late (§9.23), level 0 |
| 32 and wider | 8 x 8 columns, 64 | the next finer far level, which is what replaces it |

**Weighed and not taken.**

- *Every column of every quad* (q^2 heights): the only number that holds
  against every finer level. 1,024 a quad at 32 and four times that per
  level: 1.05 M column tops for a level-5 patch, 4.2 M at level 6, where a
  patch reads some 10^5 heights today (counted from the sample counts, not
  timed). Not affordable on the far workers above quads of 16.
- *A max pyramid carried up from the finest patches' cells.* The same
  columns read once, but only where the finest patches under a quad are
  already generated -- and a patch stands in exactly when the finer ground
  under it is *not* generated. A pyramid that is there when it is needed
  costs what every column does; one that is cheap is missing when the
  stand-in is drawn.
- *A bound from the generator's slope* over the sample spacing: cheap, but
  not tight -- towers of many blocks on gentle ground for as long as the
  patch stands in.
- *A second height per vertex and a lift in `far.wgsl`* (the cover pass's
  shape): bytes on every far vertex and a branch in the shader at rest.
  Not needed: see below.

**How it is drawn: the patch meshed again, by the one mesher.** The
envelope is **not** worked out with the tops: measured, it is 30% of a
patch's generation at quads of 32 and wider and 50% at quads of 16 -- as
much as all the rest (the `envelope_cost_report`: 5 to 22 ms on the M3
against 11 to 36 ms for the rest), for something a resting patch never reads. A far worker works it out
(`far::envelope_of`, a job of its own, taken before any patch) for a drawn
patch that is to stand in, and hands it over beside the tops
(`PatchHeights::envelope`, 1,024 numbers a patch, empty until then). It is
asked for **when finer patches are asked for under a drawn patch** (the
selection's request or the prefetch's, `FarStreaming::update_lapped`), so
that it is there when the selection stops wanting the patch and
`stands_in` says so; a patch that finds itself standing in without it asks
then (the strip), and rests until it arrives. The first version asked only
then: the slow flight read 2 FLICKER frames (1 px), the envelope's job
being the wait. When a drawn patch begins to stand in, the main
thread meshes it with the standing-in quads on their envelope
(`PatchHeights::faces_standing_in` -- `far::mesh` over other tops) and
uploads that in place of the resting upload, old slot freed in the same
frame; when it stops, the resting upload goes back
(`FarStreaming::restand`). A wall wherever two tops differ, as tall as the
step, so the raised patch is closed exactly as a resting one is. The apron
stays the neighbours' *resting* tops: a wall on the patch's edge goes down
to the neighbour's resting quad, which closes the step whether or not the
neighbour stands in too.

Which patch stands in, and which of its quads, is `far_streaming::stands_in`
(the one place): a drawn patch the selection does not want, with a wanted
patch under it, stands in whole (`StandsIn::Finer`; any other unwanted
patch rests -- the finer side of a late merge, or one leaving); while the far
terrain is holed at the box the voxels draw and they want another
(`far_stand`'s second arm), a patch with ground in the strip stands in with
its quads there (`StandsIn::Strip`).

**Only the far terrain's own ground, and a strip's, is raised** (2026-12-16;
`StandsIn::raises`, `a_strip`). The first version took the box opening after
a jump (§9.22) for a strip, and raised every quad of a patch drawn for its
finer ones, the voxels' ground included. The second was a hole. Inside the
hole's sides the shader leaves a quad to the voxels by the height of its top
(`far::join`: between the box's floor and its ceiling), and the box opens
half as high as wide: a quad whose ground lies under the floor is the far
terrain's to draw, and raised over the floor it was left to voxels that were
not there. One saw through the ground near the camera: 3 to 6% of level 0's
band for one to two seconds after a jump of 5 km and back, in 11 of 17 runs
of `--bench reload --away 5000` (main: 0 of 4). The bench found it, no test
did. Now:

- *An opening is no strip.* After a jump nothing has been drawn from this
  eye that a lower quad could take away, so over the voxels' box the far
  terrain rests while it opens, as on main.
- *A patch drawn for its finer ones raises its quads outside the voxels' box*,
  and in it only a strip's. Which quad is whose is asked of the quad's
  middle, as the shader asks it.
- *The budget below is for patches that start.* One that stands in already
  and is to with other quads -- the box moved -- is meshed again in that
  frame: what it raises may not wait to leave the hole.

Measured on the M3 with it: 8 runs of the 5 km jump, 0 frames outside-in
and no hole in level 0's band in each; a jump of 1.5 km and one of 20 km, 0.
The slow-machine flight (x10, below) still reads 0 FLICKER frames, 0 frames
with a hole and 0 stale ones.

**What it costs.**

- *On the GPU at rest: nothing.* No vertex byte, no shader line, no
  pipeline, no draw: `far.wgsl`, `FarFace` and the renderer are untouched.
  A resting patch's upload is the worker's, byte for byte.
- *On the main thread at rest: nothing.* `restand` compares what it
  reads -- the selection's version (bumped when `wanted` changes), the
  hole, the voxels' box, and a revision of arrivals, departures and
  arrived envelopes -- with what it last found settled, and returns
  without walking the slots when they are the same: `stands_in` is asked
  0 times on a resting frame (counted, `the_games_far_streaming_stands_in_...`).
- *On the far worker:* generation is what it was (the envelope is no
  part of `generate`). The envelope is worked out only for a patch a finer
  one is asked under: 262,144 column tops for a patch of quads of 16,
  65,536 for every other level, once, whether or not the patch then
  stands in (the prefetch asks for some that are never wanted).
  `envelope_cost_report` times `generate` and `envelope_of` per level.
- *The most patches that start standing in on one frame*, from the slow
  flight (x10) and an ordinary one (x1), the low flight on the M3, release,
  indicative: **52** on both (the frame the voxels' box moves and the strip
  stands in); 125 frames in all start any. One `faces_standing_in` takes
  0.04 ms on average (0.11 ms at most, levels 3 and 4 alike), so the worst
  frame costs **about 1.5 to 2 ms** on the main thread -- over the ~1 ms
  asked. **Built: a budget** (`STARTS_PER_FRAME`, `schedule_starts`): at most
  that many patches start standing in on a frame, the nearest the eye first,
  the rest on the frames after (the skip does not count the walk settled
  while starts are left); going back to rest only uploads and is not
  budgeted. The first try, 12 (about 0.5 ms, five frames), and 24 each read
  **one FLICKER frame (1 px) on the x10 slow flight** (one run each; 36 and
  no budget read none, x1 reads none), so the budget is **36**, the smallest
  measured that reads 0: the box-move frame comes down from about 2 ms to
  about 1.4 ms, not to 0.5. **The alternative, not built:** the worker that
  works the envelope out also meshes the whole-patch case (`Finer`, which
  does not depend on the voxels' box) and hands over the faces, so the main
  thread only uploads; that, not a smaller budget, is what takes the move
  frame under 1 ms without costing a frame of flicker.
- *While something stands in:* one `far::mesh` of the patch on the main
  thread and one upload when it begins, the same when it ends (the
  resting upload is kept, so only the write). A raised patch merges fewer
  tops, so it has more faces than at rest.
- *Memory:* 4 KB a patch held by the plan.

**What it does not do** (left in #478):

- *A quad of 32 over the strip* stands in for level 3 directly, two levels
  finer: its 64 columns hold it over level 4's quads, not over every
  level-3 cell. The strip's quads of 16 are held exactly. Closing it is
  every column for level 5 too (1.05 M column tops a patch), or level 5's
  patches by the box generated with a finer envelope; not measured.
- *A patch standing in for a level two or more finer* (the finished frame
  wants grandchildren): bounded one swap at a time, not against the
  finished frame.
- *Far trees* on a patch standing in stay on its resting tops.
- *The slow-machine flight* (`a_slow_machine_shows_no_land_drawn_before_as_nothing`,
  x10, the low flight, the morph, the M3, 2026-12-15, one run each, other
  agents' work on the machine): without the rule 15 FLICKER frames (worst
  2 px), 14 frames with a hole, 5 stale; with it 0, 0, 0. So there is no
  frame left to name; the strip's quads of 32 (above) stay an open point.

**Tests.** `far::…::a_quad_standing_in_is_never_below_the_finer_level_it_stands_in_for`
(levels 4 to 7 over plain, hills and the range; it also asserts the resting
tops do *not* hold the rule there, so it cannot pass where the rule asks
nothing), `a_quad_of_16_stands_in_at_its_highest_column` (against
`cell_envelope`), `a_patch_standing_in_draws_the_raised_quads_on_their_envelope`
(the mesh: raised quads on the envelope, the others where they stood, one
top a quad, and the resting mesh when nothing is raised);
`far_streaming::…::a_drawn_patch_stands_in_only_for_something_finer_that_is_late`
(`stands_in`, the strip's quads, and an opening that is no strip),
`no_quad_that_stands_in_lies_inside_the_hole` (every box an opening passes
and every strip, patches of levels 4 to 9, wanted and late: red on the first
version), and
`strip_standin::the_games_far_streaming_stands_in_on_the_envelope_and_rests_again`
(GPU: `FarStreaming::restand` -- the strip's patches stand in with the
level-3 stand-in withheld, and are put back, pixel for pixel the frame of a
far streaming that never stood in; no envelope is worked out and nothing is
uploaded at rest).

### 9.29 The sea to the horizon: a wet quad is water (block 3.1d, [#342](../../issues/342))

**What is built.** The far terrain draws water. A quad of a far patch whose
top block is under its water top is drawn as water and as nothing else: one
flat face at the height the voxels draw theirs, in the colour the voxels'
water has where the two meet. Until this block the far terrain drew the bed,
so a lake ended where the voxels did (§9.27's open point).

The issue's decisions 1 and 2 were written for a far terrain that was a
smooth height field (a water level per vertex with a neighbour rule, a
second buffer and a second pipeline) and are replaced by the issue's
amendment of 2026-12-15: since §9.8 the far terrain is block steps, and
water is one more thing a step can be. Decisions 3 (the join) and 4 (per
footprint, from the column record) stand.

**The rule** (`crates/world/src/far.rs`).

- *A quad's water top* (`quad_water`) is the highest `Column::water_top`
  among the columns its top is judged on, or `DRY`. It is read off the
  column records the top is made from, in the one pass over them
  (`WorldGen::cell_top_and_water_sampled`, through the rule's own
  `top_over`): water costs no column more. It is a voxel cell's rule
  (`CellGround::water_top`), so the finest far quad and the voxels' coarsest
  cell hold the same water. Nothing here knows a sea level: a lake or a
  river that sets a column's water top (3.4b) is drawn with no change here.
- *A quad is wet* (`standing`) where its top block is under its water top,
  the voxels' rule for a coarse cell.
- *A wet quad stands at its water top* -- the `y` of its highest block of
  water -- and its faces are drawn `WATER_SURFACE_16THS` = 14 sixteenths
  above that: that block's top less the two sixteenths the voxels drop a
  water surface by (§9.27), derived from the voxels' own constant.

**The mesher** (`far::mesh`) is asked where each quad *stands* and makes of
that what it made of tops. Over a wet quad there is one top, the water's
(`Face::water`, tinted by the trees that stand in it as the ground's top
is), and no face of its bed. A wall is wherever two neighbours
are drawn at different heights, belongs to the higher, and is as tall as
the step between where the two stand: so a bank beside water keeps its step
and hangs to where the water stands, 14/16 under the surface -- as a bank
block's side does in the voxels -- and no pixel falls between wall and
sheet. Inside one water there is no wall. Water over lower water (a lake
over the sea, #354) or over ground no higher than it stands has a wall of
its own, water's. On the patch's edge a wet quad has the edge's wall and
skirt like every quad, so two levels meet over water as they do over land.
A wet quad's ground (`QuadGround::of`) is still worked out and kept, though
at rest none of it is drawn: a quad standing in on its envelope (§9.28) may
stand out of its water, and then wears it.

**What is drawn** (`crates/render/src/far.rs`, `shaders/far.wgsl`). No
buffer, no pipeline and no draw more: a face of water is a far face with
one bit set (bit 28 of its first word). The vertex stage raises its upper
edge by `WATER_SURFACE` (0.875, asserted against the voxels' drop and the
shader's text) and gives it `params.water_color` -- the mean of the water
texture, the base the water pass shades the voxels' water from -- lit by
its normal and hazed by the one `shade` every far face goes through. There
is no fresnel term because the voxels' water has none. The far water is
opaque; the voxels' is opaque by the join (§9.27, alpha 1 at the last
ring's radius, and the box's sides are never nearer than that), so where
the two meet they are one opaque colour. The cull box and tiles are built
from the vertices as drawn, so they hold the raised surface.

**The default world has no sea.** `SEA_LEVEL` is 20 and the default seed's
ground lies between 14 and 211 within 8 km of the origin: what it has is
ponds -- some 15,500 of them there, 7.2% of the ground, at most six blocks
deep, the largest about 350 x 400 blocks. So the rule is written for water
wherever a column record has it, the tests and the golden use the ponds
and the largest lake there is, and "the sea reaches the horizon" is shown
as "a pond beyond the voxels is water". A coast comes with the owner's
world generation and needs nothing here.

**What holds it.**

- `far::water_tests` (world): a wet quad carries the column record's level
  (every quad of patches over the lake, levels 3 to 5, against the columns
  the top is judged on); the finest quad is the voxels' cell; a dry quad
  beside water keeps its step down to where the water stands; no ground is
  drawn under water; water over something lower has its own wall;
  neighbouring patches agree on water along their shared edge; a wet quad
  keeps the trees that stand in it; water under every top changes nothing.
- `far::join_tests` (world, the CPU join test): 1,000 columns along the
  side of the voxels' box that cuts the largest lake -- the voxels' coarsest
  node has water at the top of the column exactly where the far terrain
  draws water, one quad of shoreline allowed: 240 water in both, 672 ground
  in both, 88 within a quad of the shore, none further out.
- `far::block_tests::no_gap_between_patches_of_any_level` reads where quads
  stand, water included.
- `far::tests` (render): the bit, the height in the vertex, the cull box,
  the colour, and the shader's constant and select.
- `mesh_arena_integration::the_far_water_is_the_voxels_water_where_they_meet`
  (GPU): a node's water and a far quad of water side by side past the join
  are the same colour to a level of the image (measured 1 of 255 a channel;
  `JOIN_COLOUR` = 2, chosen, not derived) with no pixel of sky between.
- Golden `sea_to_the_horizon`: a hill eye with every pixel the far
  terrain's, 25,204 tops of water in view; against the same patches meshed
  dry, 1.29% of the frame changes and every changed pixel is bluer.
- `lod_consistency` (§9.3's harness) measures the far terrain's *ground*
  only -- `measure_far` meshes each patch with no quad wet -- as it has
  measured the voxels' ground only since §9.27: with the far water in, a
  flat footprint with a pond stood 3.04/255 off level 0's ground against
  the 3.0 allowed, water compared with the bed under it. The bounds are
  untouched.
- Seen red (three injected defects): no quad ever wet -- every water test,
  the CPU join test and the golden; a wet quad standing at its bed -- eight
  of the ten world tests, the CPU join test among them, while the golden
  survives (water a few blocks lower moves under its 0.5% of pixels: the
  world tests hold the level, not the picture); the water bit dropped on
  the way to the GPU, and the far water in another colour -- the render
  unit tests, the GPU join test and the golden.

**What it costs.** At rest nothing is added: no pass, no draw, no buffer;
per far vertex one bit test and two selects. The far terrain has no more
faces than it had -- a wet quad is one top where its bed was one top, and
the walls between the quads of one water are gone. Not measured here: no
`--bench` and no face census were run for this block (the lead benches);
`far_census_water` in `crates/app/src/far_census.rs` counts the faces with
and without water at the gate's eyes and has been compiled, never run.

**What is open.**

- At the levels the far terrain rests at, no face crosses a chunk line
  (`far::JOIN_GRID`, §9.8), so a calm sea saves its walls and not its tops.
  Water faces that span the grid away from the hole are a lever for a world
  that has a sea.
- Trees grow on a pond's bed (`tree_may_grow` asks for the block only) and
  the voxels draw them standing in the pond. So a wet quad's top keeps the
  quad's `trees` and the far tint lies over far water as it lay over the
  bed (`a_fading_wood_keeps_its_colour_out_to_20_km` fell from 94% to 66%
  of the trees' colour at 2.2 km without it). Whether trees stand in water
  at all is a content decision.
- A stand-in (§9.28) over water is the quad's water, opaque, under the
  voxels' translucent water while both are drawn; not looked at on screen.

### 9.30 A short jump opens from the camera ([#465](../../issues/465))

**What was left.** §9.22 and §9.26 open the far hole from nothing when the
two boxes of the voxels share nothing: a jump of about 2.2 km or more.
Between 1.1 and 2.2 km they still share a sliver, far from the camera, and
that jump was a strip's hand-over: the hole stayed the sliver until all of
the new box was drawn, and the far terrain stood in front of drawn voxels
over most of the view meanwhile (§9.26 gives main's overlap at 2 km).

**The rules.** `streaming.rs`; no new constant.

1. *A jump is the camera leaving the box the voxels wanted the frame before*
   (`jumped`), not the boxes sharing nothing. A jump opens the hole from
   nothing round the camera, with the veil, as after a 5 km jump. The box
   reaches 1,024 blocks past the camera, a frame moves the player two blocks
   at most (`MAX_TICKS_PER_FRAME` ticks of `FLY_SPEED`), so movement is never
   one, at any speed of the machine: the rule looks at the box *wanted*, not
   the hole (a flight that outruns the voxels leaves the hole, not the box).
2. *What the new hole leaves of the old box is given back to the far
   terrain* (`NodeStreaming::give_back`): a drawn node there stays drawn
   until one far patch draws all of its ground (`FarStreaming::takes_over`,
   asked after the far terrain's update in the same frame), is hidden in
   that frame (`Renderer::veil_nodes`), stays resident and is drawn again
   when the hole reaches it. A node never goes hidden over ground nobody
   draws; over a far quad a side of the hole runs through, or over or under
   the hole itself, it stays drawn.
3. *A node that arrives on ground given back before the far terrain draws
   it is drawn, not veiled:* veiled, it could replace a drawn node and leave
   a gap.
4. *A flight that outruns the voxels hides nothing and gives nothing back*
   (`far_outrun`): the hole shrinks round a camera that is still moving, and
   hiding what loads on the way would last as long as the flight.
5. *The frontier grows a side at a time* (`grow_frontier`). It was a cube as
   wide as the nearest missing node in any direction: one node missing six
   chunks off held the other five sides at six, and a search that found a
   nearer one no longer held the hole as it was, which stalled it on every
   side -- most of why a standing jump at 1.5 km showed the far terrain
   in front of drawn voxels in 230 of 397 frames. Now the box starts at the
   voxels' box and each missing node (the undrawn nodes the search sees and
   the undrawn ones a wall may hide from it, `SearchDone::behind`, §9.31)
   cuts it on the
   one axis, among those it lies beside the core on, where it is furthest
   from the camera's node, the side going in to its near edge rounded down
   to `FRONTIER_STEP`. The core is the hole as it is, or the camera's node;
   where that lies outside the hole it is the hull of both, and a missing
   node in the hull holds the hole as it is. The box holds the cube it
   replaces wherever that cube held the hole as it was, and the hole as it
   was everywhere else, where the cube stood still (pinned over seeded
   sets): so the hole is never smaller than before, and never restarts but
   on a jump.

**What it replaced: rule 5 tried four ways** (release build, GPU, the Mac; one
to two runs each, counts of frames and pixels, not timings). Rule 5 was
"the hole goes on with a camera that moves on while the box opens". A
variant that restarts the hole from the camera also gives back what the old
hole drew outside the new one (`give_up`), which is why a walking camera is
worse off with it.

| variant | walk-on: nodes veiled within 8 chunks of the eye, max / last frame | standing jump 1.5 km: frames with far terrain in front / most px | 2 km |
|---|---|---|---|
| A. restart when the hole reaches less than half as far round the camera as the frontier | 3,415 and 3,358 / 8.0 and 8.2 s (opening to 8.3 and 8.5 s) | 30 of 332 / 3,886 | 6 of 404 / 436 |
| B. restart when the frontier's box shows more of the 8 chunks round the camera than the old hole | 2,877 and 3,102 / 9.6 and 8.5 s (to 9.8 and 8.6 s) | 170 of 387 / 3,735 | 5 of 351 / 436 |
| C. no restart but on a jump | 454, 473, 211 and 211 / 5.0, 6.4, 5.7 and 4.0 s (to 8.3 to 9.7 s) | 230 of 397 / 3,927 | 295 of 517 / 1,356 |
| **D. no restart but on a jump, and the frontier a side at a time (this section)** | **185 / 4.7 s (to 9.8 s)** | **31 of 339 / 3,713** | **3 of 349 / 436** |

D is what ships: the standing jumps are A's, the walker is better than C's.
The far worker takes more hole moves for it: 78 and 88 frontier moves at
1.5 and 2 km (50 in the walk-on), against A's 78 and 105 and main's 36 and
38 at the bench's size; the overlap numbers say it keeps up. C's moves were
not counted.

The walk-on is `reload::tests::a_camera_that_walks_on_after_a_jump_keeps_the_hole_it_has`
(1.5 km, then twice the flight's speed for six seconds; the bands are read
from the frame the eye ends in, so only the frames after the walk are held to
them). The 5 km jump's own overlap, for scale: 154 of 351 frames, 1,705 px.
Not tried: a camera at walking speed on a slow machine (x10) with the rule on
and off.

**`--bench reload --overlap`** (release, 1080p-sized frames, one run each; main
is `928d216`). The camera of that bench stands still after its jump, so the
walking case above does not enter it. Frames with the far terrain in front of
drawn voxels of their box / most pixels in one frame, and frames outside-in:

| away | main | this | outside-in |
|---|---|---|---|
| 1,500 | 373 of 375 / 260,297 | 34 of 272 / 76,587 | 0 and 0 |
| 2,000 | 384 of 386 / 255,249 | 43 of 248 / 8,405 | 0 and 0 |
| 5,000 | 137 of 248 / 21,538 | 0 of 250 / 0 | 0 and 0 |
| 20,000 | 156 of 237 / 280,779 | 160 of 250 / 134,786 | 0 and 0 |

None after the box has opened, in any. No hole in L0 in any (the ground the
old box left behind showed nothing in at most 154 pixels of 136,210, in 33
frames, the last at 1.4 s). The 5 km row is better than main's for reasons of
the stack this lands after (#512 to #518) as much as this change; the 20 km
row is unchanged, which this section does not claim to touch.

**The gate's four flights** (`scripts/check-phase-gate.sh`'s eyes, 1920 x 1080,
release): HOLES 0 of 1,199 / 1,192 / 898 / 1,799 frames and FLICKER 0 in all
four (low, high, down, toward a mountain). Frame times are not claimed here.

**Not covered.** "1.1 to 2.2 km" is along one axis: a diagonal jump of up to
about 1.6 km can land in a corner of the old box and is still a strip's
hand-over; so is every jump under 1 km.

**Tests.** `streaming::tests`: the jump rule at five directions and eight
camera positions; rules 2 and 3 through the streamer's bookkeeping; rule 4
with 3 km at the fastest flight and a fall from 4 km, with nothing finished
after the first box; rule 5 over 4,000 seeded sets of missing nodes (holds
the core, the cube and keeps every missing node out) and the hull case.
`reload::tests` (GPU): the jump at 1.5 and 2 km, held to the 5 km jump's
overlap (154 of 351 frames, as a share, and 14,650 px; chosen from runs, not
derived), and one in
which the camera walks on (`a_camera_that_walks_on_after_a_jump_keeps_the_hole_it_has`);
`Row::near_veiled` counts the veiled nodes within eight chunks of the eye.

**The walk-on holds the rule, not a time** (2026-12-21). It held the last
frame with a node veiled near the eye to a second before the opening ended,
which went red under variants A and B. That second is not the rule's. A
near node is unveiled once the hole has grown past it on every side, and a
side waits for the nearest node still missing there -- one the search sees and
has not drawn, or has drawn too late for the search that saw it to look
through: on today's land the last level-0 nodes the search reaches, which come
with the opening's last wave, restart or not. On the M3 (main, #547 and this;
one run each) the last near node was unveiled 0.28 s before the opening ended
(red), 0.23 s with a hole that starts over, and 5.50 s with one mesh worker
and one far worker (green); the Windows laptop under load measured 0.08 to
4.06 s, 4 runs of 8 under the second. (A veiled node's ground is the far
terrain's meanwhile: nothing shows through.) So the test holds rule 5 itself,
frame by frame: in no frame does the hole let go of ground the frame before
held, but what the box moved off (`ReloadReport::hole_fell_back`, from
`NodeStreaming::far_boxes`). With D, none; with a hole that starts over round
a camera that has left it (A's and B's shape, injected), red, the first at
3.31 s. The times are printed.

### 9.31 A fast flight keeps the blocks round it ([#465](../../issues/465), [#454](../../issues/454))

**What was wrong.** A flight at 125 blocks a second on the M3 lost its near
blocks within half a minute: first the far terrain stood in front of drawn
voxels, then there was no far hole at all, and the land round the eye was the
far terrain's. The eight-core machine is no exception: how fast a camera may
fly is a share of what the workers make, so a slower machine meets the same
at the game's own flying speed. Six things did it, each found by a line a
second of what the streamer had, asked and drew.

1. *The queue was worked in the order asked.* Behind a moving eye it was a
   queue of what had been near. The pool sorts its waiting jobs from where
   the eye is now (`MeshPool::set_eye`, `mesh::job_order`), and a job nobody
   asks for any more leaves the queue (`MeshPool::cancel`).
2. *Most of what was asked for was empty air.* A search looks through a node
   only once it is known what it joins, so every node of sky was a job. Where
   the maps know the land under a node and the node lies over it, over its
   trees and over its water, it is known for air without one
   (`WorldSnapshot::is_known_sky`): never where an edit put a block, never by
   making a region.
3. *New ground waited behind swaps.* Now ground nothing is drawn of comes
   first, nearest first, and then the swaps, one after another
   (`mesh::job_order`). A late swap is a moment of coarser ground; late new
   ground is a hole, or the far terrain in its place. Swaps came first since
   #451 because an answer's new ground was mostly air; that is point 2.
4. *The hole waited for a moment that never came.* A strip was handed over
   once every node seen anywhere was drawn and no search was due. The hole
   takes it a side at a time, a coarsest node at a time (`strip_toward`,
   `grow_frontier` on that grid), as far as the voxels draw it.
5. *An answer was out of date when it came.* A search held for the one chunk
   it was started from, and at 125 blocks a second the camera is in a chunk
   for eight frames, with a new search started, and the running one's answer
   thrown away, at every crossing. From the twentieth second on, 37 to 50
   frames of every 60 had no answer from where the camera was, and in those
   the hole could not move. Now a search starts from every chunk the camera
   will be in until the search after it has answered (`Course::chunks`,
   `visibility::search`): what it sees is what is seen from any of them, and
   it holds in each (`Sight::holds_for`). One that is running and will hold
   in the next chunk is waited for (`search_due`). What it sees more than a
   search from one chunk, the camera is about to see anyway.
6. *One mesh on its way to the GPU anywhere held every side.* At speed there
   nearly always is one. A mesh that has not been uploaded yet counts as not
   drawn, at the place where it is, and holds only the sides it lies beyond.

A search is also cheaper. Two thirds of its time was looking up what lies
across a face, in tables with the standard library's hasher, for every step:
that is looked up once for a face of a node now (`Index::across`), in tables
whose hasher is two multiplications (`node::FastHash`).

**When ground counts as drawn.** The hole may take ground only where
everything that may show there is drawn: after it, nothing else draws it.
What the search sees is easy. What it does not see is hidden, unless it lies
behind a *wall*: a node the search stopped at because nothing is known of it
yet. A flight always has some, as each crossing brings new ground into sight.

The walls used to hold the hole: each held the sides it may hide ground past.
At 125 blocks a second 12 to 55 of them were on their way to the workers at
any moment, with nearly everything seen drawn, and the hole lost eight chunks
of its lead at each step of the box until the eye had left it. What holds the
hole now is the ground itself (`SearchDone::behind`): the nodes of the
render distance that the search did not see, that may hold some of the land
(`WorldSnapshot::known_land`: from as deep as a coarse node's caves are
carved to the tallest tree or the water), and that lie behind some wall
(`visibility::may_lie_behind`: a search never turns back on an axis, so it
can tell). They count as missing until they are drawn, and those the hole's
next step needs are asked for, seen or not (`NodeStreaming::ahead`) -- one
coarsest node further out on every side, which in a flight is the row ahead.
Caves deeper down do not count: the far terrain has no more of those than
the voxels that are not there.

**A camera that leaves the hole** is no jump: the box opens round it again,
and nothing is hidden or given back (`far_outrun`, rule 4 of §9.30). Where
the hole cannot follow it because ground between the two is missing, it
starts over round the camera.

**The maps' fits are shared** (`worldgen::map::fits`). A mesh job read a
tile of the ground's lattice and fitted it anew for itself: 37% of all the
workers' time at 125 blocks a second, as neighbouring nodes, their parents
and their trees read the same ground. The fits are kept in patches of 64 x 64
blocks, the least recently used dropped, and made once, by whoever asks
first.

### 9.32 A player in water: swimming, drowning and the breath (block 3.1e, [#343](../../issues/343))

**What the owner decided** (2026-12-22). Asked whether a player swims as in
the classic voxel game, with drowning as there (15 s of breath, then damage,
with bubbles on screen), he answered *"Ja, met verdrinken"*: option (c) of the
issue. Until this block water was air to the physics (§9.23): a player walked
the seabed at full speed and a fall into a lake hurt in full.

**Two questions, one query.** A player is *in water* when its box overlaps a
water cell, and *under water* when the cell its eye is in is water (decision
1). Both ask `World::is_water_at(x, y, z, blocks)`: an edit decides if there
is one, else the generator's cell rule (`level0`, §9.23), with a tree winning
over the water it stands in, as in `block_at`. It is `block_at` being water,
cell for cell (`is_water_at_is_block_at_being_water`: a shore's 92,160
cells, 1,483 of them water, with no oak, with an oak on the grass, and with
one that grows on the seabed, four of whose blocks stand in the sea), and it
never makes a chunk.

**In water** (`crates/sim/src/physics.rs`, judged once a tick on the box as
the tick finds it):

| Rule | Constant | Per tick, in `Fixed` |
|---|---|---|
| gravity is a quarter | `WATER_GRAVITY_PER_TICK` = `GRAVITY_PER_TICK / 4` | exact: gravity's raw value divides by four |
| sinking is capped at 2 blocks a second | `SINK_SPEED` | the cap is on the speed, so a fall is slowed to it in the tick it meets the water |
| holding jump rises at 2 blocks a second | `SWIM_UP_SPEED` | the speed is set, not added to |
| horizontal speed is halved | `WADE_SPEED` = `WALK_SPEED / 2` | 2.5 blocks a second |

*Holding jump* is the vertical axis held up (`InputFrame::move_axes[1] > 0`),
not `InputFrame::jump`: that one is a rising edge, true for one tick, and
cannot say "held". The axis is the held half of the same key, was already in
every input frame and on the wire (it flies the Spectator camera), and is
compared with zero, never calculated with. So no input field and no wire
field was added for it. In water the key swims: there is no jump off the bed.
A swimmer who keeps it held at the surface bobs with the feet at the water's
top, since a box that has left the water falls as in air.

**A fall into deep water does no damage.** Deep is `DEEP_WATER = 2` blocks:
in the column under the middle of the feet, a water cell the box stands in
with water over or under it. The fall banked so far is dropped at the end of
the tick, on where the tick left the box, before landing spends it: so a fall
fast enough to cross two blocks of water in one tick is cancelled too, and
sinking on to the bed is no new fall. In water one block deep nothing is
dropped and the landing hurts as on dry ground
(`a_fall_into_shallow_water_still_hurts`). The question is asked only while a
fall is banked.

**The breath** (`crates/sim/src/player.rs`) is one signed number of ticks on
the player, `Player::breath`:

- full at `MAX_BREATH` = 900, fifteen seconds; a tick under water takes one;
- below zero it counts the ticks under water since the breath ran out or
  since the last point of damage, and every `DROWN_INTERVAL` = 60 of them
  costs `DROWN_DAMAGE` = 1 health point, through `take_damage`: so drowning
  kills and respawns as any other damage does, and holds off regeneration as
  any other does. The first point falls one second after the breath is out,
  sixteen seconds after going under;
- out of the water it comes back at `BREATH_REFILL_PER_TICK` = 4, from empty
  to full in 225 ticks (3.75 s), starting from empty for a player who was
  drowning. **The owner was not asked this**; it is the classic voxel game's
  rate, taken because the question he said yes to was "as in the classic
  voxel game", and it is his to change;
- a creative player does not lose breath, a Spectator runs no physics and so
  none of this (decision 3), and a respawn starts with a full breath.

One number rather than a breath and a separate drowning timer: there is one
thing to save, hash, send and rewind, and no pair of them that can disagree.

**Where the breath travels.** It is world state, so it is everywhere a
player's state is: `WorldHash::write_player` folds it (two bytes), a save
keeps it (`players/<id>.ron`, a defaulted field, so `FORMAT_VERSION` stays 6
and an older save loads with a full breath), `PlayerState` carries it, and so
does the correction a server sends (`wire.rs`). The last two are what make
prediction right: a client rewinds to the server's state and replays its
inputs through `Sim::tick`, the same code the server ran, and a breath that
was not rewound would drown the predicted player at another tick than the
real one. `swimming_is_deterministic` drives a client through a pool made
of edits against a server: off the bank, down to the bed four blocks under
it, standing there with the eye under water, up and across with jump held,
and out at the far bank. No prediction over the script disagrees with the
server, and the world it leaves hashes the same at 1 and 6 workers.

**The three pinned hashes moved**, each by the breath joining the digest and
by nothing else: with that one line taken out, and every water rule in, all
three old values still came out (`KNOWN_FIXTURE_HASH`, the save fixture's
`FIXTURE_HASH`, `KNOWN_SURVIVAL_HASH`; the notes beside each say so).

**The indicator** (`Scene::queue_bubbles`, `ui::HudLayout`). Ten bubbles in a
row over the hotbar's right end, at the hearts' height, drawn only while the
breath is below full (`Player::breath_shown`): a bubble for every tenth of
the breath that has begun, a dark socket for one that is gone. They are quads
in the overlay's one pass, like the hearts; nothing new is drawn while the
breath is full, which is every frame of every benchmark. The layout holds
them clear of the hearts at every UI scale
(`the_bubbles_end_at_the_hotbars_right_edge_clear_of_the_hearts`), the
golden `bubbles` pins the picture, and
`the_hud_is_told_the_breath_only_while_it_is_below_full` pins that the
window is told a breath the host changed. **Where the row sits and its colours are
chosen, not derived, and not the owner's yet.**

**What a tick pays.** A walking player's box covers at most twelve cells, so
at most twelve water queries a tick on dry land (none after the first that
is water), and one for the eye. Each is a look-up in the edits and, where
there is none, the column's ground (`WorldGen::ground_at`); a cave is asked
only for a cell under the ground's surface. Not measured on this branch: the
benchmark rows are the lead's, taken with no agent running.

**Climbing out** (filled in by us; the owner's word replaces it). The four
rules left a swimmer unable to leave over a bank a block above the water. The
classic voxel game lifts a swimmer who pushes against such a bank, so
`physics::step` does: when a swimmer's horizontal move is blocked, and the
block its feet are in is the top block of its water column (the surface is
that block's top, `y + 1`; the feet are less than a block under it), the box
is lifted to stand `CLIMB_BANK` = 1 block over the surface and the same
horizontal move is made again. The lift stands only if the lifted box is
blocked by nothing, on the way up or on the move after it. So a bank whose top
is one block over the surface is climbed, a bank two blocks over is a wall,
and a one-block bank with a block on it is a wall (the box needs the room).
The lift is one step of the tick, not a rise over several: the velocity's
vertical part is zeroed and gravity settles the box on the bank the next
tick. Only water lifts; on land there is still no step-up. It is in `step`,
so the server and the client's prediction cannot differ
(`a_swimmer_climbs_onto_a_one_block_bank_and_prediction_agrees` in
`crates/server/tests/prediction.rs`). Currents, boats, diving equipment and
floating items are out of scope (the issue's list).

### 9.33 The game dissolves its swaps; level 0 farther out is made and off ([#492](../../issues/492))

**What the owner saw** (2026-12-23, playing with the scroll wheel's speeds):
blocks that morph into each other as if two want the same space, colours that
keep shifting, holes in rock walls that appear late, and at times very coarse
blocks close to the camera. **What he asked**, unchanged since December: a
transition is good, but no block may shift and none may jump, and the step from
blocks of 1 to blocks of 2 is too close to the eye. So the dissolve of §9.20 is
the default, and `--transition morph` is the game as it was. Level 0 farther out is
made and measured, and **off** (`Rings::WIDE_IN_THE_GAME`): it costs too much in a
fast flight, as below.

**One swap, one clock** (`crates/render/src/dissolve.rs`). In §9.20 each node
came in when it landed and left when it was told, so the two covers of a swap
were not in step, and a whole copy of every dissolving node stood behind
everything (the backstop) to keep the sky out. That copy is what kept a
skyline changing on one frame. Now:

- a node that replaces drawn ones is uploaded **unseen** (`Phase::Staged`);
- the swap is everything under the coarsest resident node over it, and it
  begins when all of it is there and everything it replaces has been told to
  leave. Then the new nodes come in and the old go out on the same clock;
- a change of mind waits for the dissolve to end.

So every pixel shows exactly one of the two levels, on every frame, whatever the
streamer does (`dissolving_every_pixel_of_every_column_shows_exactly_one_node`,
300 random flights), and nothing has to stand behind them. An edge against the
sky dissolves like the rest, and so do the trees, with the cover of the node
they stand on (`tree_dissolve.wgsl`). A swap that is not complete changes no
pixel at all (`a_swap_that_is_not_complete_changes_no_pixel`): a slow machine
keeps the old detail longer and never shows a hole for it.

Three cases where a node takes no part in a swap, found by the review of #612:

- **The trees of a node that stands still** go through the dissolve's pipeline too, as
  long as anything in the frame dissolves, and read their node's cover. So a slot
  of the arena is written full when a node takes it, and all of them once at the
  start: a cover left by the node before made far forests blink at every swap.
- **Behind the veil** (#465) nothing dissolves: what a veiled node replaces was
  never drawn, so it stands whole the frame the veil is lifted.
- **A node that is only no longer seen** (`Leaving::UNSEEN`) stands for two fades
  before it leaves. What hides it, such as a coarser level that closes the mouth of a
  cave, may still be coming in, and until then the open mouth is seen.

The late covers
(§9.25, #484) are drawn last and show against the open sky only.

**A mesh without the morph.** Dissolving, no level leaves its own heights, so
the mesh workers make no parent for a node and cut no quad where the parent's
cells end (`MeshPool::set_morph`): a job is 1.7 to 1.8 times cheaper and its mesh
a quarter to a third smaller (`a_node_job_without_the_morph`: level 0 3.0 to 1.7
ms, level 1 10.7 to 5.9, level 2 19.6 to 11.2, in a wide canyon).

**What was late near the eye, and why** (`late_nodes.rs`, the `LATE NODES` line
of `--bench flight`). A node within 160 blocks of the eye is late while it is
drawn coarser than the rings round the eye say. On main, 12 s, on a machine
that was building beside it:

| flight | late nodes a frame, in view | late for p50 / p90 / p99 / max | held by |
|---|---|---|---|
| canyon, 24 blocks/s | 7.1, 5.1 | 289 / 873 / 1,748 / 1,818 ms | the queue 87%, the search 8%, a worker 5% |
| canyon, 73 blocks/s | 116, 27 | 2,406 / 4,186 / 4,752 / 6,283 ms | the queue 95%, the search 5% |
| toward the peak, 24 | none | | |
| toward the peak, 73 | 1.7, 1.3 | 91 / 147 / 366 / 366 ms | the search 46%, the queue 39%, a worker 16% |

At 73 blocks/s in the canyon a cell of 4 or wider stood in view within 160 blocks
on 70% of the frames. The upload budget holds nothing. It is the queue: a
canyon's walls are eleven level-0 nodes high, and the workers cannot mesh them as
fast as the eye comes by them. So what helps is less work a node, and the right
node first:

- **The ground under a column of nodes is worked out once** (`GroundCache`): nodes
  over and beside each other share the tile, the rivers and the columns of the
  ground they stand on. A level-0 node of air in the canyon went from 0.82 to
  0.06 ms, one with something in it from 3.0 to 2.2. An accelerator only
  (`a_shared_ground_builds_the_nodes_a_job_of_its_own_builds`).
- **Finer ground before coarser** (`job_order`): coarser ground that is late is
  more detail than was asked for, which nobody sees.
- **Of the finer, what is in view first** (`Eye::may_see`, a cone of 60 degrees
  round the look), each nearest first. New ground, where nothing is drawn, still
  comes before all of it.

**No prefetch along the flight.** The queue is what is late, and it is never
empty on the flight that is late; a node asked for ahead of time would push back
one that is late now.

**Level 0 farther out** (`Rings::at`), off for now. The rings would follow the
quality, which the start-up benchmark picks for the machine:

| quality | rings (chunks) | from 1 to 2 at | arena |
|---|---|---|---|
| High, Medium | 16, 24, 38, 64 | 256 blocks | 16.0 M vertices, 24.1 M indices: 336 MiB |
| Low, Off | 10, 18, 32, 64 | 160 blocks | 9.6 M, 14.4 M: 201 MiB |

16 is as far as one buffer goes: the arena's vertices are 5% under the 256 MiB
one may be (§10); past it the arena needs pages (#479). Low keeps the old rings
because the M3 meets the gate at Low only, with 1 to 2% to spare. A machine that
steps down from Medium to Low keeps the ground it draws until the narrower
rings' has replaced it, and keeps its arena
(`stepping_down_to_the_narrow_rings_drops_nothing`); going up from Low by hand
makes the arena new and streams the world in again.

It also answers the first fault of §9.20: without the morph the ground from 160
blocks out stood at level 1's own heights, coarser than the morph had it.
With the wide rings that ground is level 0 to 256 blocks. Without them it is not.

**A search's answer, cheaper.** With both on, a fast flight took 9.53 ms a frame and 43.2 at
p99, and the time was where an answer is taken in: 20.7 ms on average in the 56 answers
over 8 ms, of which 7.3 to decide which of 7,000 held nodes may leave
(`leave_or_hold`) and 5.5 for the order of the requests. Neither was needed:

- **What keeps a held node drawn is remembered** (`Blocker`): one node over its space
  that is not there yet, or a bare one beside it. While that still holds, neither the next
  answer nor any frame judges the held node again. The verdicts are those of the
  plain rule, pair by pair, over random flights
  (`what_keeps_a_held_node_is_remembered_and_changes_no_verdict`);
- **an answer makes no order**: the pool works its jobs in `job_order`, which is total, from
  where the eye is by then. The held node beside a request is looked up from the
  request's own faces, at most 36 lookups, with no index over all that is held.

Canyon, 73 blocks/s, 12 s, RTX 4060 laptop, quiet; two runs each where two are given:

| | CPU a frame, mean | p99 | frames over 16.7 ms |
|---|---|---|---|
| main (#606) | 7.95 ms | 30.1 ms | 52 of 367 |
| dissolve | 7.00 | 28.7 | 41 of 445 |
| **dissolve, cheaper answer: the game** | 5.04 / 5.46 | 19.4 / 26.1 | 14 of 486 / 22 of 468 |
| the same with the wide rings | 8.04 / 8.21 | 34.3 / 32.7 | 50 of 413 / 55 of 409 |

**Why the wide rings are still off.** In a fast flight they are about as slow as main, and in
a minute of it (4.4 km at 73 blocks/s) they run out of node slots: 16,384 (`MAX_NODES`),
with more nodes held and on their way than the selection holds. A node with no
slot is a hole in the ground. With the narrow rings the same minute refuses none. The
slow flight, at 24 blocks/s, has no late node in view with both on.

**Pinned by** `no_ground_shifts_or_jumps_when_the_detail_changes`
(`still_ground.rs`): the camera stands still and only the eye the detail is
picked by moves, so a pixel changes for a change of detail and nothing else.

| way of showing a swap | changes that go on from the frame before | most of a swap near the eye on one frame |
|---|---|---|
| dissolve, the default | 0.0% | 4.5% |
| morph and slide, the default on main | 86.6% | 35.4% |
| cut (`--swap-fade-ms 0`) | 0.0% | 100% |

**What it does on the two flights, with the wide rings on too** (RTX 4060 laptop, a quiet machine, 12 s;
indicative, no `BENCHMARKS.md` row). Before is the morph with the old rings; the
late nodes' "before" is a binary from before main's #606, over slightly older land.

| | canyon, before | after | toward the peak, before | after |
|---|---|---|---|---|
| shifts, travel px/s | 82,735 | 298 | 48,138 | 251 |
| jumps, travel px/s | 69,391 | 37,159 | 5,886 | 29,842 |
| jumping pixels within 192 blocks, a second | 15,067 | 9 | 3 | 350 |
| late nodes in view, 24 blocks/s | 4.5 | 0 | 0 | 0 |
| late nodes in view, 73 blocks/s | 37.1 | 14.9 | 1.3 | 0 |
| cells of 4 or wider in view, 73 blocks/s | 77% of frames | 30% | 0% | 0% |

**"Jumps" does not judge a dissolve** (§9.19): a pixel that goes from the old ground
to the new one once counts as a jump of that far, though its neighbours go on other
frames. So the number stays, and toward the peak it rises; that no swap comes on one
frame is what the test below says, not this table.

**Pinned by, and what each test was seen to catch** (each defect put in by hand):

| defect | red |
|---|---|
| a swap starts before all its nodes are there | `a_swap_that_is_not_complete_changes_no_pixel` |
| the old node's clock runs 50 ms ahead of the new one's | `every_pixel_of_a_dissolve_is_the_old_picture_or_the_new_one`, `the_gpu_picks_the_pixels_the_cpu_twin_picks` |
| trees do not take the mask | `every_pixel_of_a_dissolve_is_the_old_picture_or_the_new_one` |
| the GPU's mask is a pixel off | `the_gpu_picks_the_pixels_the_cpu_twin_picks` |
| coarser ground is meshed before finer | `finer_ground_in_view_is_worked_before_what_is_behind_the_eye`, `new_ground_is_worked_before_what_replaces_a_drawn_node` |
| what is in view is not asked | `finer_ground_in_view_is_worked_before_what_is_behind_the_eye` |
| a node is out of view when its middle is | `nothing_in_the_cone_is_called_out_of_view` |
| the shared ground's key leaves the level out | `the_ground_under_a_column_of_nodes_is_worked_out_once` |
| a shared ground outlives its world | `a_shared_ground_builds_the_nodes_a_job_of_its_own_builds` |
| the morph is the default again | `no_ground_shifts_or_jumps_when_the_detail_changes`, `the_swaps_dissolve_unless_the_morph_is_asked_for` |
| new rings wait for the next chunk | `stepping_down_to_the_narrow_rings_drops_nothing` |
| a node takes an arena slot and leaves the cover that is there | `the_trees_of_what_does_not_dissolve_stay_whole` |
| the covers are not written once at the start | `the_trees_of_what_does_not_dissolve_stay_whole` |
| the far terrain's stand-in trees go through the dissolve | `the_trees_of_what_does_not_dissolve_stay_whole` |
| a node behind the veil dissolves in | `what_replaces_an_unseen_node_behind_the_veil_is_whole_at_once` |
| a node no longer seen leaves at once, or after one fade | `a_node_no_longer_seen_outlives_the_swap_that_hides_it` |
| an answer trusts a blocker the selection has dropped, one that is now sure hidden, or a bare node that has arrived | `what_keeps_a_held_node_is_remembered_and_changes_no_verdict` |
| a frame never judges again a node that one over its space blocked | `what_keeps_a_held_node_is_remembered_and_changes_no_verdict` and two more |
| a frame never judges again a node that a bare one beside it blocked | `what_keeps_a_held_node_is_remembered_and_changes_no_verdict`, `a_held_node_is_not_released_while_the_pool_meshes_a_bare_node_beside_it` |
| the held node beside a request is not looked for among the finer ones | `held_beside_answers_as_the_walk_did`, `held_beside_is_every_node_beside_one_of_them` |
| the farthest held node beside a request is taken | `held_beside_answers_as_the_walk_did` |
| the walk below a node stops at its children | `a_held_nodes_unseen_replacements_are_not_given_up` and others |

**What still changes on one frame**: the water of a node; a late cover, which
stands or goes at once where a late node meets the open sky (§9.25); and the far
terrain (its patches among each other, and the hand-over at a kilometre). The
test above has no water and no late node in it.

**Filled in by us**, the owner's word replaces it: the 400 ms; finer ground before
coarser.

## §10 The chunk arena's capacity follows from the selection (block 3.0b, [#434](../../issues/434))

The arena had two constants, 8 million vertices and 12 million indices,
tried once at the default settings (#432). What it has to hold depends on the
render distance and the vertical squash, which the start-up check is meant to
choose per PC, so a constant can overflow at a setting nobody tried, with a
hole and a log line as the only symptom.

**The rule** (`crates/app/src/arena_capacity.rs`): the capacity is the
selection the streamer picks for the active settings
(`node::desired_nodes_3d`, the one selection code, Rule 5), costed per
*column of nodes* of each level (`COLUMN_COST`), at the worst alignment of
the eye in the octree, times `SWAP_OVERLAP` (1.25: a node and its replacement
are resident together while levels swap), from `ArenaCapacity::FLOOR`
(1 M vertices, 1.5 M indices) up to `ArenaCapacity::CEILING` (what one 256 MiB
buffer is). It is computed when settings are set, never per frame;
`Renderer::set_arena_capacity` makes the arena over for a new one (the
resident nodes are gone, the caller streams them in again).

**Why a column and not a node.** A node's mean cost moves with the squash
(level 0: 293 vertices at squash 1, 514 at squash 4) because the squash only
changes how many empty nodes stand above and below the ground. The ground is
a surface and crosses a column of nodes about once, so a column's cost is the
quantity that stays put. The table is conservative for the coarse squashes
(level 0 at squash 4 costs half its entry). A coarse node's cost is its mesh
and its late cover together (§9.25: four vertices and six indices for every
top that rises, in the node's own allocation); the rows for levels 1 to 3
were measured again with the covers in, 12% to 19% over the meshes alone.

**What holds it honest** is `the_capacity_holds_the_worst_selection_at_every_setting`:
it meshes the whole selection around the steepest seeded mountains at the
extreme settings (64 chunks at squash 1 is the largest; the first ring alone
the smallest) and holds the capacity the game builds its arena with against
the vertices, indices and node slots found. An overflow that still happens is
counted (`ArenaUsage::refused_inserts`, `refused_nodes`) and reported by
`--bench flight` as `ARENA OVERFLOWS:`, apart from `HOLES:` -- a hole from a
full arena is not a hole from a mesh that is still loading.

## §11 The voxel trees' CPU cost: a changed list is copied once (block 3.0b, [#392](../../issues/392))

R2 ([#332](../../issues/332)) landed with a GPU budget and no CPU budget, and
cost +0.039 ms of CPU a frame at the gate's ground eye (`BENCHMARKS.md` ⁸⁶).
From #392 on **every render issue carries a CPU/frame budget beside its GPU
one**; this one's is the issue's decision 2, and only that: **CPU/frame at
the gate's ground eye on the Linux machine at most 0.180 ms (the pre-R2
0.170 ms of ⁸⁶ plus 0.010 ms), the hill eye held to the same relative
bound, the median of three alternating runs, cold start, temperature
recorded -- not the best run.** The `TREES:` line is a diagnostic, not a
second budget: it times `prepare` alone, so it leaves out what the trees
also cost the CPU in the frame (the pipeline and bind-group binds and the
`draw_indexed` per model and trunk height in `scene.rs`), and a small sum
there does not meet the budget. The budget is read from `--bench gate`'s
CPU/frame of three binaries -- main, this PR's first commit (the old
`prepare` with the split), and its head -- alternated.

**Where the time goes is measured, not read** (decision 3):
`TreeArena::prepare` times its three parts and counts its work
(`TreeWork`: the frustum test over the tree-bearing nodes, laying out and
copying the contributing nodes' instances, handing them to the queue; nodes
tested and contributing, lists and instances written), and `--bench` prints
them as its `TREES:` line. A time cannot be asserted in a test; the counts
can, and are: a frame whose contributing nodes did not change writes no list
and no instance (`a_frame_with_the_same_contributing_nodes_writes_no_instances`).

**The lever taken is the one decision 3 names as the default: flatten into a
reused buffer without reallocation.** A changed list used to be made in
three copies and `heights + 1` growing allocations -- every contributing node
looked up again in the `BTreeMap`, each instance pushed into a `Vec` per
trunk height, those concatenated, and `write_buffer` copying the result --
on every frame the set changed, which under a turning camera is nearly every
frame. Now a node files its instances per trunk height when it is inserted,
the visibility pass keeps the nodes it found, and the list is written once
into the staging memory `Queue::write_buffer_with` hands out: one `memcpy`
per node and height, no lookup, and no allocation of instances. The bytes
and their order are the old ones, pinned before the rewrite over 1,000
seeded frusta (`the_list_is_the_one_the_old_flatten_made_over_1000_frusta`,
Rule 6), so no golden moves.

**Not taken, and why:**

- *The persistent per-node instance arena with a range list* needs one draw
  per contributing node and height where the backend has no
  `multi_draw_indirect`, and draws are the M3's constraint
  (`docs/PHASE1_ARCHITECTURE.md` §2). Decision 3 allows it only if measured
  cheaper on all three backends. It was not measured, so it was not built.
- *Folding the tree test into `ChunkArena::prepare`'s pass* is decision 3's
  lever for a dominant cull. The `TREES:` line is what says whether the cull
  dominates; until it does, the trees keep their own pass over their own
  (grown) boxes, through the one `Frustum::intersects_aabb` (Rule 5). A
  node's tree box is not its slot's box -- it is grown to the trees, and a
  sliding node's slot box moves -- so one pass would still test two boxes
  for every tree-bearing node in view; what it saves is the walk over the
  second map.

**Two defects of "the same ids, so nothing changed"**, found while pinning
it, each with a test that was red before the fix:

- a contributing node replaced under its id, or removed and inserted again
  in another slot of the origins buffer, kept its old instances on screen
  until the contributing set happened to change
  (`a_contributing_node_replaced_under_its_id_is_listed_again`);
- a cleared arena (`Renderer::clear_nodes`: the world was replaced) went on
  drawing the old world's trees, relative to slots that were other nodes' by
  then, until a new tree-bearing node came into view
  (`a_cleared_arena_draws_no_trees`).

A model's list is now written again when a node it was written from is
inserted again under its id (`ModelList::stale`; a binary search of the
sorted ids, so a node off screen costs no rewrite), and after a clear. What
the buffer holds is read back from the GPU and compared instance for
instance (`the_buffer_holds_every_instance_of_the_list_in_order`), which is
why the instance buffers carry `COPY_SRC`.

**The low flight's doubled hole frames were not the cull** (decision 1).
⁸⁶ guessed "trees appearing at the frustum's edge". Flown at R2's own commit
(`5fc5a4c`, low flight, 1920×1080, two runs each, with every closed hole's
pixel, frames and colour logged): 1,052 and 1,046 hole frames as it was;
1,030 and 1,036 with the frustum test switched off, so that every resident
node's trees are drawn on every frame and none can appear at an edge; 727
and 713 with the instanced trees not drawn at all; and 731 and 708 at the
commit before R2 (`4955e97`). On the Windows laptop, so the counts are not
⁸⁶'s Linux ones; the ratio is. The extra frames need the trees and do not
need the cull. Their pixels are not at the screen's edge either (32% within
5% of an edge with trees, 43% without: the class at the right-hand edge is
there in all of them, 450 to 500 holes a flight), and of seven holes
away from that edge whose frames were kept -- the frame before the hole, the
frame it opened in and the frame it closed in -- five are a pocket of sky
between a tree on a skyline and the ground it stands on: sky that is really
there, enclosed by canopy, trunk and ridge, which that metric's "land on all
four sides" read as inside land, opening and closing as the tree moves a
pixel. The other two are a notch in a skyline where two levels of detail
meet, the class the flight has without trees. No instance was missing in
any of the seven, and the count of kept frames with nothing where the
finished frame has land is the same with and without the trees (12 to 15).
The box the cull tests has been the node's grown to its trees since #334
(`TreeArena::insert`), pinned at the frustum's top and, from this PR, its
side. The metric has since been told the class apart, by drawing the same
frame without the trees' instances (`flight::holes_in_the_ground`, #461:
"a tree's outline, not counted").

## §12 The land is grown from its rivers (blocks 3.3 and 3.4, [#348](../../issues/348), [#352](../../issues/352))

**Designed, and tried outside the engine on 2026-12-15. Nothing of it is in the
game yet.** The owner agreed with the direction that evening (*"klinkt opzich
goed … denk dat je nu genoeg hebt om aan de slag te gaan"*). The numbers are
the prototype's: [`worldgen/worldmap.rs`](worldgen/worldmap.rs), one file, no
crates, not part of the build; seeds 1, 2 and 3; one thread of an Apple M3 that
was busy with other work. What has not been tried says so.

Where this section and `PROPOSAL_CLIMATE.md` §2.2a or the issues #350, #351,
#353 and #354 differ, this section holds (§12.9 lists where).

### 12.1 The idea

The earlier design took the height from noise and let the water find its way
down. Noise is full of pits: water stops in the first one, and the mountains do
not look worn by water. So it is turned round.

> **The height of a place is the cheapest climb from the sea to it, where a
> step costs its length times how steep the land may be there.**

One shortest-path search from every coast at once gives each place its height,
the neighbour its water runs to (the way the climb came from) and, summed back
down, how much land drains through it. Three things follow:

- **No river can run uphill, stop or loop.**
- **Both sides of a ridge agree on its height.** A ridge is where two climbs
  meet, in one computation. Growing terrain from a river tree failed elsewhere
  on exactly this point (`PROPOSAL_CLIMATE.md` §2.2a;
  `RESEARCH_RIVERS.md` has the sources and the ways that were compared).
- **It is the end state of uplift against erosion**, in which a river's slope
  falls with the land it drains (about `area^-0.4`). The owner would like "a
  whole geology through time" and feared it would be too much; this is where
  that geology ends up, without simulating the time.

### 12.2 What the owner asked for (2026-12-15)

- An endless world, and for every 16³ chunk exactly what must be there, with as
  little land around it loaded as possible.
- Ranges tens of kilometres wide, rising from sea level; peaks kilometres high.
  The highest mountain and the sea need not be reachable on day one.
- Lakes above sea level. Inland seas and deep depressions below it, with or
  without water or a river.
- A river is **one line**, always goes down, and winds. Waterfalls are welcome;
  it need not be navigable. A river nobody has touched must visibly flow the
  right way; what the flow does to a player is decided later.
- Humidity, temperature and height together decide what grows and how it looks.
  Less rain means smaller rivers and lower lakes. A large river through a desert
  makes a Nile landscape; a small one may dry up on the way.
- Maps are made in the background and never forced into one frame.
- Rock lies in layers that may run diagonally, with ores per layer: following
  one layer gives one or two ores, digging straight gives a bit of everything.
  *(2026-12-22: each ore has a layer of its own, §12.22.5.)*

### 12.3 Four maps, each made from the one above it

| Level | Holds | Node spacing | Region (64 × 64 nodes) | Margin: needed / used | One region |
|---|---|---|---|---|---|
| 0 | coasts, ranges, climate, trunk rivers | 16,384 blocks | 1,049 km | 24 / 32 nodes | 95 ms |
| 1 | main valleys, large lakes, closed basins | 2,048 | 131 km | 20 / 24 | 17 ms |
| 2 | side valleys, ridges | 256 | 16 km | 16 / 16 | 6.4 ms |
| 3 | streams, slopes | 32 | 2 km | 16 / 16 | 5.7 ms |

1. **Nodes** are a jittered grid with eight neighbours, and one diagonal per
   square (chosen by hash), so no two rivers can cross.
2. **A level climbs from its parent's rivers**: from their lines, at their
   heights, and from the sea, the lakes and the floors of closed basins. A cell
   a parent river crosses takes the point where the lowest river leaves it.
3. **The land gets steeper per level** (×2 to ×3.3), so a finer level never
   finds a way that undercuts its parent's river.
4. **A region is a pure function** of the seed, its parent regions and a fixed
   margin (§3). "Needed" is the margin from which the same nodes, computed from
   two windows, no longer differ.
5. **Heights are integers**: the search key is the height in 1/256 block, then
   the path length, then a hash. Positions and steepness are floats with
   `+ − × /`, `sqrt` and `floor` only.
6. **Regions are made on background workers**, ahead of the way the player
   moves and nearest first; a frame never waits for one. The cache is an
   accelerator only (§3). A patch or chunk whose region is not made yet is not
   started: its coarser parent stays drawn, and that one is there because it
   needs coarser maps only, which are made first (#350 decision 11). Estimate, from the costs above and the distances of
   §12.7: a cold start over the whole 262 km of view is about 800 regions, 5.4 s
   of one thread and 66 MB (82 kB a region once packed). Measured with the ranges
   in: 5.6 s of one thread, 1.5 s with four, 91 MB (`BENCHMARKS.md` ¹³⁶).

### 12.4 Steepness: plains, ranges, plateaus, volcanoes

*Status. Plain, range and plateau steepness: tried in the prototype, built in the
engine (#351 part 1). **Volcano: tried in the prototype, second variant (below);
taken for the engine by the lead (2026-12-16), which settles decision 4 of
[#351](../../issues/351); how large and how many volcanoes there are is the
owner's (§12.10).** The first variant of the volcano does not work.*

- One smooth field decides land or sea. Others decide how steep the land may
  be: plain, old range, young range, or the edge of a plateau (a steep ring with
  flat land inside). The prototype's values are its `PLAIN`, `OLD`, `YOUNG` and
  `BAND` tables.
- The steepness is multiplied by `area^-0.406`, with a floor per level. The area
  is only known after a climb, so each level climbs twice.
- **The height never reads the climate.** It uses the plain upstream area, not
  the water. So the climate may read the height (colder with height, drier
  behind a range) without a circle.

#### The volcano: the cone is a known function, the climb works on what is left

*Status: tried in the prototype (`VOLC=x,y,R,k[,s]` with `VA=1`, seed 1: one
on a plain, one in the sea); proposed for the engine.*

![A volcano on a plain and one in the sea: from above, from the ground, and across the crater](images/world/volcano.jpg)

The cone is not found by the climb; it is written down, and the climb only
finds what is left on top of it.

- **The cone.** A disc around a centre, mean radius `R`, height `Hv = k R`
  (`k = 0.32` in the pictures). `rho` is the distance over the radius in that
  direction; the radius varies about 14% with the direction (gradient noise on
  the unit vector, faded in over the first 0.3 R so the summit does not jump from
  cell to cell). `A(x, y) = Hv (1 - rho)^2` inside the disc and 0 outside, the
  same on every map level, minus a bowl of `0.36 Hv (1 - (rho / 0.09)^2)^2` inside
  `rho < 0.09`: the crater.
- **The climb.** The cost of a step from `u` to `v` is the ordinary cost
  (length x steepness x random) **plus** `max(0, A(v) - A(u))`. Not instead of
  it: a step sideways must still cost something (see "Tried first" below).
- **Lines** (`curve`): a river line is interpolated between its ends in
  `h - A`, and `A` is put back at every point. The height at the middle of an
  edge likewise. Both lowering rules of the climb stay on and compare `h - A`,
  so "a river is never above the land beside it" means above the land beside it
  *in the rest*, not above the cone.
- **Kept from the plain climb:** the area factor, eased to 1 inside the disc (to
  0 at 1.25 R) or it would flatten the cone along its streams; a node exactly at
  the centre on map levels 1 to 3 (else the lines of the level above pass under
  the summit); the sink of a closed basin, here the centre node of map level 1 at the
  height the climb gave it (`A` already holds the bowl). It passes down as a
  sink cell like any basin.
- **Steepness inside the disc** is 0.3 of the plain land's (the cone is carried
  by `A`, so this only makes the gullies); the valley model of the column
  uses 2.5 times, and takes the line off the cone as well, or the sides of a
  valley are cut as if the slope were flat.
- **In the sea:** the land field is lifted inside the disc, so the shore is the
  foot of the cone and the volcano is an island (`0.004 (1 - rho)` inside, falling
  away outside).
- **Margins:** map level 3 needs 24 nodes (not 16) with a volcano in the
  window; the others as in §12.3.
- **No lakes inside 1.15 R.** A lake caps the ground around it at its own level;
  on a flank that made a flat plateau with a cliff at the edge of its box.

| Seed 1, R 5 km, Hv 1,600 | plain | sea |
|---|---|---|
| Height above the foot against `Hv (1 - rho)^2`, rho 0.1 to 0.5 | 0.99 | 1.01 to 1.02 |
| Height at R/2 (target 400) | 396 | 406 |
| Crater: depth from lowest rim to floor, rim radius | 313 blocks, 0.083 R | 325 blocks, 0.085 R |
| Locality (24 places): map levels 1, 2 and 3 | clean from 16, 16 and 24 | clean from 16 |
| Flank columns (rho 0.15 to 0.9) with a step of more than 4 blocks to a neighbour | 0.023% | 0.022% |
| Most the ground rises above any place within 1,152 blocks (a square) | 815 | 819 |
| A map level 3 region, inside the disc against 3 R away | 9 ms against 8 ms | |

A cone of `Hv` alone allows at most `2 Hv / R x 1,152 = 737` blocks over 1,152
blocks; the crater's rim adds the rest.

**Tried first, and does not work: the cone as the steepness of the climb.** The
steepness `2 Hv (1 - rho) / R` makes the climb from the foot `Hv (1 - rho)^2`
with no `A` at all, and it did give a cone of the right height (0.94 of it) with
a crater of 245 and 252 blocks. It must not come back, because on a long steady
slope the maps stop being local:

- Each finer level climbs the cone again with its own random costs, so each comes
  out a little lower than the level above; a line of the coarser level then lies
  above the land beside it, the rule above lowers it, and the lowering runs down
  the whole flank to the edge of the window.
- A line is interpolated between two nodes of the coarser level, but the cone is
  hollow: at 2,048 blocks the chord lies about 67 blocks above the cone. That is
  the size of the cracks seen along the lines (up to 74 blocks).
- Result: map level 3 needed a margin of 96 (9,295 of 53,016 nodes wrong at 16;
  2,248 at 32; 461 at 64), a level 3 region cost 72 ms, and the flank showed cliffs.
- Tried against it, all failed: switching both lowering rules off inside the disc
  (the cascade goes, the margin of 96 stays); the exact cost, the height difference
  of the cone, instead of the ordinary cost (a step sideways then costs nothing,
  and the lowering rule flattens every line: terraces and a lake); a random cost
  of 0 inside the disc with 4% per level on the steepness (worse: 38,855 wrong at
  16, 8,575 at 96). **A cone whose cost is 0 in a disc must not come back either:**
  that is the same idea.

**Settled and open.**
- **No river line is drawn from a node inside the rim** (the bowl is a closed
  basin). In the prototype a river still runs out of the crater (1 wet node on the
  plain, 3 in the sea, because the nodes near the rim are climbed from outside);
  forbidding the climb into the bowl from outside changed nothing measurable, so
  the engine states the rule where lines are drawn. Whether a crater holds a lake
  comes with the lakes ([#353](../../issues/353)).
- **Smooth flanks: open, the owner's.** The ordinary steepness had to drop to 0.3
  to keep the height within 3% of the cone (2.5 gave 12% too high), so there are
  almost no gullies, only a few streams. Gullies are a question of look; the rock
  (§12.5) will break the flank up later. Nothing to build.
- **The faint plates in the crater wall** (where the climb from the sink and the
  climb from the rim meet) **and the small pit at the sink:** left; the rock and the
  blocks hide them.
- *Not tried:* the volcano's own rock (hardness 1 and no layers inside the disc,
  fading out over the last fifth of `R`); it and `ROCK=13` have not been run
  together. The cone starts at map level 1 (level 0 does not see it).

### 12.5 The rock is read during the climb

*Status: tried in the prototype (`ROCK=13`, [#519](../../issues/519), seeds 1000,
2000 and 3000); proposed for the engine, if the owner says yes. The far tilt is
out.*

This is the answer to the prototype's clearest fault: ridges of the same size
and spacing everywhere, and no cliffs.

- Rock is a stack of layers, each with a thickness and a hardness. The stack
  lies flat under plains and is tilted or folded where ranges rose. The rock at
  any `(x, y, z)` is a pure function of the seed.
- The climb runs from low to high. When it takes a step, the height there is
  known, and so is the rock. **The steepness of a step is its class times the
  hardness of the rock at that height.** A hard layer becomes a cliff, a soft
  one a bench, and a river crossing a hard layer gets a gorge or a waterfall.
- **It stays exact.** Along one step the slope depends only on the place and the
  height, so two climbs that enter it at different heights never cross: the
  lowest to arrive stays the lowest, which is all the search needs. The step is
  cut where it passes from one layer into the next, not at fixed distances, and
  rounded one way, so this holds in integers too.
- **Faults** are long thin lines of weak rock. Rivers will follow them, which
  breaks up the even spacing.
- **Ores belong to layers.** A valley cuts through the stack, so a gorge shows
  which layer lies where. Which ores, in which rock, is the owner's (§12.10).

**What was tried.** One function, used in three places. `w = h - tilt(x, y)` is
the height within the stack, `H(w)` the hardness there, `R(w)` the sum of
`dw / H` (a table, strictly rising, searched both ways in `O(log n)`). A climb of
cost `c` from height `h` is `up(tilt, h, c) = max(h, tilt + Rinv(R(h - tilt) + c))`:
in layer space it is the plain climb, in blocks steep where the rock is hard and
flat where it is soft. It rises with `h`, so two climbs never cross.

1. **The climb**, map levels 2 and 3 only (levels 0 and 1 span the whole stack in
   one edge and are unchanged). Each half of an edge gets the tilt at its middle;
   both halves are rounded once, as the sum is today. The shore start, the rule
   that a river is never above the land beside it, and the heights at the middle
   of an edge use the same `up`.
2. **The river's own profile** (levels 2 and 3): the drop between the two ends is
   spread in `R`, not by cost, so a river drops more where it crosses hard rock.
   The ends are exact.
3. **The column:** the plane through the nodes is fitted to their `R` values and
   turned back with the tilt of the column; the valley side is `up` from the river
   line. Ledges and cliffs come out sharp at the layer's own edge.

**The stack** (chosen, not derived): layers of 12 to 150 blocks, log-spread by hash
of their index; a third soft (hardness 0.45 to 0.65), a third middling (0.8 to
1.2), a third hard (1.6 to 2.8); then scaled so the mean of `1/H` over every
600 blocks or so is 1 (peaks keep their height). **Tilt:** folds where ranges
rose, `m (0.3 + 0.7 age) (1300 noise(7 km) + 450 noise(2.8 km))` along an axis
warped by noise; the median dip in the ranges is 13 to 16 degrees, 90% under 21 to
25, 99% under 31. **Faults:** lines of 12 to 45 km, a pure function of the 30 km cell
they start in, bent by noise; the steepness is 0.3 to 0.5 within 220 blocks, and
the tilt steps by 50 to 300 blocks across the line, fading to 0 at both ends.

**Why the far tilt is out (so that nobody puts it back).** A slow tilt of 1,200
blocks over 150 km breaks the locality proof. Seed 3, map level 2, stack plus far
tilt: wrong node heights at margin 12 / 16 / 20 / 24: 36 / 157 / 1 / 56 (of 51,230),
not converging; with the tilt scaled to 5% the proof is clean, at 30% clean from 16
except 8 flow areas, at 100% erratic. With every hardness at 1 the same tilt
changes nothing, so it is the layers together with the tilt. What probably happens
(inferred from the dependence on the amplitude, not traced node by node): a tilt
with one gradient over 100 km lets a soft layer run parallel to a long climb. A path
whose gain keeps pace with the rise of the layer stays inside the soft rock for tens
of kilometres at under half the cost, so which route is cheapest depends on where
it entered that layer, far outside any margin. Folds change dip direction every 3 to
7 km, so no conduit lasts. **Whatever the tilt, a gradient that stays the same over
more than the margin (24 nodes = 6 km at level 2) is to be avoided.**

**What did not work, and what surprised.**
- The flat stack alone changes little (a monotone remap of the heights); the look
  comes from the folds.
- Soft layers make a valley wall reach further than a cell's context holds: the
  first version had steps in the ground along cell borders. The context takes river
  lines from 5 nodes away, not 3 (the prototype does this only with rock on).
- Ledges: columns that stand 2 blocks or more out of their neighbours are 0.17 to
  0.85% (without rock 0.01 to 0.18%); on slopes under 0.35 there are 3 to 5 times as
  many, and one-column ledges appear. They are the layer edge, sharp by design, but
  in blocks they read as loose blocks on a slope.
- A layer's tilt shifts heights at low levels too: the valley floor in a plain lies
  19 blocks higher than before, and a gorge floor 16 lower; the mean of `1/H` keeps
  the peaks, not every path.
- Hard layers make near-vertical faces: 6.6% of a range over 60 degrees on seed 1.
  That share is a look decision for the owner.

**For the engine, if the owner says yes:** `ROCK=13` only; the constants above; map
levels 2 and 3 need a margin of 20 (not 16; 24 holds on all seeds); river lines in
the column context from 5 nodes; the tilt cached per node; the layer table `R` built
in integers or from fixed-point constants (the prototype uses floats and `powf`). Pin:
the hardness-one test (below), the locality test at the new margins, each seen red.

### 12.6 Water

- **Size.** Every node adds its area times a runoff that follows from humidity
  and temperature. A river's water is the sum down the tree, less what it loses
  in dry land. Its width follows from the water, its valley from the area.
- **Dry land.** A river that has lost its water ends there and does not start
  again without a tributary. Its valley goes on as a dry bed, so following it
  still leads to the sea or a basin (approved by the owner, 2026-12-15).
- **Flow.** Every river column holds the direction the water runs in and its
  height in sixteenths of a block. The surface lies in steps: a level stretch,
  then a block down, sloping over the last blocks before the step. The vertex
  format has room for both (`drop_16ths`, and `flow_dir` reserved for
  [#347](../../issues/347)). Where the bed is too steep for that, the step is a
  waterfall.
- **Lakes** are areas on the route where climbing costs nothing, so a lake takes
  the height of its outlet and the river goes on from there.
- **Closed basins** are extra starting points inland, with their own height.
  Afterwards the inside of their catchment is lowered by a function that keeps
  the order of heights and leaves the rim alone: the rivers still run down to
  the floor, the sea cannot run in, and the floor may lie far below it. The
  water level follows from what flows in against what evaporates, so a basin is
  full, half full, or a dry salt flat.
- **Below sea level is no longer the same as under water.** Only the column
  record (§2) says where water stands. Two places in `worldgen.rs` assume
  otherwise today: `WorldGen::water_top` decides from the surface's height alone,
  and `HIGHEST_WATER` is `SEA_LEVEL`, which a mountain lake breaks.
- **The rain shadow** reads the heights of level 0 only, because it looks 32 km
  upwind, further than the finer levels' margins (#361 decision 7; not tried).
- **Moisture** (#362) is the larger of the humidity and the nearness of water, less
  the height above that water. A river in a desert gets a green strip on its valley
  floor that stops where the land rises.

![A large river through a desert, 64 km wide](images/world/desert-river-64km.jpg)

### 12.7 Blocks and the far terrain

- The ground of a block column climbs from the river lines near it: 0.2 ms for
  a 16 × 16 tile. The banks are above the water by construction, so no levees
  are needed. One bank in 10,195 was not, which is a defect to fix.
- Detail under 32 blocks comes from the rock (ledges, scree) and fades to
  nothing at the water's edge. Caves and overhangs stay separate 3D work.
- **How far each level reaches.** The far terrain can only afford the coarse
  levels far away, and §9 asks for one ground at every distance. The mean of the
  finer level lies above the coarse node, by as much as its streams climb inside
  the cell, and **one factor per level says by how much**, in plains and in young
  mountains alike: `rise = f × steepness of the finer level × spacing of the
  coarser one`, with `f` = 0.138, 0.165 and 0.185 for levels 0, 1 and 2
  (`worldmap rise 1`; 23,500 cells). A coarse level is drawn with that rise added.
  What is left is how far one cell is off its own mean:

  | In young ranges, blocks | Rise (median) | Left over: median / 90% / 99% | The 90% is under a pixel beyond |
  |---|---|---|---|
  | level 2 instead of 3 | 31 | 11 / 32 / 57 | 30 km |
  | level 1 instead of 2 | 109 | 36 / 93 / 166 | 87 km |
  | level 0 instead of 1 | 178 | 162 / 306 / 388 | 286 km: never, the view ends at 262 |

  (A pixel at 1080 rows and 60 degrees is 0.00107 of the distance.) So level 3 is
  used out to 30 km, level 2 to 90 km and level 1 beyond; level 0 only feeds level
  1. **In the engine the switch goes by the width of the far quad, not by
  distance** (2026-12-16). A far quad is at most 16 pixels on any screen, so a
  left-over divided by the quad's width is what the eye sees, at any resolution.
  One pixel for the 90% asks for quads of 16 × 32 = 512 and 16 × 93 = 1,488
  blocks; quads are powers of two, so level 2 starts at 512 and level 1 at 2,048.
  At those two switches §9.2's definition test allows a 16th of the quad for 90%
  of the cells and an 8th for 99%. Nowhere else does it allow anything. *Not measured:* this compares single nodes; a surface drawn between them may
  do better. It needs the same slow-flight check as every other change of level.

### 12.8 What the prototype showed

*Status: the checks and the pictures of the first prototype (2026-12-15): tried. The rock and the volcano were tried on 2026-12-16 (§12.5, §12.4), and the prototype now holds the engine's fixes behind two switches: tried, with the proof below.*

![1,000 km](images/world/1000km.jpg)
![128 km: a range on the coast and the river behind it](images/world/128km.jpg)

| Check | Result |
|---|---|
| Downhill | 943,358 land nodes: 0 uphill, 0 stuck, 0 loops; 96–98% end in the sea, the rest in closed basins |
| Locality | no difference from the margins in §12.3; 12,800 columns on cell borders all equal |
| Undercut | level 1: 35 of 52,027 river nodes, 3 of them by more than 4 blocks, at the coast; levels 2 and 3: 0 of 593,096 |
| One line | 120 rivers dry up, 0 start again without a tributary |
| Basins | 156 with a floor below the sea (deepest −246): 0 connected to it below sea level; 2 have a way in 3 and 5 blocks under their rim |
| Longest river | 361 km; height every 40 km: 1161, 87, 71, 55, 42, 31, 25, 19, 7, 0 |
| Highest peak | 2,299, 3,270 and 2,075 blocks on the three seeds |

![16 km of mountains: every ridge about the same size](images/world/16km.jpg)

**Its known faults:** ridges of one size (the rock of §12.5 is the answer, tried but not decided); soft slopes up close, since
nothing is finer than 32 blocks; ranges are single curved ribbons; the green
strip has holes; a basin looks like a crater; half-full lakes are too small at
level 2, because their level is set at level 1; inland seas never came up, so
that rule is untested. Two shortcuts cannot stay in an endless world: the tables
of inland seas and plateaus cover ±4,700 km only (make them a function of their
cell), and the sea share is found by sampling (make it a constant).


**The rock (§12.5), three seeds.** The range is the strongest young range within
1,500 km of the origin, a 6 km square at 4 blocks, mountain columns only (range
weight over 0.5), slope over 4 blocks. Without rock, then with `ROCK=13`:

| | seed 1000 | seed 2000 | seed 3000 |
|---|---|---|---|
| over 45 degrees | 6.2% to 18.9% | 0.1% to 13.8% | 0.0% to 11.9% |
| over 60 degrees | 0.0% to 6.6% | 0.0% to 2.6% | 0.0% to 1.4% |
| valley depth p10 / p50 / p90, blocks | 39/97/355 to 44/124/349 | 38/103/292 to 38/107/324 | 39/84/306 to 38/102/334 |
| ridge distance p10 / p50 / p90, blocks | 344/720/1752 to 396/980/2220 | 412/848/2004 to 400/860/2256 | 372/776/2360 to 376/1008/2356 |
| highest peak of the large map, blocks | 2299 to 2310 | 3270 to 3268 | 2075 to 1994 |

Honest reading: there are far more cliffs. The *spread* of ridge distance did not
widen (p90/p10 5.1 to 5.6, 4.9 to 5.6, 6.3 to 6.3); the median ridge is 0 to 36%
wider and the valleys are 0 to 28% deeper at the median. What changed is the
character (benches, cliffs, broad dip slopes beside narrow ribs), not the spread.
Peaks stay within -4% to +0.5%. Plains hardly differ. Cost, one thread (ratios
only, the machine was not quiet): a map level 2 region 9.8 to 14.0 ms, level 3 8.6
to 15.0 ms (+40 to +75%, since the tilt reads the relief at every node, twice; the
engine would hold it per node); levels 0 and 1 unchanged by construction.

Proofs (`worldmap test`): the hardness-one test, every layer at 1 with the rock code
on and tilt and faults off, against no rock: map level 2, 38,917 of 38,930 land
nodes have the same height, the rest 1/256 block apart; level 3, 55,291 of 55,296;
none differ in the way down (not bit for bit: the float step `tilt + (h - tilt + c)`
is off by 1e-13 on a few nodes; in integers it is exact). With `ROCK=13` on all
seeds: 0 uphill, 0 stuck, 0 loops at levels 1 to 3; undercut unchanged at level 1
and 0 at levels 2 and 3; blocks, 0 of 10,051 banks lower than the water (1 without
rock), 12,800 border columns, 0 differ. Locality needs more margin with rock:
levels 2 and 3 need 20, not 16 (24 holds on all three seeds).

**The volcano (§12.4):** its table is there. In short, the second variant is clean
from margin 16 (24 on level 3), its flanks have 0.02% of columns with a step of
more than 4 blocks, and a level 3 region costs 9 ms.

**The prototype and the engine.** `docs/worldgen/worldmap.rs` is what the engine's
maps are compared with, so it has to hold what the engine fixed. Two switches, both
off unless set:

- `FIXES=1`, the engine's fixes of faults the prototype had: a river line's last
  cell stays with the line that goes on (else a seeded cell was left without a way
  down); rings of seeds give up being seeds and a dead end runs on into the lowest
  seed that does not lead back; a cell a seed's course runs into, with no way down,
  takes the lowest settled neighbour (`break_cycles`, `repair_dead_ends`, and a line
  in the climb); the rim of a closed basin is lowered by half its span, at most
  32 blocks, so no way in lies under it; node positions are rounded down to 1/256 block
  where they are made.
- `ENGINE=plain` or `ENGINE=ranges`, the engine's own constants where the prototype
  differs: no lakes, no plateaus, a constant sea share (0.045), an inland sea disc of
  6 steps, the basin chance without the climate, and plain or ranges steepness.
- `worldmap dump <seed> <level> <rx> <ry> <file>` writes one region as bytes: every
  node (position, key, middle height, area, line tangents, basin, way down, flags) and
  every basin.

**Proof:** 36 regions (one of each map level at three places: near a coast, inland, at
the first closed basin, on seeds 1000, 2000 and 3000), the prototype with
`ENGINE=ranges FIXES=1` against the engine's map code (ranges, no plateau rings, with the
rounding of #350 part 2): **36 of 36 byte for byte equal.** Before `FIXES` were ported
it was 34 of 36 (the two that differed were map level 3, seed 1000 region 473, 77 and
seed 3000 region 61, 3: a ring and a dead end). Without `FIXES` none of the 36 is equal,
since the rounding alone changes every region.

**With no variable set, the prototype gives main's output line for line:** `worldmap test 1`
and `test 2` are identical to the output of main's prototype except for two added lines,
the hardness-one check of the rock; three block maps (1,200 x 900 pixels) are identical
byte for byte.


### 12.9 What this changes in the issues

| Issue | No longer holds | Stays |
|---|---|---|
| #349 | nothing: it comes first | all of it |
| #350 | 1–3: height from continentalness, the drainage potential, dropping octaves per footprint | 4–8 (bounds now come from the regions), and the sea share question |
| #351 | 1–3 and 6: belts, plinth and `smooth_max` as heights. They become steepness | volcanoes, islands and the cap, in the form of §12.4 |
| #353 | 1–4 and 6: potential, receivers, sources, beds and lakes by flooding | 5, 7, 8 and 9: curved lines, the query, regions and cache, floats |
| #354 | 2, 4 and 6: carving, levees, lake masks | 1, 3, 5 and 7–10 |
| #361 | its place in the order: temperature and humidity are needed as soon as rivers are | its rules |

An issue's text is brought in line with this section before its block starts. The
five above were, on 2026-12-16; the others carry a note that says what changes.

**The order:** #349, #350 (three PRs: the maps, the machinery around them, the
game uses them), #385, #351, #519, #361, #353, #354, then #355 and #356.

### 12.10 Open, and the owner's

*Answered on 2026-12-21 and 22 (§12.22): the share of the sea and how dense the water is, which
ores there are and in which rock, whether the rock may make this many cliffs, what a volcano
is, and how common an inland sea is. Water that flows when somebody digs (block 3.2) he asked
for on 2026-12-23.*

- Where a world starts (proposed: on flat land, with the sea within a few km).
  On the default seed the origin is a mountain flank and the nearest sea is
  22.8 km away.
- How large and how many volcanoes there are, and whether their flanks are cut by gullies
  (#351, §12.4). How high the highest peaks may be.
- How much of the land is cold or hot (as built: about 15% polar and 20%
  tropical, §12.16), and how strong the rain shadow is.

### 12.11 Pinned by tests when it is built

Each as a property over several seeds, and each seen to fail once: the same
nodes from two windows; every river node lower than the one above it; no land
beside a river lower than its water; a dried-up river does not restart; no basin
floor connected to the sea below its rim; a cold cache and one warmed from far
away agree bit for bit, on every platform; and the cost of a region and of a
chunk as rows of `--bench worldgen`.

### 12.12 The maps as built (#350, part 1)

`crates/world/src/worldgen/map/` makes the four map levels as pure values of
`(seed, map level, region x, region z)` and the regions above them. Nothing in
the game calls it: no `WORLDGEN_VERSION` change, no golden, no cost in a frame.
Later parts add the cache and the column function (part 2) and make the game
use it (part 3).

| File | Holds |
|---|---|
| `hashing.rs`, `gradient.rs` | the integer hash; gradient noise from a table of sixteen gradients; `pow_m04` from `sqrt` alone |
| `land.rs` | the land field, and the inland-sea cells (a function of their own 196 km cell) |
| `steepness.rs` | the `Steepness` trait the climb asks, and `PlainSteepness` (the prototype's `PLAIN` x its roughness, eased in from the shore) |
| `lattice.rs`, `node.rs` | the jittered grid, one diagonal per square, `MapNode`, `NodeGrid` |
| `river_line.rs`, `seeds.rs` | a parent river as a line with heights; the cells it seeds in the level below |
| `edges.rs`, `climb.rs`, `level.rs` | what an edge costs; the search with an integer key; the nine steps of one level |
| `basin.rs` | closed basins, `deepen`, the rim and the floor |
| `region.rs` | a region of 64 x 64 nodes, `RegionBuilder` (parents first), `to_bytes`, `fingerprint` |
| `check.rs` | the walk down and the way in to a basin, for the tests and the example |
| `provisional.rs` | the owner's values, each marked `// PROVISIONAL: owner question in #350` |

**Where lakes and ranges go.** A lake is a stretch that costs nothing to climb:
`edges.rs` and `river_line.rs` have the one place each where a cost is summed and
say so. A range, a plateau ring or a volcano changes `Steepness::steep` and
nothing else; the test double of `tests.rs` (`RangesForTest`, the prototype's
ranges) is what proves the climb already copes with steep land.

**What was compared with the prototype.** With lakes, ranges and plateaus off,
and the prototype's sea share and basin chance set to the constants of
`provisional.rs`, a dump of one region per map level at three places (near a
coast, inland, at the first closed basin) on seeds 1000, 2000 and 3000, 36
regions, is byte for byte equal to the prototype's (`Region::to_bytes`: every
position, key, receiver, area, line tangent and basin). The inland-sea cells are
compared inside the prototype's own table (+-4,700 km), where the rule is the
same one; outside it the prototype has none and this has them.

**Three defects the prototype did not show, and the fix of each.** They are in
the maps of the prototype too; its four frames did not contain them.

1. *A node with no way down, beside a basin.* A river line's second-to-last
   point took the cell from the line that goes on whenever the two had equal
   keys and the line that goes on had been drawn first, leaving a seeded cell
   with no direction. Now the whole of a line's last cell stays with the line
   that goes on (`seeds.rs`). 0 stuck nodes on the sites (the prototype's rule
   left 81 at seed 1000's first basin, map level 3).
2. *Rings and dead ends on a flat course.* With steep land (the test double of
   ranges), a course cut down to one height beside a basin's floor can lie along
   the border of two cells; the cells then point at each other, or a seed has no
   way on. Rings of seeds give up being seeds; a dead end runs on into the lowest
   neighbouring seed that does not lead back, else gives up as well
   (`break_cycles`, `repair_dead_ends`). They fire on no plain site (the maps there
   are equal to the prototype's).
3. *A way in below a basin's rim.* The rim is the lowest pass the coarsest map
   found; the finer maps find lower ones. On map level 1, of about 700 basins per
   seed, 3 to 5 had a way in under the rim, by up to 9 blocks (the prototype: 2
   of 156, by 3 and 5). The deepening now works under `rim - min(span / 2, 32
   blocks)` (`RIM_ALLOWANCE`, chosen, not derived): over 2,160 basins on three
   seeds, none, by at least 1.6 blocks; on map level 2, 36 basins, none, by at
   least 23.

A fourth (`climb.rs`): when a seed's course is cut down into a cell that is no
seed (a repair gave it up) and no node has reached that cell, the cell takes the
lowest settled neighbour that does not run into it as its way down, instead of
ending with a height and none. Giving such a seed up as well was tried and
rejected: the release runs up the whole course, and where a course is flat that
reaches past the margin, so two windows then disagree. The case occurs in the
ranges tests (one seed), where a neighbour had reached the cell anyway; the unit
test of `climb.rs` builds the case by hand on a 6 x 6 grid and goes red without
the line.

**Open, found while building.** (a) The inland-sea rule as the prototype wrote it
(the whole disc of about 180 km around the centre on land) never fires: 0 cells
of 2,304 on each of six seeds. `INLAND_DISC_STEPS` is 6 (about 100 km; the sea
reaches about 60 km at most, so some 40 km of land stays between it and the
coast): 57 to 79 inland seas in 2,304 cells, about one per 1,100 km of world.
How often they should come is the owner's (`provisional.rs`). (b) The basin chance is one constant
(`BASIN_CHANCE`, 3.9% of the eligible nodes) where the prototype made it depend on
the aridity; the height may not read the climate. (c) The constant sea share
`SEA_BIAS` = 0.045 gives 44.8 to 45.6% sea on six seeds (the prototype found 0.039 to
0.047 by sampling).

### 12.13 The machinery around the maps (#350, part 2)

Still called by nothing in the game (part 3 switches `column` and the far terrain).

1. **One type, `Maps`** (`worldgen/map/maps.rs`): seed, steepness, land field and
   the cache; every new function is a method of it. `WorldGen` is `Clone` (no
   longer `Copy`), holds an `Arc<Maps>`, compares by seed and hands it out
   (`gen.maps()`). `WorldGen::column` and the rest are unchanged, so no second
   function with the same job exists in `WorldGen` meanwhile.
2. **The cache** (`cache.rs`): `Mutex<BTreeMap<RegionKey, entry>>`; an entry is
   being made or made; computing is outside the lock and a second thread that
   needs a region being made waits for it. Eviction is per map level (kept:
   16, 64, 512 and 1,536 regions, chosen), the least recently used by a counter
   in the cache, never one somebody holds an `Arc` of. Nothing observable depends
   on what is in it (`a_cold_cache_and_one_warmed_from_far_away_agree`).
3. **What is kept.** A region is the *ground* (position from the region's corner
   and the deepened height, three `i32` of 1/256 block, 12 bytes a node, with two
   bits and the lowest and highest of each square of 2 to 64 nodes: about 62 kB a
   region) and the *rivers* (the rest of a node, about 325 kB). Map levels 0 to 2
   keep both, being parents; map level 3 keeps the ground only, because nothing
   reads its rivers before #353. A 30 km view is about 700 regions of map level
   3: 44 MB, against about 230 MB with the rivers. Node positions are rounded
   down to 1/256 block where they are made, so this is exact, not nearly.
4. **The ground at a point** is the prototype's fitted plane (weight `(1 - d^2 /
   2.7)^3` over the 5 x 5 nodes round the point, `0.04` on the diagonal of the
   spread), on the nodes of one map level, in units of that level's spacing; no
   noise. At the coast and at sea the sea floor follows the land field (`k x 130
   km x 0.04` for `k < 0`; land is at least 0.3); the field is asked on every
   column of the coarse levels (a bay narrower than 1.6 spacings has no node at
   sea and would be land from afar) and on level 3 where a node of the window is
   at sea. The height out is the floor of 1/256 block, taken once.
   **On map level 3 the fit is made at every 4th block (`LATTICE`) and the
   columns between are the integer bilinear mix of the four corners, `((4-u)(4-v)
   G00 + u(4-v) G10 + (4-u)v G01 + uv G11) >> 4`:** a definition, not an
   approximation; on the lattice it is the fit itself, so a far quad of 8 blocks
   or wider equals the voxel ground at its corners exactly. `View::tile(min,
   max)` makes the lattice once; a column is then four reads, no lock, no fit.
   The difference with the direct fit over 99,000 columns (land, mountain,
   coast): median 0, 99% 2, largest 9 of 256 of a block (0.035 block). Levels 1
   and 2 are one fit a column. A `View` owns what it keeps (the regions as
   `Arc`s, a `NearSeas`, the maps by borrow or by `Arc` with `view_shared`) and
   is `Send + Sync`, so it can be kept in a value and sent to workers.
5. **`ground_lod(x, z, q)`:** `q <= 8` is `ground`; below 512 map level 3, from
   512 below 2,048 map level 2, from 2,048 map level 1, each with the rise of
   §12.7 added; the rises add up (map level 1 stands in for 2 and for 3). Only
   where it is land.
6. **`surface_bound(min, max)`:** the area reads the finest map level whose region
   is at least as wide (never a level-3 region for an area wider than one); the
   lowest and highest node of the pyramid squares that cover it and the nodes
   the fit reads, widened by `OVERSHOOT` (0.6) of their spread for the plane, and
   upward by what the finer levels can climb there (per node since the ranges,
   §12.14); a square with sea reaches down to -6,500. `OVERSHOOT` is chosen, not
   derived to the worst case, and the test is the judge. The low side is one 256th
   lower still, for the floor of the fit over nodes of one height (§12.19, item 12).
7. **Who makes regions.** No new thread pool (`threads.rs` shares the machine's
   threads): `wanted(eye, heading, reach)` lists the regions a view needs (coarse
   before fine, then nearest, then ahead), `make_next(&wanted)` makes the first one
   nobody has, parents first, `ready(area, q)` says whether `ground_lod` has what
   it needs. Which workers call `make_next` is part 3.
8. **The world's shape** (`a_world_of_continents_and_seas`): measured on 8 seeds
   of 512 x 512 km, every 1,024 blocks. The thresholds of the issue were never
   measured and do not hold on the field (23 to 37 km median distance to the sea
   against 8 to 18, 59 to 112 km at the 95th percentile against 40; land share
   0.45 to 0.63, mean 0.507). They are replaced by bounds that hold with room and
   notice a changed field: per seed land share 0.40 to 0.66, median distance
   45 km at most and 15 at least, 95th percentile at most 130 km, median sea at
   least 150 km across; over the 8 seeds the mean land share within 4 points of
   0.507. The field is not tuned; how far the coast should be is the owner's.
9. **Who remembers the inland seas.** `NearSeas::over(area)` keeps, for every
   196 km cell the area touches, the seas of the nine cells round it, once, behind
   a `OnceLock`; `LandField::sample_near` answers as `sample` bit for bit and a
   place outside the area takes the shared path, so the area is a speed and never
   a result. A region being made and a view each own one: no lock per sample.
10. **`make_next` has a cursor** (`Wanted`) that steps over what is made and
   never goes back: with everything made a call is one atomic load.
   `surface_bound_known` answers from what is made and never makes a region.

Seen red once, each (the run of `mutate3.py`, one defect at a time, restored after):

| defect injected, one at a time | caught by |
|---|---|
| a cache-dependent shortcut (smaller margin once the cache holds 3 regions) | `a_cold_cache_and_one_warmed_from_far_away_agree` |
| eviction may take a region somebody holds | `eviction_keeps_what_somebody_holds_and_drops_the_oldest_of_the_rest` |
| a thread that finds a region being made makes it again | `threads_that_need_one_region_make_it_once` |
| weight of a node squared instead of cubed | `the_ground_is_the_same_on_every_system` |
| the sea floor does not follow the land field | `a_bay_is_sea_from_afar`, `an_inland_sea_lies_where_the_rule_puts_one_in_the_maps_too` |
| no rise at the coarse levels | `the_ground_is_the_same_on_every_system` |
| the rises do not add up | `the_ground_is_the_same_on_every_system` |
| the bound's overshoot 0 | **nothing**: `OVERSHOOT` is protection that no test asserts; the bound has slack, and #351 measures it again on mountains |
| the bound always reads map level 3 | `a_bound_reads_the_finest_level_whose_region_covers_the_area` (instantly); also `a_bound_never_makes_a_region_...` by time only (the run does not end) |
| wanted lists fine before coarse | `wanted_is_pure_and_coarse_before_fine_then_near_then_ahead` |
| make_next makes the wanted region, not its parents first | first run: nothing; then `a_call_makes_one_region_and_the_parent_of_a_wanted_one_comes_first` |
| map level 3 keeps its rivers | `a_map_level_3_region_keeps_its_ground_only_and_exactly` |
| positions not rounded to 1/256 block | `a_map_level_3_region_keeps_its_ground_only_and_exactly`, `a_region_of_each_map_level_is_the_same_on_every_system` |
| switch to map level 2 at 256 instead of 512 | `ground_lod_at_8_and_below_is_ground_and_the_switches_are_pinned` |
| a view reads one node less on the low side | `a_bay_is_sea_from_afar`, `a_cold_cache_...`, `a_tile_is_what_single_columns_are` and others |
| a bay is land from afar (the field asked only at a coast) | `the_ground_is_the_same_on_every_system` only: **`a_bay_is_sea_from_afar` does not see it** (no bay narrower than the nodes among the columns sampled) |
| the lattice mix shifts by 3 instead of 4 | `a_tile_is_what_single_columns_are`, `surface_bound_holds`, `the_lattice_differs_little_from_the_fit_everywhere`, pins |
| a tile reads two corners swapped | `a_tile_answers_only_inside_its_rectangle`, `a_tile_is_what_single_columns_are`, `views_and_tiles_can_be_kept_and_sent` |
| the kept inland seas are those of the next cell | `the_land_sampler_is_the_field` |
| the cursor steps over one region too many | first run: nothing; then `a_call_makes_one_region_and_the_parent_of_a_wanted_one_comes_first` |
| `SEA_BIAS` moved by 0.1 | `a_world_of_continents_and_seas` and the pins |

Cost and size, `cargo run --release -- --bench worldgen` prints the `MAPS:` line
(a region per level, bytes, a tile column on land, coast and sea next to the
direct fit, `ground_lod`, a cold start with 1, 4 and 6 threads). On a quiet M3
(`BENCHMARKS.md` ¹³⁶): 53 / 8.8 / 4.4 / 3.8 ms a region for map levels 0 to 3, a
tile column 0.01 to 0.02 us against 0.10 to 0.16 for the direct fit, and a cold
start over the whole view 3.6 s with one thread and 1.0 s with four, 90 MB.

### 12.14 Ranges and plateau rings as built (#351, part 1)

`RangeSteepness` in `map/steepness.rs` is the prototype's `relief` and `steep`
(ribbons, age, `OLD`, `YOUNG`, the local variation) value for value, plus
plateau rings that are a function of their 230 km cell. Nothing in the game calls
it yet; the cap, the volcanoes and the rock are not in it. `RangeSteepness::new`
has ranges and rings, `RangeSteepness::ranges_only` ranges alone (what the
prototype comparison runs on).

**Compared with the prototype.** With plateaus off, 36 regions (three seeds, the
three sites, every map level) are byte for byte equal to the prototype's dump in
34 cases. The other two (map level 3, seed 1000 region 473 77 and seed 3000
region 61 3) are equal once the engine's own fixes of §12.12 (rings of seeds, dead
ends, the cell a course runs into) are switched off: the prototype has none of
them and those regions are steep enough to need them.

**Plateaus.** A cell decides once, from its hash: a jittered centre (0.2 to 0.8
of the cell), a radius of 23 to 50 km, an 80% chance, and the whole ring on land.
Two changes to the prototype's rule, because it let a ring reach the sea (the
ring's edge wobbles out to 1.46 radii and it tested sixteen places at 1.4):

1. *Land along the whole ring.* 32 rays from the centre, walked in 3 km steps;
   every place within 6.5 km (the ring's half-width) plus 8 km of the ring's edge
   must have a land field above 0.06 **with the inland seas** in it. At seed 1000 this
   leaves 25 plateaus in 256 cells, about one per 730 km of world.
   *PROVISIONAL: how common plateaus are is the owner's.*
2. *Inside a ring the land is plain.* The range weight is multiplied by
   `1 - inside`, where `inside` rises from 0 on the ring's edge to 1 one
   half-width in. Without it a range crossing a plateau left 170 blocks of
   relief in 512 blocks inside it (limit 120). *PROVISIONAL: design decision 2
   read literally; the owner's.*

**The margin of map level 3 is 24 nodes, not 16** (`MARGIN`, `mod.rs`). A ring is
a steep wall; with it, two windows of 16 and 24 nodes disagree at map level 3
(seed 3000 region -122 73); 20 is enough there, 24 is used. The cost is about
1.36 times the window area at that level. The other levels showed no
difference from 12 nodes beyond what was already proved.

**Cost** (release, ms a region at (0, 0), seed 1000, best of three, noisy): plain
115 / 11.5 / 5.6 / 7.4 for map levels 0 to 3; ranges 131-145 / 16-18 / 6.6-6.9 /
8.1-8.8; ranges and rings 203 / 20 / 9.1 / 9.0. The rings' part is mostly the
one-off decision of each cell (a few thousand samples of the land field); the
cells are remembered. On a quiet M3, in turn with plain land (`BENCHMARKS.md` ¹³⁶):
83 / 14.5 / 5.8 / 6.0 ms against 53 / 8.8 / 4.4 / 3.8, and a cold start over the
whole view 1.5 s with four threads against 1.0.

`RangeSteepness` is `Sync`. A region makes one `Near` over its window (an
`OnceLock` per plateau cell, each holding the nine cells' candidates); only the
shared land field and the table of decided cells sit behind a `Mutex`, taken
when a cell is new to a region. A place outside the `Near` takes the shared
path and gives the same bits: the area is a speed, never a result.

**The bound over ranges.** What the finer levels can climb above a node depends on
the place, not on a constant: a plain cell climbs tens of blocks, a young range
over a thousand. The `Steepness` trait gives `climb_above(near, level, x, z,
coast)`: the sum over the finer levels `m` of `steep(m) * SPACING[m - 1]`, times
`REACH` (0.85, chosen, not derived). Map levels 1 and 2 keep it per node, in
1/16 block, and the `max` of every square of their pyramid is the highest of
`height + climb`, the `min` the height; a bound that reads single nodes reads
the same sum. Map level 3 has nothing above it; map level 0 has nodes 16 km
apart, so a whole range fits between two, and it reads one constant, the sum
over the steepest table (`TOP`, 1.28 times the young range or ring, 1.95 times
plain), only for areas wider than 131 km. `REACH` is measured by
`reach_covers_the_climb_of_the_finer_levels`: over the 24 steepest cells of
map levels 1 and 2 round the places of three seeds, the least that covers
the finest ground is 0.45 to 0.68, and `REACH` is 1.25 times the worst.
`surface_bound_holds` takes areas of 32 to 131,072 blocks round the places of
three seeds: no sampled surface is outside the bound, and over lowland up to
16 km wide the bound's top is at most 67 blocks over the sampled top (the limit
is 128); no lowland area wider than 16 km turned up. Land stands at most 595
blocks above land within 1,152 blocks (the 20 steepest cells of map level 1
of two seeds, ground read every 64 blocks; the limit is 1,024).

`downhill` walks to the sea across region borders, so the "lower than the one
above" tests are also a locality test; worth knowing for the rock.

One finding stays open (draft issue, for #353): a river that was cut down takes
the rest of its course down with it, without limit. Two windows of a trunk river
near the sea agree only from a margin of about 74 nodes (70 gives 61/256 block
of difference). Proposed answer: river water less than one block above the sea
is drawn at sea level.

### 12.15 The rock layers (#519)

Nothing in the game asks for rock: `RangeSteepness::with_rock()` switches it on,
`Maps::with_rock(seed)` builds maps with it; no version bump, no golden, no block, no
ore. The look (how many cliffs, how steep, whether one-column ledges are smoothed) is
the owner's; every number below is provisional and none was changed for taste.

1. **`map/rock.rs`, in integers.** A stack of layers (12 to 150 blocks from a
   constant table of 64 log-spread steps; a third soft with `H` 0.45 to 0.65, a third
   middling 0.8 to 1.2, a third hard 1.6 to 2.8; then `1/H` scaled so its mean over
   every ~600 blocks is 1 and clamped at `H >= 0.45`). Heights are 1/256 block, `1/H`
   is 16.16, `R(w)` is an `i64`, strictly rising. `rinv(r(w)) == w` exactly;
   `up(tilt, h, cost) = max(h, tilt + rinv(r(h - tilt) + (cost << 16)))` rises with `h`
   and with `cost` (100,000 hashed triples), so two climbs entering an edge at
   different heights never cross and the search stays exact. The table is pinned.
   **Decided, with the reason:** the **table of 64 thicknesses** is there because no
   `powf` may run in the simulation; the **floor `H >= 0.45`** is the brief's and comes
   from `ROCK_DRAFT.md`: without it a soft layer lets a climb run so steep that the river
   lines must come from further out and locality is lost. Both differ from the
   prototype's continuous thickness and unclamped `1/H`; see the comparison below.
2. **The tilt**, one `i32` a node (1/256 block), made in the call that makes the node's
   steepness (`Steepness::node`, one reading of the relief) and **stored per node**
   (`MapNode::tilt`, `Ground`): the folds of the prototype,
   `m (0.3 + 0.7 age) (1300 n(7 km) + 450 n(2.8 km))` along a warped axis, plus the
   throw of the faults. The far tilt of the draft (`ROCK` bit 2) is **out and must stay
   out**: a tilt with one gradient over more than the margin lets a soft layer run
   parallel to a long climb, and the locality proof breaks.
3. **Faults**: a pure function of the 30 km cell (nine cells, a few hashes each; no
   lock was needed). Steepness x 0.3 to 0.5 beside the line, the tilt steps 50 to 300
   blocks across it, fading at both ends and with distance. The direction is a hashed
   vector made unit with a square root, not an angle: no trigonometry in the
   simulation. The two bend noises do not depend on the line: made once per call, and
   only when a line is in reach (bytes unchanged, the pins are the proof).
4. **The seam in the climb**: `trait Rise { up(from, to, h, w, fac) }`. `PlainRise` is
   the old sum with the one rounding per edge (every pin of the plain world is
   unchanged, it is no slower). `RockRise`, on map levels 2 and 3 only, rounds the
   edge's cost once as before, splits it in two whole parts and lifts each half through
   the layers at the tilt in the middle of that half, `(3a + b) / 4` from the near
   node; the shore start (`start_at_sea`) and the rule that a river is never above the
   land beside it use the same `up`. The halves are handed over starting at the node
   being settled (they cost the same today, so no result depends on it yet).
5. **Places that add a cost to a height, all done.** The climb's edges; the shore
   start; a seed's way down and "never above the land beside it"; the height in the
   middle of an edge (`finish_node`); **the drop along a river line**, spread in `R`
   at the tilt in the middle of the piece (`river_line::part`, map levels 2 and 3);
   **the fitted plane of the ground**, fitted through the nodes' `R` and turned back
   with the tilt of the column (`Maps::ground_parts_with`). The region bytes carry the
   tilts only where there are any, so a plain world's bytes are unchanged.
   **Across a fault a node is seen in the rock of the column's own side** (`rock::Side`,
   #357): the tilt goes over by 50 to 300 blocks within 50 there, and with each node in
   its own side's layers level land got a trench of up to 60 blocks along the fault and a
   ridge of up to 80 beside it. Of 160 km2 of land in four worlds up to 0.25% lay more
   than half a block under every node that it is fitted through; now 0.001% at most does.
   Farther than some 110 blocks from a fault nothing changed, to the bit.
6. **The fold on a coarse lattice (map level 3).** The fit is made every 4 blocks; the
   tilt it needs is the folds (smooth over kilometres) plus the throw of the faults (a
   step over 50 blocks). The folds are made at the corners of 16-block cells and mixed
   bilinearly between them (a tile makes each corner once for sixteen fits); the
   faults stay exact. The same `fold_mix` serves the direct fit and the tile, so they
   agree to the bit, and one `Tilts` over an area serves the fits and the rivers' banks. The ground differs from the exact fold by at most 7/256 block
   (`the_folds_on_a_coarse_lattice_...`, three seeds). Map levels 0 to 2 are exact.
7. **Margins** (for every world, also without rock: the window is one). `MARGIN` goes
   from `[32, 24, 16, 24]` to `[32, 24, 20, 28]`. With the rock, map level 2 needs 20
   nodes (16 fails in 1 of 6 sampled regions) and map level 3 needs 28 (24 fails in 1
   of 12, seed 3000 region -9 8, with faults). A window is `64 + 2 margin` nodes a
   side, so a **plain region costs 104^2 / 96^2 = 1.17 times the nodes at map level 2
   and 120^2 / 112^2 = 1.15 times at level 3** (the climb is linear in nodes); levels 0
   and 1 are unchanged.
8. **The bound.** `climb_above` multiplies by the stack's hardest layer
   (`Stack::max_hardness`). With the rock on: `surface_bound` has no surface outside
   it (3 seeds x 18,000 samples); over lowland up to 16 km wide it is at most 81 blocks
   above the sampled top (limit 128); `REACH` needed at most 0.38 (limit 0.68).
9. **Proofs** (`tests_rock.rs`, `level.rs`): `hardness_one_is_the_old_world` (all layers
   1, tilt on, a mountain's regions at map levels 2 and 3 byte for byte the plain ones,
   three seeds), `the_rock_changes_the_mountains`, the same nodes from two windows, every
   node lower than the one above it, a window of 12 is not enough (red), `cliffs_exist`
   (the share of mountain columns over 45 degrees at least doubles: seed 1000 0.01% to
   8.6%, seed 2000 0.00% to 0.9%, the first mountain region of each; seed 2000's first
   regions are low, hence the floor of 0.5%), the middle of an edge through the layers,
   the coarse fold, and `rock_regions_are_the_same_on_every_system` (six pinned
   fingerprints, three seeds x map levels 2 and 3).

**Comparison with the prototype's `ROCK=13`** (18 regions at map levels 2 and 3, three
seeds; `compare_rock.py`; floats, so not byte for byte). The prototype copy was made to
match on what differs by decision: thickness from the same 64-step table, fault
direction as the hashed vector, `1/H` clamped at 0.45, plateaus, lakes and the sea share
undone (as for the ranges). Then 0 to 99 of 4096 nodes per region differ by more than
half a block, most by under 7 blocks; the largest is 102 blocks, in one region
(seed 1000, level 2, region -2 1) that already has 93 nodes off in the plain baseline.
At map level 3 at most 14 nodes, at most 17 blocks. Without the matches: the table's
floor-bias makes layers 2% thinner and drifts boundaries by about 20 blocks; the missing
clamp made R diverge below -60 blocks and put 1,000 nodes of seed 3000 off by up to 120
blocks. Both are named causes, not defects.

**Cost.** One tile column at map level 3 in the mountains (ns, release, a shared Mac under
load, so the ratio is what counts): plain 14.6, with rock 29 (2.0 times; 2.7 times before the
fold lattice). A direct fit costs 0.2 µs plain, 1.0 µs with rock (four fold corners): the
game asks for tiles. **Bytes** with rock: +4 per node of map levels 2 and 3, so a region of
level 2 365,565 to 381,949 and a region of level 3 62,461 to 78,845 bytes (+16.4 kB each);
a view of 17 x 17 level-3 regions is about +4.7 MB, on the 90.6 MB of the view with ranges.
Bench rows: **TO MEASURE** (the lead).

**Picture**: `lead/scratch/frames-1216/steenlagen-engine.png`, the engine's maps at the
prototype's place (seed 1000, the best young range, 16 km): over 45 degrees 1.8% plain, 17.5%
with rock; over 60 degrees 0.0% and 4.5% (samples 20 blocks apart).

Seen red once, each (`mutate_rock.py`, one defect at a time, restored after):

| defect injected | caught by |
|---|---|
| the second half of an edge rounded on its own | `hardness_one_is_the_old_world` |
| rinv one block too high above the table | `rinv_undoes_r_exactly_and_r_is_strictly_rising` |
| rinv rounds up inside a layer | `the_table_is_the_same_on_every_system` |
| the half-edge tilt is the far node's | first run: nothing; then `a_rock_edge_rises_through_each_half_at_its_own_tilt` |
| margins 12 at map levels 2 and 3 | the window tests |
| the bound does not ask the rock | `reach_covers_the_climb_of_the_finer_levels_with_the_rock` |
| the middle of an edge ignores the layers | first run: nothing; the test written for it (`the_middle_of_an_edge_rises_through_the_layers_...`, which also compares with the far node's tilt) was not mutated again after `mid_key` was split out |
| the edge halves are not turned to start at the settled node | nothing, **equivalent**: the two halves cost the same today |
| the fit forgets the nodes' tilt | `reach_covers_..._with_the_rock`, `the_bound_holds_with_the_rock_too` |
| the fit turns back without the column's tilt | the same two |
| the river line spreads its drop in blocks | the pins only (`rock_regions_are_the_same_on_every_system`) |
| the region bytes leave the tilts out | the pins only |
| faults do not thin the steepness | the pins only |
| no fold tilt | `a_window_of_12_nodes_is_not_enough_with_rock`, `cliffs_exist`, the pins |

The pins alone see three of these; they are the fingerprints of whole regions, which is
what a change in the line drop, the bytes or the steepness changes.

### 12.16 The climate as data (#361)

Read by the water of the maps (§12.17) and by the search for where a world starts (item
7); nothing a frame draws reads it yet: no `WORLDGEN_VERSION` change, no cost in a frame.
`worldgen/climate.rs`, as the issue's decisions 1 to 4 say, with these changes and
findings.

1. **The type and the lattice** as decided: `Climate { t_sl, amp, wet, wet_amp }`, four
   `i32`, a lattice point every 256 blocks, bilinear in integers (weights out of
   256 x 256, rounded half up by `div_euclid`), so a column is four reads. The noise is
   the maps' own `gradient_noise` (Rule 5), in `f64`, quantised once at the lattice
   point; only `+ - * /`, `floor` and exact min and max.
2. **No cache in this version** (a change to decision 2, decided by the lead). A
   `ClimateView::over(maps, min, max)` makes the lattice points of an area once and
   `view.at(x, z)` is four reads; a chunk needs 2 x 2 points, a map region of 16 km
   65 x 65. What a point costs (`climate_map -- time`, on a quiet M3, `BENCHMARKS.md`
   ¹³⁶): **1.5 us a lattice point** in a region-sized area (6.4 ms for the 4,225 points of
   a 16 km region), 17 us for a chunk (4 points and the 36 heights the shadow reads), 6 ns
   for `at(x, z)` on a view. The first call also makes the regions of map level 0 (0.35 s
   for the first one of a seed, 1,049 km wide, shared by every other reader of the maps).
   That is nothing a frame sees; **a cache is added when a bench row says it is needed, not
   before.** `--bench worldgen` prints what it costs as a third line, `CLIMATE:` (a region
   of 65 x 65 points, a column alone as the spawn search asks it, a column on a view;
   `BENCHMARKS.md`, the climate's table).
3. **The rain shadow reads map level 0 only**, as the fitted plane between its nodes
   (`View::ground` of map level 0, not the nearest node, which would show steps of 16
   km), and so does the ground height `amp` reads (the issue says `column_lod(x, z,
   256)`, map level 3; level 0 keeps the rule that the climate reads one map level and
   the water of every level can be made from it with no loop; the error is a few
   centi-degrees: 0.15 per block of height, the ground of a lattice point being known to
   some tens of blocks). The eight samples of the shadow, 4,096 blocks apart, are the
   heights of the lattice points 16, 32, ... 128 columns west, so every height of an
   area is read once (`every_height_is_read_once`); the sea floor counts as zero, so a
   coast is not a cliff. A shadow of `s` blocks takes `3 s / 4` per-mille, at most 600 (it was `s / 4`; see below).
   **The ground it reads is `View::ground_lod` of map level 0, not `ground`**: the
   plane alone gives ranges a p99 of 640 blocks (max 1,380; seeds 1000 and 3000, 2,000
   km squares), with the rise that stands in for the finer levels 1,100 to 1,200 (max
   2,000); still map level 0 and the steepness, both pure, so no loop. Reverting is one
   word in `ClimateView::over`. The shadow is tried on a ridge of its own
   (`the_lee_side_is_drier_behind_a_ridge`) and on real ranges
   (`the_lee_side_is_drier`, see below).
   **Measured, not met:** a crossing is a crest of that ground at least 600 blocks high
   and 400 higher than the ground 12 km to either side, with land 20 km to either side;
   602 crossings along +x over 8 seeds. The humidity 20 km behind is at least 150 under
   the humidity 20 km in front in **26%** with no shadow at all (so most of what the test
   sees is the noise of the humidity field over 40 km), **43%** at the issue's factor
   1/4 (one per-mille for four blocks), and **67% (406)** at the factor 3/4 that is now
   in (`SHADOW_QUARTERS = 3`, decided by the lead: the factor gives way to the 80%).
   The issue's 80% is still not met: the cap 600 is not the knob (900 changed nothing),
   a bigger factor would be. The guard that runs in CI is a smaller set (153 crossings,
   72%, threshold 55%, about ten seconds); the big one,
   `the_lee_side_is_drier_on_500_crossings`, is `#[ignore]` with its numbers. A look of
   the world: the owner's.
   *(Both are gone since the ten lands: they measured the noise. The rule itself is
   asked, `a_range_dries_the_land_behind_it`, `BIOMES.md` §4.4.)*
4. **The tables are read from quantiles.** The temperature field (domain-warped fbm of
   three octaves, wavelength 196,608, warp 98,304 x 40,000) and the humidity field (163,840,
   warped by a field of its own) are mapped to centi-degrees and per-mille by a
   piecewise-linear table whose knots are the quantiles of the field
   (`climate_map -- quantiles`, 8 seeds), so the shares do not depend on how the octaves add
   up. PROVISIONAL: owner question in #361 (option (a), 15% polar, 20% tropical).
5. **What it gives** (`climate_map -- shares`: eight seeds, a 6,000 km
   square each, the land points of a 25 km grid, 54.6% of the points; no ranges yet, so no
   shadow): **14.9% of the land is polar** (`t_sl < 0`), **19.6% tropical** (`t_sl > 2,200`),
   **14.7% dry** (`wet < 250`) before the ranges; **with the ranges and the shadow in, 20.8%
   dry** (polar and tropical do not move), a number for the owner's question, each within 1.5 points between seeds. Zones: the median
   distance between two crossings of freezing is **74 km** (1,000 lines of 1,000 km over 8
   seeds, `zones_are_large` asks for 50), between two crossings of 14.5 degrees 100 km.
   *(With the ten lands every length here is half of it, and the test asks for 30:
   `BIOMES.md` §13.)*
   `climate_map -- map <seed> <x km> <z km> <km> <dir>` draws the pictures (temperature,
   humidity, the swing, land and sea, and a rough preview of the two together:
   cold under 2 degrees at the ground, desert under 250 per-mille, steppe under 400,
   tropics over 22 degrees and from 400; a preview, no biome decision). Where cold runs
   straight into tropical (`climate_map -- strip`, along lines in x and z, 5,178 places
   over 8 seeds) the strip between under 2 and over 22 degrees is 22.5 km wide at the
   narrowest 1% (13 km the narrowest, 30 km at 5%, 83 km the median); a number for the
   owner's question, no change.
6. **The two sets of wavelengths** (decision 3's open
   comparison, same seeds, same land points): the issue's field against the prototype's
   (`temperature 15 + 16 x noise(780 km) + 2 x noise(140 km)`, humidity from noises of 560,
   120 and 22 km). The prototype's temperature never goes below freezing anywhere (0% of the
   land polar, 8.6% tropical; the median zone at 14.5 degrees 360 km wide against 100 km;
   its humidity 17.4% dry), so it has no cold region at all: the river maps of §12.8
   were made without one. **The issue's wavelengths are kept**: they give the shares of
   option (a) by construction (the tables are read from quantiles, so *any* wavelength
   would; the shares do not tell the two apart) and zones of 74 to 100 km, where the
   prototype's are 3.6 times wider. If the pictures show the zones too small, the
   wavelengths are two constants (`T_WAVELENGTH`, `W_WAVELENGTH`) and the tables do not
   change; how large a zone is is a look of the world, the owner's.
7. **A world starts on temperate land** (decision 5; #356 decision 4; built after the
   game took its land from the maps, #537). `Server::world_spawn`'s candidate test (#350
   decisions 8 and 9: the gentlest of the first 64 land points of rings 256 apart) asks
   for land *and* `Climate::is_temperate` at the ground the point stands on: an annual
   mean of 8 to 20 °C there (`TEMPERATE_T`) and a humidity of at least 350
   (`TEMPERATE_WET`). The open column the search then finds round the candidate, up to 64
   blocks away and on other ground, is held to the same rule, so the claim is about where
   a player stands and not only about where the search began.
   **Order, for cost, not for the answer.** The walk from a cold or dry origin to the
   nearest temperate land crosses land on the way, and asking the fine ground of every
   point of it makes a level-3 region for each 2 km of it. So a point is asked, in turn:
   - the climate's noise alone (`climate::may_be_temperate_above_sea`, no region): a no is
     exact, because at or above sea level the annual mean is at most the sea-level one
     (it only cools going up), and the humidity at most the noise's plus the 200 the
     coasts add (the rain shadow only takes away);
   - the coarse ground, as #350's land test asks it;
   - the climate at any height within `SPAWN_TEMPERATE_MARGIN` (512 blocks) of the coarse
     ground (`Climate::is_temperate_between`, exact for a range: the annual mean falls 0
     or 1 centi-degree a block, so it takes every value in between);
   - the fine ground.

   The margin is measured, not derived: over 17 seeds and 206,000 land points 256 apart
   out to 16 km the fine ground stood between 200 blocks under and 305 over the coarse
   one. A margin too small would only pass over a temperate point, never let a cold or hot
   one in; `the_candidate_test_gives_the_answer_of_the_fine_ground` checks every point of
   the rings within 6 km of three worlds round the edge of the band (the default world,
   seed 0, and seed 677, the first whose origin is polar), and that each early question
   turned land down there.
   **The rings reach 128 km** (`SPAWN_TEMPERATE_REACH`), twice the 64 km of land alone: a
   cold or dry zone can be wider than that. Measured: over 1,000 seeds the nearest
   temperate land lay within the rings of 64 km for 999 of them, and on the ring 75 km out
   for seed 639, whose origin is a desert (its start was the nearest land, humidity 16,
   before the reach was raised).
   **What it does.** Over 1,000 seeds (`every_spawn_is_temperate_on_1000_seeds`,
   `--ignored`, seven minutes) every start is temperate: annual means from 8.00 to 20.00
   °C (median 12.7), humidity from 350 (median 600). Half of the starts lie within 4.6 km
   of the origin, 90% within 24 km, the farthest 82 km out (seed 639). The run without the
   noise question gave the same column for the other 999 seeds. A cold search makes a
   median of 4 level-3 regions, as before, and 41 at most (seed 84; 13 before).
   **The default world's start moved 2.1 km**,
   from (0, 768) to (1792, 1792): the old one was too dry (humidity 317). The new one is
   still what #350's test asks of it (relief 60, at its bar; the sea 2,250 blocks off;
   ground 743 over the start within 25 km), and the survival replay runs every station
   there, its hash re-pinned (with the climate taken out of the search it hashes to the
   old value again). **Before this, 398 of the 1,000 starts were not temperate** (the
   same run with the climate taken out of the search): 267 too cold, 57 too hot, 102 too
   dry, some of them two at once; 23 stood below freezing.
   If no temperate land with open ground lies within the search's 128 km, the world
   starts on the nearest land as before, and the log says so; no seed of the 1,000 does.
   Moisture (decision 8) is #362's.

### 12.17 The water of the rivers as data and a query (#353, part 1)

`worldgen/map/water.rs`, `rivers.rs`, `river_line.rs` (the water on the four map levels)
and `worldgen/hydro/` (the query). Lakes and basin levels are the second part. Nothing
in the game calls the query yet; the maps make the water with their regions (a switch
on the builder, on by default). No `WORLDGEN_VERSION` change: the heights are the
maps' own, bit for bit (the existing region pins pass unchanged).

1. **The water is a column of each map region.** Every node gets area, runoff and the
   water that reaches it (the area times the runoff, less what dry land takes on the way:
   `(sqrt(q) - KAPPA * arid * length / km)^2`; `QSTART` 75, `QEND` 40, `KAPPA` 2,
   PROVISIONAL, the prototype's). A node is never wet, wet or dried up, with the
   hysteresis of the issue; a dried-up river does not start again. What the region keeps
   is the sparse `RiverList` (wet and dry nodes, and the "guests": the main upstream
   node of a river that starts), 80 bytes a node.
2. **The climate lattice.** The humidity and the sea-level temperature of a node are
   mixed from the corners of a lattice, `LATTICE_NODES = [1, 4, 8, 16]` nodes apart per
   map level. **Level 0 is one corner per node, mixed: not the node's own climate**
   (decided by the lead; exact at the corners, bilinear between). Cost with the water in
   against without (CPU time, `map_water time ranges 1000`, load about 6), and the
   error against the exact climate (`lattice_against_exact`):

   | Map level | With water | Without | Cost | Budget | Land nodes in another state | q error median / p90 |
   |---|---|---|---|---|---|---|
   | 0 | 299 ms | 222 ms | +34% | 40% | 1.87% | 0.054 / 0.37 |
   | 1 | 35 ms | 32 ms | +9% | 25% | 4.09% | 0.062 / 0.47 |
   | 2 | 15 ms | 13 ms | +15% | 25% | 0.94% | 0.026 / 0.11 |
   | 3 | 19 ms | 18 ms | +5.6% | 25% | 0.02% | 0.004 / 0.033 |

   The 40% at level 0 is the lead's (a region there is dominated by the climb); the
   water reads the ground of map level 0 (`ground0_area`, derived from what the mix
   reads), which was the cause of nine reds met on the way.
3. **The query.** `Hydro::{near, near_lod, near_into, near_area}` give a `Near`: pieces
   `{level, gx, gz, arm, first, len}` over `PiecePoint {x, z, bed, q, state,
   half_width}`. A piece is a line the maps drew: the query draws it again from the
   lists with `river_line` (the climb's own function; one rule, `line_mode`, shared with
   the seeds), from the middle of the edge into a node to the middle of the edge out of
   it (the open question of decision 5: middle to middle). Order fixed (level, region,
   node, arm); pure.
   **A question is answered from one map level: `lod_level(q)`, the level whose ground
   is drawn at that footprint** (the ground's own function, no second table): map level
   3 for `q` under 512 (every voxel footprint), level 2 from 512, level 1 from 2,048;
   level 0 is never asked. On top of that, channels under `q / 32` across are left out.
   Why: every finer level climbs from its parent's lines and takes the parent's water,
   so the finest level already holds every river, trunks too, where its own ground has
   the valley; the coarser levels hold the same river again, up to some hundreds of
   blocks beside it (the by-level picture of 8 km: level 0 crossing the ridges, level 1
   beside the valleys). Returned together, #354 would cut two or three beds for one
   river. `a_river_is_one_line` asks for `q` from 0 to 100,000 and finds pieces of the
   one level only; `the_finest_level_carries_every_river` checks the hand-over (below).
   Machinery: every node keeps a box (`bbox`) of its lines; a scan of the lists finds
   the nodes whose box reaches the area (`REACH = 3` spacings of the node's level: the
   nodes of a line lie within 2.43 spacings, plus bend and warp, under 2; the test
   `a_nodes_box_holds_every_line_through_it` checks every box and is red at 1.5; the
   land and steepness for drawing reach `2 * REACH` spacings, from the same constant);
   the lines of nodes not yet drawn are drawn on one `NearSeas` over the area; a `Near`
   kept by the caller remembers regions and nodes (a `Weak` to its maps, so another
   world's scratch is never taken for this one).
4. **Decision 12** (water under one block above the sea is drawn at sea level):
   `bed_height`. Found in this world: no raw disagreement between neighbouring regions
   at mouths (0 over 6 x 6 regions x 3 seeds), so only the injected one tests it.
5. **Widths** (PROVISIONAL, the prototype's): `river_width(km2) = 1 + 0.55 sqrt(km2)`; a
   wet channel is `river_width(q / 976.5625 * 2)` across; a dry bed's half width
   `min(0.3 * river_width(area / 976.5625), 14)`.
6. **Cost of the query** (one map level now; seed 1000, release, load about 1.4): tile
   walk (`near_area` 16 x 16, warm) median 0.07 to 0.18 us (it was 2 to 3 us with all four
   levels); random points with a kept `Near` at radius 8 / 64 / 512: 0.33 / 0.41 / 16.7 us
   median, p90 0.85 / 8.0 / 212 us (it was 6.4 / 14.7 / 120 us median). Bytes a region at
   level 0 / 1 / 2 / 3: 161 / 120 / 72 / 8.9 KB. A whole view (4 + 13 + 94 + 674 regions):
   15.4 MB. No extra level-0 region at the start (30 km reach), 10.4 s against 10.5 s.
   `the_finest_level_carries_every_river`: for 245 wet points of lines on levels 0, 1 and 2
   (seeds 1000 and 2000, the bed at least 4 blocks up), the next finer level has a wet line
   within half a coarse spacing for all 245; the distance is a median of 0.011, p90 0.030,
   at most 0.134 spacings, and the water there a median of 1.00 times the coarse water (p5
   0.96, p95 6.1: past a confluence). A trunk missing or thinner on a finer level would fail
   it (seen red: level 3's water divided by 4).
7. **`water_is_never_far`** (rivers only, a land column to the nearest wet line of map
   level 3, which holds every river; 8 seeds, a 20 km square round the first inland place,
   a column every 128 blocks, 194,688 columns; `water_far`): **82.6% within 1,500 blocks,
   median 361, p90 2,710, p95 4,381, p99 7,568, worst 9,016** (the issue asks for 95%;
   lakes are not in yet). By seed, with the humidity of the sampled land (per-mille, the
   median, and the share under 250, the climate's "dry"):

   | Seed | Humidity median | Dry share | Within 1,500 blocks | Median | p90 | Worst |
   |---|---|---|---|---|---|---|
   | 1000 | 420 | 4.6% | 100.0% | 164 | 409 | 996 |
   | 2000 | 96 | 100% | 32.5% | 2,740 | 7,293 | 9,016 |
   | 3000 | 217 | 64.2% | 87.9% | 564 | 1,662 | 4,529 |
   | 4000 | 0 | 99.8% | 47.2% | 1,611 | 4,012 | 6,226 |
   | 5000 | 278 | 0.0% | 93.1% | 575 | 1,372 | 2,471 |
   | 6000 | 273 | 44.7% | 100.0% | 235 | 596 | 1,291 |
   | 7000 | 494 | 0.0% | 100.0% | 192 | 455 | 833 |
   | 8000 | 553 | 0.0% | 100.0% | 201 | 476 | 820 |

   The seeds that miss are the dry ones. Reported, not tuned: the density is the owner's
   question (decision 11).

**Differences from the issue's wording**

- `every_river_runs_down`: the issue asks for the climb's order to decrease strictly. It
  does, for the climb's own nodes. On the lines of a parent (the seed nodes) the line is
  level and its path length is interpolated: 498 of 95,175 steps have the same key and 2
  a key that goes up, all on a parent's line. The test asserts the strict order for the
  climb's nodes and non-increasing height plus the walk to the sea for line nodes.
- `rain_makes_rivers`: 22 of 9,755 wet nodes on a parent's line carry less water in rain
  (the main arm flips with the smoothing rule). The prototype's rule is kept; no river
  state is lost.
- Level 0 of the lattice is one corner per node (item 2), not the node's own climate.
- Middle to middle (item 3), a bed under a block at the sea (item 4).
- **One map level answers a question** (item 3; the lead's decision). This replaces "four
  sizes, one per map level" of decisions 1 and 7: the four levels are all made and kept
  (the finer ones climb from the coarser), but the query returns the one level the
  ground uses at the footprint. The reason is the picture of 8 km by level: a coarse line
  is smooth on its own scale and runs across ridges, where the finer river follows its
  valley, so a consumer that cut every piece would cut two or three beds for one river.

**Tests seen red** (an injected defect, the tests that caught it; `inject.sh` runs the
tests with the change and reverts it):

| Injected defect | Caught by |
|---|---|
| Dried-up state not remembered | `a_dried_up_river_does_not_start_again`, prototype pin |
| Rain ignored in runoff | `rain_makes_rivers`, `a_dried_up...`, prototype pin |
| Lattice mix flat in x | `the_lattice_is_close_to_the_exact_climate` |
| Receiver of 1 in 211 nodes reversed | `every_river_runs_down`, `every_river_ends_in_the_sea_or_a_basin`, `the_same_water_from_two_windows`, prototype pin |
| END flag dropped at the sea | `ends_in_the_sea`, `runs_down`, `a_dried_up`, `undercut`, prototype pin |
| Seed heights +4 blocks on every third cell | `a_finer_level_never_undercuts_its_parent`, `ends_in_the_sea`, `runs_down`, `two_windows`, prototype pin |
| Loss per km halved | the formula test, the Nile test, prototype pin |
| Window-dependent loss in the first 40 rows | `the_same_water_from_two_windows`, the lattice test, prototype pin |
| Down node of END nodes changed | `two_windows` only |
| Hysteresis QEND to QSTART | **the prototype pin only** (accepted) |
| Window-dependent loss in the first 16 rows | nothing, rightly: it stays inside the margin |
| Query without the snap | `the_query_returns_the_lines_the_maps_draw`, `water_under_a_block...` |
| Another rule for the wettest arm | `the_query_returns_the_lines_the_maps_draw` |
| Arm looked up in the home list only | `the_query_returns_the_lines_the_maps_draw` |
| Seed depends on the area | `the_query_returns_the_lines_the_maps_draw` |
| Query skips regions not yet made | `the_network_is_the_same_from_any_vantage_point` |
| Ground of the builder +156 blocks | `the_maps_and_the_builder_make_the_same_water` |
| Threshold `q / 16` | `a_far_view_leaves_out_the_channels_it_cannot_see` |
| Warp left out of the box | `a_nodes_box_holds_every_line_through_it` |
| `REACH` 1.5 | `a_nodes_box_holds_every_line_through_it` |
| Query takes the level by another table (`q > 100` gives level 3) | `a_river_is_one_line` |
| Level 3's water divided by 4 | `the_finest_level_carries_every_river` |
| Owner check removed | `a_kept_scratch_gives_the_answers_of_a_fresh_one` |
| Address as owner | `a_kept_scratch_is_never_taken_for_the_maps_of_another_world` (red in the first round: the allocator gave the new maps the old address at once) |
| Heights at mouths +100 blocks for odd windows, the snap off | `two_regions_give_the_same_water_at_a_river_mouth` (with the snap on it passes: that is the rule) |

The pictures (`river_map`, from the query): a 64 km and an 8 km view of seed 1000, and a
64 km view of a dry place of seed 2000, where small rivers end in dry beds and a large one
runs on (the Nile case). Rivers are drawn at their width, at least a pixel; the network
branches down the valleys and joins as it should; the trunk is only a little wider than
its streams (the widths are the prototype's, PROVISIONAL).

### 12.18 Lakes in the climb (#353, part 2, first stretch)

Behind a switch (`Maps::with_lakes`, `RegionBuilder::with_lakes`, `LineEnv::lakes`), off
everywhere else: switched off the maps are not one bit different (the region pins,
the water pins (`WATER_PINS`) and the rest of `worldgen::map` run unchanged with it off:
46 tests with the lake tests). Not in this stretch: the query's lakes, basin levels (`blevel`), the
water of a lake. PROVISIONAL (the prototype's, owner question in #353): `LAKE_CHANCE`
0.10 / 0.05 / 0.03 / 0, `LAKE_RADIUS` 0.09 to 0.13 of a spacing (least and greatest; the prototype's formula reads 0.09 to 0.22, see §12.29), the outline's wobble.

1. **Where a lake is.** A node of map levels 0 to 2 has one by a hash, the area its first
   climb found (at least 4 cells), the steepness and the distance to the coast
   (`lakes::lake_radii`). The climb across it is cheaper (`1 - 2.6 r / length`).
2. **The record.** `Lake { x, z, r, ux, uz, h, id, level }`: the water level `h` is the
   height the climb gave its node, `id` a hash of where it was chosen, `sdf` the signed
   distance to a wobbled ellipse. Every region lists the lakes of its own level by their
   centre and those of the levels above by their reach (2.2 r), each once by id, and a
   window takes the lakes of the patch of parent regions that touch it: found from either
   side of a border, the same record on every level (`a_lake_is_one_lake`).
3. **Handed down.** On a finer level the node inside a parent's lake is flagged (`LAKE`),
   the stretch of an edge inside costs nothing, and no lake of its own starts there.
   Two rules make it the same from every window (a window of level 3 is 120 nodes, a
   level-0 lake up to 112 wide, so a window can lie inside one):
   - a parent's line that crosses the lake is clamped to the water level inside it (the
     climb takes the rest of its course down with it), so every node inside stands at the
     water level or lower whatever lines cross the window;
   - no area is passed on between two lake nodes: the way down on a flat plane is a tie
     that depends on what the window holds far away, and only the areas differed (25 nodes,
     by 49 cells). Nothing is lost by it: the parent's line already carries the water of
     the whole catchment, so the runoff round the lake is not lost, only not counted a
     second time.
   Where the record decides instead of the climb (every node a seed at the lake's height,
   the way down from the record) was not needed: the two windows agree at every site tried.
4. **Evidence** (`tests_lakes.rs`, seeds 1000 and 2000, the usual sites and five on and
   round the largest level-0 lake, radius about 2,100 blocks, where a level-3 window lies
   inside it):
   - the order stays strict: 121,841 receivers with lakes, none higher than its node
     (heights; equal heights 17,090 against 650 without: the flat lakes), no cycle of
     non-seeds;
   - the same nodes from two windows (margin and margin + 8) on all four levels: `MARGIN`
     needs no change;
   - a lake is one lake: 13 records equal; on levels 2 and 3 every node inside stands at
     the water level or lower (362 and 15,859 nodes, none over); on level 1 five isolated
     nodes close to the shore stand up to 4.2 blocks over it (a lake covers two or three
     nodes of 2,048 blocks; counted, not asserted);
     they never show: #354 decision 6 sinks the ground inside the outline by the record
     (0.12 per block from the shore, at most 40), so a level-1 node over the water is
     not what is drawn; level 1 stays as it is;
   - `lakes_take_the_height_of_their_outlet`: every river that leaves the lake on level 2
     (5) and level 3 (7) leaves it at the water level; on level 1, one of two 1.2 blocks over.
5. **What a lake moves** (nodes that change against the same world without lakes):

   | Map level | Lakes met | Nodes that change | Up | Largest drop |
   |---|---|---|---|---|
   | 0 | 802 | 5.2% | 0 | 81 blocks |
   | 1 | 487 | 14.1% | 886 | 190 blocks (largest rise 153) |
   | 2 | 349 | 31.1% | 4,321 | 37 blocks |
   | 3 | 11 | 56.5% | 6,125 | 30 blocks (largest rise 19) |

   The largest changes lie 8 to 40 lake radii from the nearest lake: a cheaper climb through
   a lake moves the land that drains through it, and a course that changes route changes the
   parent's line the finer levels climb from. Level 3 has none of its own and rises where a
   parent's line moved.
6. **Cost** (`map_water time`, CPU time, load 2 to 3): water with lakes against water alone
   312 ms against 312 at level 0, 37 / 37 at level 1, 15 / 16 at level 2, 19 / 20 at level 3
   (the lakes add nothing measurable: the second climb runs anyway); against no water at
   all level 0 is at the edge of its 40% (+33% idle, 41% under load), levels 1 to 3 well under 25%.

Seen red (injected defect, the tests that caught it): costs dearer across a lake
(`a_lake_only_lowers...`); the lake hash without the window's offset, no area rule (the
two windows); negative costs (strict order, two windows); no clamp (`a_lake_is_one_lake`,
the outlet test, two windows); no free stretch (`a_lake_is_one_lake`, the outlet test).

### 12.19 Lakes in the query (#353, part 2, second stretch)

Still behind the switch (`Maps::with_lakes`): off, the query is what §12.17 says, byte for
byte (the 11 old tests of `hydro::`, run unchanged). Basin levels
(`blevel`, the third part) are not here. PROVISIONAL, as in §12.18: the prototype's rules.

1. **`Near::lakes()`.** The lakes of the one map level that answers (`lod_level(q)`), by
   id, from the same call (`near_into`, `near_area`), no second lookup. Every region keeps
   the lakes it lists (`Made::lakes`, all four levels), so a query reads the same lists
   the climb did. A lake is listed if its extent (`LAKE_REACH` radii round its centre, which
   holds the whole outline: the outline is an ellipse twice as long as wide, so the nearest
   point of the area is no test) touches the area, or the square of the radius round the
   place, and if its diameter is not under the footprint's thin rule (`q / 32`). A listed lake
   may not reach the area itself: ask `Lake::sdf`. The record is the one the maps made: a
   lake is the same record from every `q` (`a_lake_is_one_record_from_every_question`).
2. **One rule for the ground inside a lake** (`hydro::lake_ground`, with `lake_top` and
   `lake_floor_depth`; #354 decision 6 builds on it, the prototype's `h - min(0.12 d, 40) -
   0.5`): inside the outline the ground lies `0.12` per block from the shore below the
   water, at most 40 blocks, and half a block more; the water stands at `lake_top`, the
   lake's height with decision 12 (under one block over the sea it is drawn at the sea). It
   gives `None` outside the outline: the ground there is not the lake's to say. #354 then
   sinks the ground by it, so a level-1 node 4 blocks over the water (§12.18) never shows.
3. **The river at the lake.** A line is cut where it enters an outline: it ends on the
   shore (found by halving the segment, 24 steps) at the lake's level, and the part
   beyond the lake starts on the shore at that level. Nothing of a river lies inside a lake.
   Where the climb has the line dip under the lake's level before the shore, the bed stands
   at the lake's level there, so a river never rises into its lake and there is no step at
   either end. The lines upstream of the one at the shore take that level too (§12.30). Out of a lake the climb's beds never rose above the lake's level; that is
   asserted, not forced (an injected clamp there never fired and was taken out). The cut
   is in the line of the node, drawn once from the lakes the line's box touches, so a piece is
   the same from every place that asks (`a_piece_cut_at_a_lake_is_the_same_from_any_place`).
4. **A dry lake** (the prototype's rule): the river that feeds it is not wet, or less flows
   in than the air takes off its surface: `q < 3 r^2 / 1024 x (evaporation - 0.3)` with the
   evaporation of sea level in thousandths per cell (`NodeWater::evap`, in the padding of the
   struct). The record says `dry`; a dry lake has no water top and its ground is bare, flat at
   its height. A dry lake is fed by no wet river, so rivers meet it rarely or never.
5. **Rivers that ended on dry land** (found on the picture of the biggest lake, and
   present with the lakes off: 24 of 8,802 wet lines ended inside a 10 km square of seed
   1000, 12 of 6,013 on seed 2000, 20 of 9,027 on seed 3000). The cause is in the water of
   `make_water`: a node on a line of the level above has the parent's water, and where the
   parent's line has none yet (it starts further down) the wet arm of this level that
   runs into the node was dropped, so the river stopped at a node with no water. Two
   things fix it, both in `water.rs`, no height moves:
   - a node on the line with no parent water and a wet arm arriving is **carried**: its
     water is worked out as off the line (what flows in, its own rain, the loss on dry
     land) and goes on along the line until the line's own water begins;
   - the order the nodes are worked in never puts a node before those that run into it
     (two nodes of one height on a line could be in either order in the climb's keys,
     and the water of the one had not arrived when the other was worked out: that left
     the last ends, 3 of 8,939 with the first fix, and the end on level 2).
   Where the line's own water begins a node carries at least what this level brings into
   it, so that more rain never takes water off a node (`rain_makes_rivers`: 113 of 10,072
   line nodes carried less without it, 1.1% against the 1% it allows; with it under).
   **What a player sees coming closer**: a stretch of river that appears on the finer map
   level where the level above has none yet. Measured over the windows of
   `the_same_water_from_two_windows`: at most 1 node on level 2 (256 blocks), 1 to 2
   on level 3 (up to 64 blocks, round the big lake), on level 1 up to 15 nodes (about 30 km;
   3 of 22 windows have a stretch over 10 nodes, most stretches are 1 to 3 nodes).
   The same water, level 3, ends on dry land inside the 10 km squares after the fix: 0 on
   all three seeds with the lakes off and on, and 0 on level 2 round the biggest lake
   (`a_wet_line_never_ends_on_dry_land_*`: sea level, a lake's shore (a block or less), the
   next line's start, or dried up). Injected: no carrying (both tests), no flow order
   (round the lake), no hand-over (`rain_makes_rivers`).
   **The pin moves**: the water of 21 of the 23 regions of the water pins (the
   prototype's water on the prototype's climate) is not the prototype's any more, by
   design; the maps' heights and the region pins are untouched. Blessed once, in the
   pull request of this part, which lists the 21 old and new hashes: with `water.rs` as
   it was before these rules (and nothing else changed) all 23 are the prototype's
   again, so the rules are all that moved them; the two that kept theirs are of map
   level 0, which has no line above it. The pins are `WATER_PINS` now
   (`the_water_on_the_prototypes_climate_is_pinned`, the one test that sees the
   hysteresis, §12.17), and the test lists every region that moved.
6. **The outlet's water, the big lake of seed 1000** (radius 2,130 blocks, `lake_levels`
   picture). On level 3, 31 rivers enter it with 45,065 together (the largest 10,403,
   9,677, 6,995, 6,894), two leave: 50,330 and 1,207 (61,041 for the largest after the
   water fix above). Nothing is lost: the evaporation of open water at the lake's node is
   0.05 per cell, under the 0.3 that the prototype's rule needs before a lake loses
   anything (`3 r^2 / 1024 x (0.05 - 0.3)` is negative), so the outlets carry in plus the
   rain on the lake's nodes (`the_water_of_a_lake_goes_out_by_its_outlets`). The big outlet is
   a river of its own width in the zoomed picture; the other one is a brook. The river
   of the level above that passes the lake carries 1,003,372 at the lake's node of map
   level 0 (1,225,856 one node on): on level 3 it runs 1,200 to 3,000 blocks (outline distance) west of the
   lake and enters the lake's catchment only as a neighbour, because the lake sits at the
   level-0 **node** and a level-0 line wobbles by thousands of blocks from its node. So
   the lake takes the water of its own catchment, 5% of what the level above says passes
   there. Two ways to change it, not done here (a gameplay look, the lead's call): put the
   lake on the nearest point of the line instead of the node, or hand the parent's water of
   the node to the lake's outlet from the record (the same from every window).
7. **`water_is_never_far`** (8 seeds, 194,688 land columns, rivers and lakes that hold
   water): 82.65% within 1,500 blocks with the lakes on, 82.61% with them off after the
   water fix, 82.59% before it, against 82.6% in §12.17. The lakes add 0.04 points: they
   are few (a lake per level-0 node in ten) and the dry land has dry lakes. The seeds that
   miss are the same (2000: 32.6%, 4000: 47.3%).
8. **Cost of the query** (`hydro_cost`, release): tile walk, medians per tile 0.07 / 0.12 /
   0.17 / 0.15 us with the lakes off, 0.10 / 0.17 / 0.21 / 0.21 us on (+0.03 to 0.06 us:
   the lists of the regions are read for the lakes); random points at radius 8 / 64 / 512,
   0.34 / 0.38 / 16.8 us off, 0.42 / 0.47 / 18.2 us on. `map_water time` (CPU time, load
   1.7 to 2.0 from other runs, never idle): level 0 water 299.6 ms, water and lakes
   297.5 ms, no water 221.9 ms (+35% against the 40% budget); levels 1 to 3 within 10%.
9. **Seen red** (injected defect, what caught it), the query's tests: the shore point not at
   the lake's level (rivers stop at the shore); no rise clamp into a lake (same); lines not
   cut at lakes (same); an extent of 0.3 r (same); no thin rule (`a_lake_thinner...`); a
   dry lake with a water top (`some_lakes_are_dry...`, `the_ground_in_a_lake...`); the
   floor not capped at 40 (`the_ground_in_a_lake...`); a dry lake's ground sunk (same); no
   dry lakes, all dry (`some_lakes_are_dry...`); lakes not sorted (`a_lake_thinner...`);
   the outlet with no water (`the_water_of_a_lake...`); carrying off, flow order off, no
   hand-over (item 5). Survived and removed: a clamp of the river's bed out of a lake (the
   climb's beds never rise there).
10. **Switching on** (`Maps::with_lakes` in the game, not done here): the heights of the
   maps move, by up to tens of blocks at 20 to 40 lake radii from a lake (§12.18, item 5),
   so the switch needs a new `WORLDGEN_VERSION` and new pins. The water already moved
   with the lakes off (item 5). And the bound (`surface_bound`, item 12) covers the
   maps' ground, not a lake's floor: `lake_ground` lies up to 40.5 blocks under the
   water, and the nodes inside the largest lake of seed 1000 stand 2 blocks under it.
   When #354 draws the floor into the columns (its decision 6), the bound's low side
   has to take the lakes in before the switch, and a far patch's box its top: on that
   lake the nodes stand at 28.6 blocks over the sea and the water at 30.5, and the box's
   top (the highest node's block and 2 more, `far::maps_bound`) is at 30, half a block
   under the water. Its bottom needs nothing: no lake holds water
   under the sea (`no_lake_holds_water_under_the_sea`; `lake_top` draws water less than
   a block over the sea at the sea's level, decision 12), so the box's `lowest_water`
   (`SEA_LEVEL - 1`) holds for lakes. Closed basins with a level of their own (part 3)
   must feed it if one can stand under the sea.
11. **The water pinched after some joins** (found on the zoomed picture of the big lake's
   outlet: the river is 8 pixels wide, joins a thin line, and was 3 to 4 pixels wide for
   about 60 pixels before it widened again; now 8 along the whole stretch,
   `the_outlet_of_the_biggest_lake_keeps_its_water_past_the_first_join`). The cause, by
   the node data: two nodes on the line of the level above take the *parent's* water at
   that place, 6,652, between nodes with 52,975 and 53,646: the parent's water at a
   node of the line dips for a node or two (the node's water was read from a small river
   beside the line). One rule in `make_water`, no height moves: **the dip.** A wet node
   on a line has at least the lower of (the largest parent water on the line within
   `DIP_REACH` = 8 nodes before it) and (the largest within 8 nodes after it, looked up in
   the parent's water, which every node has before the climb's order reaches it). A line
   that falls is not held up (its water after is lower), a head is not lifted (nothing
   before it). The reach is bounded: 8 nodes either way, PROVISIONAL.
   Tried and taken out again: handing on the excess of a river that joins a line, faded
   over 8 nodes, and counting the water of a node's own way down (when it is not the line's)
   as a tributary. No test went red without them (injected, then removed), so they are not
   in.
   Proof: `the_water_does_not_fall_at_a_join_*` (what leaves a node is at least what
   enters it less the dry-land loss along an edge of level 1 and 1/`DIP_REACH`): 15 of 9,245
   joins fell too far round the lake and 13 of 9,055 on seed 2000 before the dip rule
   (the worst 37,093 to 75, 677,075 to 100, 896,431 to 260), none after. Red when injected: the dip
   off (both join tests, the outlet test), no carrying (item 5), no flow order. The open level-2
   end of item 5 is closed too (the test asks for none now).
12. **In the maps' world the game plays in** (the merge with #537, whose far
   selection, sky test and stand-ins read the maps' bound, `Maps::surface_bound`).
   `Maps::with_lakes` is the game's maps (`Maps::build`: the cache, the views, the
   workers) with the switch on. Measured with the lakes on, over seeds 1000, 2000 and
   the game's own (`maps_seed` of the default seed), round the places and round the
   largest lakes of map levels 0 to 2 (`places_and_lakes`):
   - **The bound** (`the_bound_holds_with_the_lakes_too`): 19 of 3,000 areas of seed
     1000 had a ground one 256th under their bound, all inside its largest lake (map
     level 0, radius 2,071 blocks, 0.17 to 0.22 radii inside the shore). There a finer
     level's nodes are all of one height (it climbs across a parent's lake for
     nothing, §12.18), so the bound has no spread to widen by, and the ground, the
     floor of a plane fitted through those nodes, lands a hair under them:
     `fit_plane`'s weights start at `1e-12`. The same areas without the lakes: none
     outside. Fixed in the bound, not in the ground: `widen` takes its low side one
     256th lower. No height moves; every bound is one 256th lower at the bottom,
     which only makes what reads it keep more. Over lowland the bound's top over the
     sampled top is 118 / 118 / 134 blocks with the lakes and 108 / 120 / 134 without
     them (seeds 1000, 2000, the game's); the test asks for the 128 of
     `surface_bound_holds` or what the same land without the lakes reaches. The 134
     of the game's seed round these places is the land's: `surface_bound_holds`
     keeps 128 over seeds 1000 to 3000 round the places alone.
   - **The reach** (`the_lakes_need_no_more_reach_than_the_land_without_them`): the
     lakes need no more `REACH` than the same regions without them: the same at five
     of the six (seed, map level), lower at the sixth (seed 1000, map level 1: 0.536
     against 0.544). The worst, 0.693 at map level 2 of seed 1000 in the region of its
     largest lake, is the land's: the same column needs it without the lake. There
     `REACH` (0.85) is 1.23 times what is needed, not the 1.25 that
     `reach_covers_the_climb_of_the_finer_levels` keeps over the places alone (0.68),
     and the bound still holds. `REACH` is not changed here.
   - Seen red (injected defect, what caught it): the bound's low side as it was (the
     19 areas above); a stretch inside a lake 20 times dearer instead of free (both new
     tests: the bound 133 blocks over lowland against 108 without the lakes, `REACH`
     9.573 against 0.693); the switch off in `Maps::with_lakes`
     (`a_lake_is_one_record_from_every_question`, and both new tests by their count of
     lakes, which the reach test was given for this: with the same maps on both sides
     it could not tell); the switch on in every `Maps`, the game's included
     (`a_lake_is_one_record_from_every_question`); `lake_top` without decision 12's
     snap (`no_lake_holds_water_under_the_sea`, by its cases of the rule: no real lake
     of its two seeds is under the sea).
13. **How large the lakes are** (`the_lakes_sizes_measured`, ignored: a measurement for
   the owner's question in #353). The lakes of map level 0 in the nine regions of that
   level round the origin of seeds 1000, 2000 and the game's (226 to 267 a seed): the
   longest chord through the middle 4.9 to 5.0 km at the median, 6.4 to 7.2 km at most,
   39 to 49% longer than 5 km; the shortest 2.2 to 2.3 km at the median, 3.2 km at most.
   The outline is in units of the radius on every level (longest chord at most 3.5
   radii), so map level 1's lakes are an eighth of that and level 2's a 64th. Where a
   lake sits does not read humidity: 2 to 4% of the level-0 lakes are dry (10 of 267,
   9 of 226, 5 of 257), dry regions and wet ones have as many. `LAKE_RADIUS`, the shape
   and the chances stay PROVISIONAL, the owner's.

### 12.20 Rivers in the blocks, as built (#354, first part: rivers only)

What a player walks on beside a river. The rule is the prototype's (`worldmap.rs`
`ctx` and `column`) with its numbers unchanged, in one function
(`worldgen/river_ground.rs`) that the single column, the tile and the coarse levels all
read. Lakes are a later step of the same order and leave an empty place in it.

**The rule.** One query per tile (`Hydro::near_area`, one kept `Near`), never per column.
For each line segment within 256 blocks of a column the ground is
`line - climb + 0.3 + 1.1 * steepness * e^2 / (e + e0)` (`e` the distance beyond the river's
edge, `e0` from the river's catchment, `steepness` taken at the middle of the 32-block
cell), and the ground is the lowest of the maps' plane and that. On the water the bed is
`water - 0.6 - 0.35 * sqrt(half width)`; within 10 blocks of a wet channel the bank is at
least `water + 0.3`. The rock world takes the climb through `Stack::up`. A tile with no
line in reach costs nothing and gives the maps' bits. Which segments pull a column is the
rule of the next paragraph but one (winners at the corners of an 8-block square), not every
segment in reach.

**Which segments pull a column: the winners at the corners of its 8-block square.** The
rule as the prototype states it (every segment in reach pulls every column) costs 27 to 107
segments a column on a brook and put a far patch at 17 to 50 times a dry one. Version 6 has
not shipped, so the definition is this instead, and it is a pure function of the place, the
same at every level and for a lone column:

- The lattice is the multiples of 8 blocks. At a lattice point the **winner** is the segment
  that pulls the point lowest (`Reach::winner`; of equal ones the lowest index), found by a
  search that starts from the last winner, goes through the 32-block cell's list in the order
  of the least a segment can give, and passes any segment that cannot beat what it holds.
  The search is exact: a test holds it to the search through every segment of the list, to
  the bit. Through the rock's layers two climbs are compared on the scale they are paid on
  (`mark`: the stack's `R` at the point's tilt), a line's mark and its cost against the mark
  of what is held, so the search passes as many segments there as in the plain world
  (`a_chunk_in_the_mountains_works_out_few_climbs_and_folds`).
- A column is pulled by the winners at the four corners of its square, and, **where those
  four are not all the same segment**, by the winner at the square's middle (a fifth point),
  each with the same `pull` as the full rule (the rock world's layers included), and takes the
  lowest. Nothing is interpolated, so a cliff stays a cliff.
- The channel, the bank's lift and a dry bed are exact: read from the segments that reach the
  square (`reads_of`), as before. No list is cut by the job's highest plane any more, so a
  winner is the place's, not the job's.
- Winners are kept per job (a 1,024-block patch has some 16,600 points), worked out when first
  asked, so a patch, a tile and a lone column agree by construction; a lone column asks its
  own points. The query for the lines covers the area and a square's width more on every
  side for that.

What the lattice changes, against the rule over every segment, on columns within 300 blocks
of a line (`the_lattice_changes_the_ground_by_little`, printed and held to under 1% of columns
in another surface block and none over 1.5 blocks): the game world, 203,401 columns: 19.1%
differ at all, 0.051% by over a tenth of a block, 0.18% in the surface block, the largest 0.319
blocks, the mean of those that differ 0.0104; the rock world, 40,401 columns: 15.7%, 1.4%,
0.64%, 0.957 blocks, 0.039. With the four corners alone the rock world had 0.99% in another
block and a largest of 1.66 blocks (over the allowed 1.5), the game world 0.49% and 0.395:
hence the fifth point.

**The water.** In sixteenths: the top block is `floor(level)` above the sea, its fill
`floor(16 * frac(level)) + 1`; the bed's surface block is one under the top. The flow
direction (1 to 8, counter-clockwise from east, by comparisons only) is carried for
generated top faces. A drop of two blocks or more between neighbouring columns is a
waterfall and the one place water may face air. The sea never receives a river.

**One ground for every level.** `WorldGen::ground_at` is the single place that gives a
column's surface, water, fill, flow and dry bed; `column`, `surface_height`, the apron of
`generate`, the node ground and the far quads up to 16 wide (the tile path) read it. At a
cell of `w` columns a river is drawn whole or not at all: it is a river's cell when the
river's full width is at least `w / 2` and the cell's middle is within `max(half width,
w / 2 * sqrt 2)` of the line (the lead's rule used `w / 2`; the half diagonal is what lets a
line that clips a corner count). Its water then stands at the line's level at the nearest
point, its top a block under, whatever mean its columns have. A narrower river is neither
drawn nor carved at that width. Far quads wider than 16 still read the uncarved ground
(#355). The test land of the picture tests (`WorldGen::over_test_land`, the old land
frozen) has no river: its columns, its cells and its bounds are the old land's whole,
so the pictures on it do not move with the rivers.

**With the giant canyons** (§12.21; maps made with `Maps::with_canyons` have them, as the game's
do since worldgen 7). `ground_at` adds the canyons' lift after the rivers have
carved, as §12.21.1 asks: the rivers' ground is the canyons' `G`. What the surface wears
(`Cover`) comes with it into the column record, beside the water's fill and flow (the packed
column: fill in bits 49 to 53, flow 54 to 57, cover 58 and 59), and `layer_at` reads both, a
canyon's wall and the water's soil. A column whose surface block the lift raises holds no
river's water: the water's own lift is §12.21.11's 3b. Until then a river is dry where the lift
raises it, on a line the side canyons lift (`u > 0`) and on a brook of the lifted land. A line
that keeps its level (`u = 0`: the trunk and the lines from outside) is not raised and keeps
its water, and a column the lift leaves where it is keeps all the rivers gave it. No coarse
cell draws the water of a raised river either: a cell whose middle column the lift raises
(`WorldGen::lifted_at`) is not a river's cell. Drawn as one, it stood its water where the river
was before the lift and was cut down to it, a trench as deep as the lift at every distance but
the nearest (`a_river_the_lift_raises_holds_no_water_at_any_level`: 151 such cells round the
wide test canyon's walls, and every other river cell there as it is without the canyons). The
lift is asked with the carved ground (`WorldGen::carved_at`), the one `g` of a column: the
canyons' patch keeps a column's first answer, whatever `g` it was asked with. Two canyon tests
were told about rivers: `a_canyon_asks_no_noise` makes the regions the rivers' lines read round
its tile before it counts (the canyon maps' fixture had made them, the plain maps had not: 360
against 4,515,977), and `a_cliff_is_bare_and_a_bench_is_green` leaves out a river's cells,
which are drawn whole at their width and stand wet over the dry columns beside the river.

**A column asked alone** (no tile: the physics' `World::is_solid_at`, a raycast, the trees
round a block, `World::column`) reads the lines of the 64-block square that holds it, and
the generator's scratch keeps the last 16 squares (`WorldGen::lone_rivers`), so the blocks
round a player ask the lines once a square, not once a column. A column is the same read
from any area that holds it (`a_lone_column_is_the_one_its_own_lines_give`: to the bit,
against the lines asked for the column alone). Before, a lone column asked the lines over
529 blocks across for itself, and one `is_solid_at` asks several (its own column, the four
beside it, the trees of the nine chunk columns round it).

**Where the tests stand** (`worldgen/places.rs`): the places are found on the land before
the rivers (`WorldGen::plane_height`, the maps' plane), not on the carved ground. Over the
carved ground a gorge's 5-block wall at (-7648, 6304) had become the rock world's first
cliff (relief 32; the riser test counted 245 faces there against the 1,000 it needs), and
the search took 294 s in release against 8.5 s over the plane, since every column it asks
reads the lines of its own square. Over the plane the places are main's; a test reads the
real ground at the place it is given. A pit, an eye's height and a river's place still read
the real columns. `maps_mountains` is the one golden of the game's world CI runs that the
rivers move (21% of its pixels): the same summit and eye column as before, the eye's ground
carved (43 pieces of line within 264 blocks), re-blessed with the rivers. The two `fog_edge`
goldens, run by hand only, move too (1.29% and 1.28%, all at the far hill's foot, where a
brook's water now shows and its banks stand lower), re-blessed with them. On that land
`a_coarse_riser_is_made_of_level_0s_faces` holds, with one row it no longer asks: a row level 0 seals (a cave kept shut against water beside it, as
under a river's bank where a cave runs deeper than the river's own seal) is ground the cave
did not carve and wears its inside at that depth, as level 0's sealed blocks do, not one of
the riser's layers.

**Bounds and the seal.** `HIGHEST_WATER` is gone: `water_bound()` is the sea, or the highest
wet segment a tile keeps (`i32::MAX` for a generator with no tile). No cave opens into a
wet column, its bed or a column beside it, from the bed down `RIVER_SEAL` (4) blocks;
chunks with no river in their tile skip it. No tree grows on a wet or dry-bed column;
canopy over water is allowed. Spawn is not yet moved off water (open). A far patch's box
(`far::maps_bound`, as #542 left it) is the maps' ground and knows no river: it holds a
river's water because that water never stands over the maps' plane at its own column
(`a_patchs_box_holds_a_rivers_water`, which asserts that reason; the box itself has some
200 blocks of room over the water). Water held over the plane -- by banks, or a lake's own
level -- would need its own number in the box.

**Under water, soil.** A surface block under water is soil, not grass (decision 7's seabed),
under a river's water as under the sea's: `layer_at` is told whether the column is wet
instead of comparing the surface with the sea. Every caller passes the wetness of what it
draws: level 0 its column's own water; a coarse cell's top **the cell's** water standing
over its top (the sea's under the sea's level, as on main, or a river's cell's), not the
column its top picks; the trees' rule (`tree_may_grow`) the column's own water. The first
version passed the picked column for the coarse top (a cell at the sea's level wore soil
where main and level 0 show grass, and a river's cell whose pick was a dry bank wore grass
under its water) and "dry" for the trees (a tree could stand on the seabed).
`nothing_grows_under_water`, `a_coarse_columns_top_is_the_surface_block` and
`a_rivers_coarse_cell_wears_its_bed_under_its_water` hold the three.

**What the older tests were told about rivers.** Five tests written for a world whose only
water was the sea now know what a river is, and hold everything else as before:
`water_fills_every_column_below_sea_level` (a column with a flow holds a river's water over
its bed, above the sea; any other is held to the sea's rule), `no_generated_water_faces_air_below_its_top`
(a river's surface lies in steps, decision 3: a river's top cell may face the air over the
next column's water a block lower; a cell under its top, a step of two blocks or air over
dry ground still fails), `a_tree_stands_on_the_top_of_the_cell_that_draws_its_ground` (a
river's cell stands a block under its water: a bank tree whose cell that is stands on it, in
the water the cell draws, as a shore tree does in a cell the sea covers; 4 of 251 at level 3),
`water_is_the_same_in_any_chunk_order` (its place is the first column under the sea, as its
comment says, not the first wet one, which had become a river's) and
`a_far_tree_stands_on_its_quads_top` (below). The survival replay's hash moves: a river runs
through the region it folds (650 of its 20,736 columns wet, 9,087 lower than the plane).

**The bank defect.** The prototype's 1 in 10,195 was looked for on the engine's own columns
over the real lines of the game world, the rock world and two more seeds: 19,408 bank
columns (every column from the water's edge out to the reach of the lift), none lower than
its water. A first run at 28 blocks found two columns 10.1 and 10.3 blocks out in the rock
world, behind a bank that held; that was the test reaching past the bank, now limited to
`LIFT_REACH`. So the defect was not reproduced and the lift stays at its 10 blocks. If it
turns up on other lines the cause is the cheapest-climb point lying downstream of the
nearest point, whose line is lower.

**Cost.** Release, 324 columns of an 18 x 18 tile before the changes below: wide river 2.8 ms,
brook 0.25 ms, no river about 30 microseconds. Since then: a tile with no line in reach makes
no memo, steepness or climbs; the column memo exists only for areas up to `MEMO_SIDE` (160)
columns a side; the climbs of the 32-block cells are made when first asked, from a 128-block
grid of the segments; a river's coarse cell reads its 32-block cell's own segment list;
`Covered` keeps its water as `i16` and its flow as `u8`; and the rule above (winners at the
corners of an 8-block square). Measured on the head that merged main's speed train (#543,
#553, #559), 2026-12-22 (release, the `river_cost` example, medians of 15 runs, the same
places each time; one run, inside the build lock, with other sessions' agents at work):

| | dry (the open sea) | beside a brook | over a wide river | brook / dry | wide / dry |
|---|---|---|---|---|---|
| far patch q4 | 6.18 ms | 29.5 ms | 33.4 ms | 4.8 | 5.4 |
| far patch q8 | 14.3 ms | 84.1 ms | 71.3 ms | 5.9 | 5.0 |
| far patch q16 | 16.4 ms | 51.8 ms | 55.1 ms | 3.2 | 3.4 |

The places: (5440, 6080), the open sea, no line within 264 blocks; (924, 120), 39 line
pieces within 264 blocks; (1862, -962), on the bank of the stretch of a river 6 blocks
across nearest the origin, 24 pieces. The run of 2026-12-21, on a head that also held the
far patches' column memo (`perf/far-patches`, which is not in main and was taken out of this
branch), gave 5.07 / 9.91 / 18.1 ms dry, 21.2 / 50.6 / 71.3 beside the brook and 23.3 /
44.2 / 77.5 over the wide river: quads of 4 and 8 take 22 to 66% longer here, quads of 16 10
to 29% less. The run before the merge of #537 gave 5.07 / 9.76 / 18.03 and 20.9 / 50.3 /
71.0 ms at the first two.

Before the rule above, with every segment pulling every column, the brook's patches took
186 / 564 / 343 ms (of the same dry 5 / 10 / 18), and 100 / 232 / 307 ms after the exact
passes over the list that came first (27 to 107 segments a column each); the first version
of all took 933 / 3,963 / 2,459 ms. `build_node` dry on the merged head: L3 2.47 ms (200
nodes of a list of dry ones), L0 0.016 ms; the base commit before the merge measured 5.14 and
0.34 ms, but it is another head (it has not the node jobs' column memo, now #553's), so the
two are not a delta of the rivers. The wide tile's 0.5 ms and the 2,539 s test were not timed again.
What is left of a brook patch is the winners at the lattice
points (some 16,600 for a patch of 1,024, two searches each where the corners disagree) and
the channel and bank reads; the target of three times a dry patch is not met at q8.
The prototype's small detail noise (27 and 11 blocks) is not applied: the engine's ground
has none anywhere. That is the owner's to judge.

A column asked alone (the example's `LONE`: 1,024 columns of the 64 x 64 round each place,
on a generator of its own): beside the brook 98 us a column when it asked the lines for
itself, 1.8 us the first time and 0.40 after with the kept squares; over the wide river 70,
1.7 and 0.35; at sea 0.7 either way. A block asked alone with the trees round it (`SOLID`,
`World::is_solid_at`, the physics' own question, 512 blocks round the ground): 844 us
beside the brook before the kept squares and 3.95 after, 138 and 0.65 over the wide river,
2.8 at sea either way (the same example over the generator before them, 2026-12-21). On the
head with the train, 2026-12-22: `LONE` 1.9 and 0.45 beside the brook, 1.5 and 0.41 over the
wide river, 0.9 at sea; `SOLID` 4.4, 0.75 and 3.1.

**The issue's column budget is not met.** `--bench worldgen` times `WorldGen::column` at
random over the 32 km square round the origin, and #354 allows four times the #349
baseline (0.09 us on the quiet M3). A column on land with no tile reads the lines of its
square, and random columns each fall in a square of their own: the bench's own draw in the
example (`RANDOM`, 200 of its batches of 100) gives 35.8 us a column, and 34.5 before the
kept squares: a random column is a square of its own either way (36.1 on the head with the
train). The
game asks a column alone only round a player, where the squares hold (above); every chunk,
node and patch reads a tile. Levers not taken here: a coarse record of where lines run, so
that a column out of every line's reach (256 blocks) skips the query; a cheaper query for a
single column. The `--bench worldgen` row is the lead's, pending.

**Far quads wider than 16 still lack** (the list for #355): the bed and banks (they read the
plain ground, no climb, no channel); the river's width and its water (a river is drawn at
those widths only where the tile path reads it, so from about 2,060 blocks at 1080p High, a
river of any width is gone; the cells of 4 to 16 draw one whole down to half their width);
the trees' ground (their base stands on the plain quad top, a tree beside a river stands where
the carved ground says another height) and the trees themselves (a wide quad grows the plain
ground's, so where a river is in reach it can hold a tree the carved ground refuses: in the
river, its dry bed, or where a cave opens at the carved surface: 14 trees of the wide quads
`a_far_tree_stands_on_its_quads_top` walks, which compares 3,793 others); and the error measure (a patch of 32 measures its
error against the carved 16 only through `WorldGen::far_quad_is_carved`, so the patch's own
heights and its error disagree until the wide quads are carved). Three tests skip quads with a
river in reach until then: `a_wet_quad_carries_the_column_records_level`,
`a_far_tree_stands_on_its_quads_top`, `a_patch_holds_the_trees_of_its_children`.

**Pinned by** (each seen red once, below): `no_land_beside_a_river_is_lower_than_its_water`,
`a_wide_river_is_wet_in_every_cell_along_its_line_at_every_level`,
`every_level_draws_the_cell_tops_the_morph_reads_beside_a_river`,
`a_tile_and_a_single_column_agree_beside_a_river`, `a_tile_works_each_column_out_once`,
`a_chunk_asks_the_river_lines_once`, `a_far_quad_up_to_16_is_the_column_beside_a_river`,
`a_cave_cell_by_a_river_is_sealed_to_the_depth_and_no_further`,
`a_tree_is_refused_on_a_river_column_that_would_otherwise_bear_one`,
`no_trunk_stands_in_a_river_or_its_bed`, `no_cave_opens_into_a_river_or_beside_it`,
`a_river_column_is_wet_by_the_single_column_path`, `a_lone_column_is_the_one_its_own_lines_give`,
`the_test_land_has_no_river`, `solid_on_takes_a_pits_top_for_its_surface`,
`nothing_grows_under_water`, `a_coarse_columns_top_is_the_surface_block`,
`a_rivers_coarse_cell_wears_its_bed_under_its_water`, `a_patchs_box_holds_a_rivers_water`,
`the_winner_at_a_lattice_point_is_the_full_one_to_the_bit`,
`the_lattice_changes_the_ground_by_little` (these two replace the pruned-climb test of the
first version) and the unit tests of `river_ground.rs`.

| Injected defect | Caught by |
|---|---|
| Bank lift removed | `no_land_beside_a_river_is_lower_than_its_water` |
| Coarse river cell never wet | `a_wide_river_is_wet_in_every_cell_along_its_line_at_every_level` |
| Column memo removed | `a_tile_works_each_column_out_once` |
| Cave seal switched off | `a_cave_cell_by_a_river_is_sealed...` (the first test, which scanned the real columns, did not notice: no cave cell lay in the band) |
| Tree check on water removed | `a_tree_is_refused_on_a_river_column...` (`no_trunk_stands...` did not notice) |
| Tile path ignores the rivers (plane only) | `a_tile_and_a_single_column_agree_beside_a_river`, `every_level_draws_the_cell_tops...`, `a_far_quad_up_to_16...` |
| One query per voxel again in `chunk_with` | not re-injected; the test was written after the minutes-long screenshot it explains |
| Winner search passes segments it should not (the reach cut to a quarter) | `the_winner_at_a_lattice_point_is_the_full_one_to_the_bit` (3 of 3 differ: both tests red; the reach cut to a quarter) |
| A column pulled by one corner's winner only | `the_lattice_changes_the_ground_by_little` (the winner test stayed green, as it should; this one: 3.2% of columns in another block, largest 2.8) |
| The single-column path asks no river line | `a_river_column_is_wet_by_the_single_column_path` ((956, -1) on the line, dry), `a_tile_and_a_single_column_agree_beside_a_river` (79 for 82), `the_test_land_has_no_river` (its control: 0 of 49 wet in the game's world), `a_lone_column_is_the_one_its_own_lines_give` |
| A lone column's square never found again | `a_lone_column_is_the_one_its_own_lines_give` (256 queries for one square, not 1); the rest green, as they should: a speed, not a result |
| A lone column's square truncated toward zero (`x / 64`) | the three tests of the single-column path, on the lines' own guard ("a column outside the area the rivers were asked for") |
| A square's lines asked over half of it | all four, on the same guard |
| The kept squares never let go | `a_lone_column_is_the_one_its_own_lines_give` (20 kept of 20) |
| A cell of the test land asks the maps' lines | `the_test_land_has_no_river` (a cell of 2 at (956, -2) holds water at 37) |
| A column of the test land is the maps' | `the_test_land_has_no_river` ((956, -1): ground 35 under water at 37, for 32 and dry) |
| `solid_on` holds a caller's height to the surface itself (the check as it was) | `solid_on_takes_a_pits_top_for_its_surface`; on the game's land four render tests too, in a debug build (`maps_coast` and three over the morph) |
| `tree_may_grow` asks the material as dry (as it was) | `nothing_grows_under_water` (seed 1 (-5340, -6864): a tree may grow on the seabed); found by CI, not by injection |
| A coarse top wet by the column it picks (as it was) | `a_coarse_columns_top_is_the_surface_block` (5 of 808 tops at step 4 soil at the sea's level) and `a_rivers_coarse_cell_wears_its_bed_under_its_water`; the first found by CI |
| A coarse top wet by the sea alone | `a_rivers_coarse_cell_wears_its_bed_under_its_water` (every other test stayed green; it was written for this) |
| A coarse top wet by its cell's water alone (the sea's term dropped) | nothing: the term is main's rule for a cell under the sea's level whose water no column gives (its columns all pits), which no test reaches; kept as main has it |
| Every river's water 8 blocks higher | `a_patchs_box_holds_a_rivers_water`, by its reason (65 over the plane's 59); the box alone has room for it |
| `maps_bound`'s pit allowance added, not taken off (#547's sign error) | `a_patchs_box_holds_a_rivers_water` and #542's `a_patchs_box_holds_all_it_draws` |

### 12.21 Giant canyons: the land lifted round a river (designed, 2026-12-21)

*In the game since worldgen 7 (12.21.11, 4c): where the canyons go and `P` (1a), part 3 of the
record with the ground rule (1b), the walls in rock and their cover (2), the side canyons' lift
(3a), the far quads of map level 3 (4a), and the rock's colours in the blocks and the far faces
(4b). Not built: the water's lift (3b), and the cut in quads of 512 and wider (12.21.11).
It carries out the owner's decision of 2026-12-16 and
replaces the cracks of #535 (its decisions 2 to 5). #535's first decision, caves stay under
the ground, is what takes the random round pits away; it is its own work and not in this
section (in the game since worldgen 11, [`CAVES.md`](CAVES.md)). Every number here is chosen, not derived. The ones that decide the look (how many,
how deep, how wide, the colours, bare rock or grass on a wall) are PROVISIONAL: the owner's,
from pictures. §12.18 to §12.20 (the lakes, and the rivers in the blocks) come with their own
pull requests; where this section names §12.20 it means that section as it stands on its
branch.*

The owner, 2026-12-16 23:38: *"Denk dat het beter is om zelden een gigantische scheur te
hebben, die echt als een lang ravijn of grand canyon door het landschap gaat, dan dat je
veel kleine hebt. Heb liever een paar grote, die soms echt diep zijn, maar soms ook erg
breed bvb."* Rarely one gigantic split that runs through the land as a long ravine or a
grand canyon, rather than many small ones: a few big ones, some really deep, some very wide.

**The owner's answers of 2026-12-21**, each worked in below:

- **Any landscape.** Canyons may run through any land, ranges included. On mountains he
  said: *"ook dingen als een canyon mogen er mooi in. wellicht ongeacht het landschap kan dat
  leuk zijn"*. No range and no plateau is kept out (12.21.3).
- **An obstacle.** A canyon is there to make a player stop and think about how to go on: along
  it, across it or round it. So the ways down and across stay few and natural. Nothing is
  built for the player (no ramp, stair or bridge), and the rule must not make a way down every
  few hundred blocks either (12.21.2, 12.21.3, `a_canyon_is_an_obstacle`).
- **The rock layers in the game: yes** (12.21.8). When is still his; whether is not.

**What the trial showed** (branch `feat/canyons`, not for a pull request; pictures in
`lead/scratch/frames-1216/ravijnen/`, a film in `lead/scratch/film/`). It lowered the land
along a hashed line, in the maps' fitted plane. The shape worked: a gorge 390 blocks deep and
70 across reads as one from the rim, from the floor and from the air, and walls of layers with
benches read as a canyon. Three things in it do not carry over:

- **The rivers.** The map's rivers ran on at their own height over the lowered land and hung
  on the walls. The trial switched them off inside the canyon and drew a river of its own; a
  river that stops at a rim breaks §12.1.
- **The cost.** The shape was worked out per column, with noise. In a flight through it the
  noise, the canyon's own rule, its cover and its "am I in one" test together took over a third
  of the workers' time, and the walls near the eye came 3.5 s late at p90.
- **The colours** were paint in the shaders, by height. They were not blocks.

#### 12.21.1 The idea: lift the land, and let the river keep its level

A canyon is not cut into the land. **The land is lifted, and the river keeps its level**, as
the Colorado kept its course while the plateau rose round it. From that:

- **The maps do not change.** The climb, the rivers, the lakes and what the climate reads stay
  the same to the bit, and no locality proof has to be done again. The lift is a known
  function *added to the finished ground*, never put into the climb. (A long steady slope in
  the climb's steepness breaks locality: that is why the volcano's first variant failed,
  §12.4.)
- **The lift is added after the rivers have carved** (§12.20), not to the maps' plane. Added to
  the plane, the rivers' valley rule (the lower of the plane and the climb from the line) would
  carve a valley kilometres wide through the lifted land at the land's own gentle slope, and no
  wall would stand. It is added in the one place the ground is read: `WorldGen::surface_height`
  today, §12.20's `ground_at` once that is in `main`.
- **No river stops and none runs uphill.** The trunk runs in at one end and out at the other at
  its own height. Every other line gets a lift of its own (`u`, below) that never makes its
  water climb.
- **Lifting never lowers.** The ground is never under the ground of the world without canyons,
  so **the maps' lower bound stays right without asking the canyon**. Cutting would have needed
  a new lower bound.

#### 12.21.2 The rule

**A canyon** has a stretch of one large river, `U` (how far the land is lifted), a kind (deep
and narrow, or wide; 12.21.3), a wall steepness `s` and a floor half width `F`.

**`P(x, z)`, from 0 to 1, says how far the land is lifted there.** It is 1 within `half`
(2,500 to 4,000 blocks) of the stretch, and falls smoothly (smoothstep) to 0 over the next
1,500 blocks: from outside, a long rise of `U` blocks. The stretch is 8 to 16 km of the river's
**map-level-1 line**, so `P` is known at every distance the far terrain draws. The river's
finest line (map level 3), which the blocks use, lies within about 300 blocks of it: by §12.17
each level's line lies within 0.134 of the coarser spacing of the next coarser one (0.03 at
p90), so 34 + 274 blocks at most, well inside `half`.

**The ground.** For a column `x` whose ground without canyons is `G(x)` (the finished ground:
the maps' ground, with the rivers' channels and banks of §12.20 once they are in):

```
ground(x) = min( G(x) + U * P(x),  min over the line pieces p near x of T_p(x) )
T_p(x)    = G(x) + u(p)                                       where d <= f(p)
          = max( G(x) + u(p),  L(p) + W_p(d - f(p)) )          where d >  f(p)
```

`d` is the distance from `x` to the piece, and what follows is taken at the piece's point
nearest `x`. `f(p)` is the floor beside it: on the trunk, `F` and
at least the channel's half width and bank; on any other line, its channel's half width and
the 10-block bank of §12.20. `L(p)` is the line's water there (on a dry bed, the bed) plus
`u(p)`. Every term is at least `G(x)`, so the ground never sinks. Where `P` is 0 the ground is
`G(x)` to the bit.

**The wall is a climb through the rock** (§12.5, §12.15), not a table of its own:
`W_p(e) = up(tilt(x), L(p), s * e) - L(p)`, with the stack's `Stack::up` at **the column's own
tilt** (§12.15: the folds where a range rose, the steps of the faults). **A hard layer's face
is vertical** (`Stack::up_cliff`, PR 2): a climb that comes into a hard layer stands on its top,
so the layer is a cliff as tall as it is thick (12 to 150 blocks), and the run the climb would
have taken through it, at `s * H` a block, is a ledge on its top. A middling layer rises about
`s * 0.8` to `s * 1.2` a block, a soft one `s * 0.45` to `s * 0.65`; over 600 blocks of height
the wall still rises `s` a block on average. With `s` 3 to 4 in both kinds (12.21.3) every
layer that is not hard rises more than a block a block, 1.35 at the least, so **a wall does not
lean back above a ledge** (`a_wall_never_leans_back_above_a_ledge`). A ledge is `T / (s * H)`
blocks wide, the hard layer's thickness over the slope it would have climbed at: about 1 to 30
blocks at `s` 3 to 4. Every hard layer has one. Both are the owner's, with C (below).

**The owner's decision on the walls, 2026-12-22.** He was shown the wide test canyon from the
rim and from the floor, with the cover of PR 2b on, built two ways: A, the wide kind at `s` 3
with sloping faces; and B, the wide kind at `s` 1.5 to 2 with each hard layer's face vertical
and a ledge on top. In his words (translated): "I do like the idea of that ledge, but to be
honest I don't think it looks that nice in this version. It now looks as if the whole mountain
stands on a plateau. The wall runs back too far above the ledge. Going by the pictures I would
say A. I do like the ledges, but I don't really want the mountain to be steeper on one side of
the ledge than on the other." Then, correcting how that had been read: "You misunderstood my
answer. It is not A with ledges perhaps later. The answer is that neither of the two is really
great, and that I do like those ledges. So I want a combination of both. The ledges are not
something for later that might be nice." And: "Just so you don't misunderstand: a mountain may
well change in steepness. Above all it has to look realistic, with those ledges and so on."
So the wall is a combination, C: B's cliffs and ledges at A's steepness. The wide kind's `s`
went from 1.5 to 2 up to 3 to 4, so its ledges are half as wide as B's and the slopes above
them twice as steep.

**The owner's approval of C, 2026-12-22.** He was then shown C from the same two places, with
the cover on, beside A and B, and answered (translated): "Yes, C." So the wall is settled: each
hard layer a vertical cliff as tall as it is thick, with a ledge on top `T / (s * H)` blocks
wide (about 1 to 30), a ledge on every hard layer, and both kinds at `s` 3 to 4. The colours
are not part of this decision and stay PROVISIONAL (12.21.9).

Why vertical faces, besides the look: in blocks a face of `s * H` is a stair along any bearing
near the grid's while it rises under some 5 blocks a block, and a walk with steps of one block
climbs it. At `s` 1.5 to 2 (2.4 to 5.6 a block) the walk found 18.9 ways up per 10 km of the
wide test canyon's wall with sloping hard faces (17.8 with a plain wall of `s` a block), and
none with vertical ones (`a_canyon_is_an_obstacle`). Because `up` works in the
stack's own heights at the column's tilt, **a layer's edge stands at one height above the tilt
all along a wall**, whatever height the river has there, and every cliff and ledge lies in the
column's own layer. Where the folds are flat (plain land) the bands run level, as in the film;
in a range they lean and bend with the folds, and at a fault they step. Along a folded wall the
tilt moves the wall's height as well (a layer that dips towards the river brings its cliff
nearer), so its ledges slope with the layers, as in tilted rock. The wall climbs from the line's
water, not from `G(x)`: next to the floor the valley side of the world without canyons shows
(lifted by `u`) until the wall rises above it. The rim is not smooth: the streams on the plateau
notch it (below), and no noise is added.

**The lift of each line, `u(p)`: the highest it can be without breaking a rule.** It is an
integer (1/256 block). At every point `p` of every line of the canyon there are four upper
bounds:

1. **Never above the land's own lift**: `u(p)` is at most `U * P` at `p`, less what `U * P`
   falls across the channel's width, so the whole channel lies under the lifted land.
2. **The water falls**: a point is never lifted more than any point upstream of it (one that
   drains into it).
3. **It grows slowly upstream**: by at most `g` a block, `g` by the channel's width `w` at the
   point:

   ```
   g = s                         w <= 4
   g = s * (0.02 / s)^t          4 < w < 16,   t = log(w / 4) / log 4
   g = 0.02                      w >= 16
   ```

   The logarithm of `g` is linear in the logarithm of the width: a power law, which is how the
   slope of real streams falls with their size. At a join a branch starts from the lift of the
   line it joins. PROVISIONAL, as the kinds are: how many ways down there are is the owner's
   to judge (12.21.12). Until PR 3a this said "between by the logarithm of the width", which
   reads two ways; the other is `g` itself linear in that logarithm, `g = s + (0.02 - s) * t`.
   A stream 8 wide then rises 2.0 blocks a block in the narrow test canyon and 0.77 in the
   wide one, where the power law gives 0.28 and 0.17. `a_canyon_is_an_obstacle` finds no way
   up with either: 0 per 10 km of wall in both test canyons. On these canyons it cannot tell
   the two apart: of the narrow one's 1,142 lifted points 1,126 lie on a channel 4 wide or
   less, where both give `s`, 16 between, and none on a wider one, and the walk reaches 2 more
   columns with the power law; the wide one lifts no line. The power law stays, as the way
   real streams fall. (Under 4 it was 0.3 until 2026-12-21: a ramp a player walks down.)
4. **No other line's term passes under a channel**: across the channel and banks of `p` (its
   floor `f` either way, square to the line), every other line's term stands at least at the
   column's ground lifted by `u(p)`, that line's lift taken at the downstream end of the
   segment its nearest point lies on (by bound 2 the lower end). So where two floors meet they
   stand at one height (a branch
   crosses the trunk's floor at the floor's level and climbs from its foot), and on a line's
   floor no other line's term is lower than its own.

Each bound on a point is a rising function of another point's `u` and never below it. So one
search over the line points in the order of rising `u` (as the climb's own search, §12.1 and
§12.5: what is settled first stays settled; ties by the point's index) finds, for every point,
the highest `u` that breaks none. That makes the lift of the lines exact. (Bound 4 takes the
other line's lift at the downstream end of its segment so that it is a function of one point:
with the lift between the two ends the search had to be run again until nothing changed, 941
times on the narrow test canyon.) Without bound 2 (a
lift that grows from the mouth and is capped by `U * P`) a line that enters the lifted land from
outside would climb, because its cap rises with `P` along its course. Bound 2 carries every cap
downstream, and what follows from it is the look of the canyon:

- **The trunk, and every line that comes in from outside the lifted land draining at least
  `A_SIDE` (below), keeps its level** (`u = 0` from where it enters). It runs through the
  plateau in a canyon as deep as the land is lifted. These are the canyon itself and **its big
  side canyons**, open at the front.
- **A line that rises on the lifted land and runs to the trunk is lifted** more the further up
  it is. **A brook comes down the wall in a chute**: its bed may rise as fast as the wall does
  on average (`g` = `s`), so it cuts a slot through each cliff and falls over it, and is no way
  down. Only a larger stream, whose `g` comes nearer a river's 0.02, cuts **a side canyon that
  grows shallower upstream** with a floor one can walk; the plateau is 5 to 8 km across, so it
  feeds few of those, and they are the canyon's natural ways down.
- **A line that runs off the lifted land** comes down the front: a brook on its surface (the
  front rises at most `1.5 U / 1,500`, 0.45 a block, less than a brook's lift may grow), and a
  larger stream or a river in a gully it cuts back into the plateau.

**As built (PR 3a, `canyon/lift.rs`).** `u` is kept at every point of the record (every 12th
point of the drawn line and its last, 12.21.4) and is linear between; the bounds hold at the
points. Bound 1 takes the least `U * P` over a square round the point as wide as its channel
and the longer segment beside it, and a block (`Canyon::min_lift_in`, exact: along a row or a
column the lift is linear between the lines of `P`'s lattice, so the least lies on the square's
edges or on a line of the lattice), so a channel whose lift is linear along a segment stays
under the lifted land. Bounds 2 and 3 follow each line from its
last point to the line whose first point that is (the river lines' own joins, 2,711 on the
narrow test canyon), or failing that to the nearest point of another line within 2 blocks (2
there, where the trunk's line is drawn on from a neighbouring cell). Bound 4 is read at the
columns across each point, one a block, and only where another line's term could come under
what bounds 1 to 3 allow: on the narrow test canyon 12,934 columns hold a point under a line
that keeps its level there, and 202,463 tie it to a line the search lifts. The trunk keeps its
level by decision; a line from outside keeps it by bounds 1 and 2; a line lifted all the way is
left out of the record. Of the narrow test canyon's 2,500 points off the trunk 1,142 are
lifted, 456 of them part of the way; the wide one's lines of `A_SIDE` all come from outside,
and it lifts none. A lifted floor wears the land's cover, as the floor at `u = 0` does: a
column whose ground is the land lifted by a line's `u` is grass and soil, and may grow trees;
and a square whose corners have one winner is the floor's (no term read) only where that
winner keeps its level. A line under `A_SIDE` is still lifted with the land; the brooks are
PR 3b (12.21.11).

**Which lines from outside: those that drain at least `A_SIDE`, 30 km²** (added with 1b, from a
measurement). That is a river 4 blocks wide where it is wet, the width under which bound 3
calls a line a brook. With every line from outside kept, the plateau was a maze: on the 11
canyons of seeds 4000 and 7000, 6 to 52 lines entered each one's lifted land, and every one of
them would cut a canyon as deep as the trunk's. Counted by what a line drains where it enters
(the trunk's own entry among them):

| A line drains at least | Lines entering one canyon |
|---|---|
| anything | 6 to 52 |
| 4 km² | 4 to 18 |
| 16 km² | 2 to 15 |
| 30 km² | 2 to 6 |
| 64 km² | 2 to 4 |

A smaller line from outside is lifted with the land, as a line of the plateau is: its bed climbs
the front, by at most `1.5 U / 1,500` a block (0.45), so its water cannot follow it. Where that
water goes is the owner's (12.21.12); proposed: it sinks at the foot of the front. Until §12.20
there is no water in the blocks, so nothing is seen to climb. `A_SIDE` is how cut up the plateau
is, and PROVISIONAL with it (12.21.12).

**The water.** The lift is added to the water as to the ground: a column's water stands at its
§12.20 level plus the lift there, and over a line's channel and banks that lift is `u` of that
line, by bounds 1 and 4. So every line's water falls through the canyon and stays in its
channel, and no water stands over its neighbour's ground. The trunk's water and floor are the
world's own (`u = 0`). Nothing else in the canyon holds water. Until §12.20 is in `main` there
is no river water in the blocks, and the water's part of this rule comes with it.

**What covers it.** The plateau and the floor keep the world's own cover: grass and soil, and
trees on the floor of the wide kind. `main` has no rule that bares a steep slope: a column's
blocks go by depth alone (one surface block, three of soil, then stone), so a wall made of steps
of 5 to 11 blocks would show a green and brown edge on every step. The canyon brings one rule,
read where the column is made (as the river's wet flag is, §12.20), so that level 0's blocks, a
coarse riser, a far quad's top and the trees all read it: **where the wall at a column rises
`s * H >= 1` (45 degrees or more, a cliff) the column is bare rock from its surface down; where
it rises less (a bench) grass lies straight on the rock; a wall has no soil; no tree grows on
bare rock.** PROVISIONAL: the trial's walls were about 80% bare rock, and that is what the
owner saw.

As built (PR 2b): the cover is a field of the column record (`Column::cover`: `Land`, `Bench`
or `Bare`), worked out with the column's ground in the same pass (`Walls::cover`), and
`WorldGen::layer_at` reads it, so every reader above does: level 0's blocks, a coarse cell's
top and risers, a far quad's top, sides and trees. What the wall rises at a column is the slope
of `R` at the column's height in the stack, `1/H` of the rock it climbs on from there
(`Stack::wall_slope_at`). On a hard layer's top, where the cliff climb stands flat (a ledge),
it rises nothing, so a ledge is a bench: grass on the rock, a green line along the lip of each
hard layer's cliff. Measured on six nodes of 64 x 64 up each test canyon's walls: the narrow
kind's wall columns are 91% bare rock, the wide kind's 85%. With C (2026-12-22) every layer
that is not hard rises more than a block a block, so the green on a wall is its ledges. With
B the wide kind's were 49% bare: its soft layers climbed at `s * H` under 1, and were benches.
**A ledge under 8 blocks wide is bare rock** (`GRASS_LEDGE`, 2026-12-24, PROVISIONAL): the
owner flew through a canyon and found the green line along the lip of a cliff odd (*"dat randje
omhoog is beetje vaag"*), and the green at the bottom fine. The width counts from where the
wall climbs on, so a floor inside a hard layer leaves only the rest of its ledge.
The rule is not tuned to a share; 12.21.12 has the question. A
far quad of 32 to 511 reads the walls at its samples, cover included (4a, 12.21.5); one of 512
or wider reads the lift alone until parts 1 and 2 hold their lines, and so wears the land's
cover.

**Caves** are carved under the lifted surface as under any other, so a wall may show one in its
side (as #535 allows a cliff to).

#### 12.21.3 Which rivers, and how many

- **Cells of 64 km**, a quarter of a map-level-1 region (65,536 blocks a side). A cell decides
  its canyons from its own map-level-1 nodes and lines alone, as a pure function of the seed and
  the cell. **Every canyon's box** (where `P > 0`, plus its walls' reach, plus one level-1 node
  spacing) **lies inside its cell.** So no canyon crosses a cell border, none overlaps another,
  and a column asks one cell.
- **Candidates**: a stretch of 8 to 16 km (by hash) of a wet level-1 line, downstream from a
  node, where
  - the river drains at least `A_TRUNK` where the stretch starts: 250 km^2, a river some 10
    blocks wide (chosen; the score below still takes the largest river that fits);
  - the box is on land, at least 3 km from every coast, and holds no closed basin (a
    volcano's crater is one, §12.4): a basin's water stands where the maps put it, and a lift
    under it would tip it. `basin_free` asks it of the nodes of map level 1 under the lifted
    land. **A lake refuses no canyon.** The lift wins: a lake whose pan meets the lifted land
    holds no water and stays as a dry flat pan (`LAND.md` §5.5).

  Any landscape may hold one: plain land, a range, a plateau and its ring (the owner,
  2026-12-21; until then this rule kept ranges and rings out, so that the layers would lie
  level).
- **Through a range** the rule is the same. What follows from it:
  - **`U` is neither capped nor made smaller** (PROVISIONAL, under 12.21.12). The world has no
    height limit (`PROPOSAL_VERTICAL_WORLD.md`). In this rule the lift *is* the canyon: every
    term is at least `G(x)`, so at no lift it changes nothing, and a lift that shrank with the
    range weight would make the canyon shallower in a range and end it where the range is full.
    With the full lift the walls rise from the river at `s` until they meet the range's own
    slopes lifted by `U`: the gorge is `U` deep plus what the valley's sides rise across the
    wall's width (for the narrow kind, with sides of 0.5 to 1 a block, some 75 to 180 blocks
    more), and the range's peaks within `half` stand `U` higher, less over the front.
  - **The walls show the folds** (12.21.2): the bands lean with the layers instead of lying
    level, which is how the owner wants the rock anyway (12.21.8).
  - **The test of the bands** measures a layer's edge above the column's tilt, not its height
    (`a_walls_layer_edges_follow_the_tilt`, 12.21.10): one height holds only where the folds
    are flat.
  - **The cost**: the placement checks one thing fewer. A wall's column reads its tilt from the
    record (12.21.4) and climbs at it. In folded land the first lever of 12.21.7 (a wall per
    line point as a short table) does not hold, because that table is for one tilt; each term
    is then a distance and a climb, as 12.21.7 counts already. The budget's test takes a canyon
    across a range as well as one on plain land.
- **The score** is the river's size, less a share for every level-1 line that joins the
  stretch from outside the box (each one is a side canyon as deep as the canyon itself,
  12.21.2).
- **At most two a cell**: the best candidate, kept with one chance; then the best that does not
  overlap it, kept with another. **Aim: 1 to 2 canyons per 64 x 64 km of land on average.** The
  two chances set it, and the count over eight seeds is a test (12.21.10). PROVISIONAL: how
  many is the owner's. A map of 64 km with the canyons drawn on it goes with the first PR.
- **How the count was set** (`how_many_with_other_numbers`, the four cells of one inland
  map-level-1 region of each of eight seeds, 26.9 cells of land). With `A_TRUNK` at 2,000 km^2,
  as first written, the cells held 0.37 canyons per cell of land even with both chances 1: in
  most cells of 64 km the largest river drains 700 to 1,800 km^2, and the box must fit inside
  the cell. Canyons per 64 x 64 km of land:

  | `A_TRUNK`, km^2 | chances 1 and 1 | 1 and 0.8 | 0.9 and 0.7 | 0.9 and 0.6 |
  |---|---|---|---|---|
  | 150 | 1.56 | 1.52 | 1.41 | 1.30 |
  | 250 | 1.45 | 1.41 | **1.30** | 1.23 |
  | 400 | 1.11 | 1.08 | 1.00 | 0.93 |
  | 1,000 | 0.52 | 0.52 | 0.52 | 0.48 |
  | 2,000 | 0.37 | 0.37 | 0.37 | 0.37 |

  250 km^2 with chances 0.9 and 0.7 lies inside the aim with room on both sides: 35 canyons
  over the eight seeds, 18 of them wide, and 25 lie partly over a range (range weight above 0
  somewhere under the lifted land), so nothing keeps ranges out.
- **Two kinds, by hash, about one in two** (PROVISIONAL, the owner's: *"soms echt diep, maar
  soms ook erg breed"*):

  | | deep and narrow | wide |
  |---|---|---|
  | lift `U`, blocks | 300 to 450 | 200 to 350 |
  | wall steepness `s` (rise a block, mean over the stack) | 3 to 4 | 3 to 4 |
  | floor `F` each side of the trunk (at least the river's) | 8 to 20 | 150 to 500 |
  | rim to rim at full lift (follows from the above) | about 170 to 380 | about 400 to 1,250 |
  | a hard layer (`H` 1.6 to 2.8) | a vertical cliff as tall as the layer, a ledge on top | the same |
  | a middling layer's (`s * 0.8` to `s * 1.2`) | 2.4 to 4.8 | the same |
  | a soft layer's (`s * 0.45` to `s * 0.65`) | 1.4 to 2.6 | the same |

  Until 2026-12-21 the wide kind had `s` 0.5 to 1 and `F` 40 to 100: a wall one could walk up
  almost anywhere, which is no obstacle. Then `s` went to 1.5 to 2, every hard and most
  middling faces steeper than a block a block, and `F` up so that it stays as wide. That was not
  enough: in blocks a face that steep is a stair along bearings near the grid's, and PR 2
  measured 18.9 ways up per 10 km of the wide test canyon's wall. A hard layer's face is now
  vertical (12.21.2), and the walk finds none. On 2026-12-22 `s` went to 3 to 4, the narrow
  kind's, at the owner's word (12.21.2): at 1.5 to 2 the soft layers above a ledge leaned back
  until the wall read as a mountain standing on a plateau. Its width is now its floor alone: a
  wide floor (with trees, 12.21.2) between walls of cliffs, ledges and steep slopes. He approved
  C from pictures the same day (12.21.2), so the steepness row and the three rows of the layers
  are settled; the lift, the floor and the share stay PROVISIONAL.

#### 12.21.4 The record, and who makes it

**One record per canyon**, made on the background workers as a region is, and kept as regions
are: a small cache of its own, the least recently used out, never one somebody holds. Nothing in
a frame makes one. It has three parts, one for each map level that draws it:

| Part | Made from | Holds | Read by |
|---|---|---|---|
| 1 | the cell's map-level-1 region | the cell's decision; per canyon its kind, `U`, `s`, `F`, the stretch, the box, `P` on a lattice of 128 blocks (a column mixes four points, in integers), the colours' reference height, the level-1 lines in the box with their `u` | every distance; the bounds |
| 2 | the box's map-level-2 regions | the level-2 lines in the box with their `u` | far quads 512 to 2,047 wide |
| 3 | the box's map-level-3 regions | the level-3 lines in the box with `u` at their points (linear between, every bound held at every one), `f`, the rock's tilt, each piece's wall reach, and per 64-block cell the pieces that can reach it | the blocks, and far quads up to 511 |

- **Each level's lines get their `u` by the same search**, on that level's own network. The big
  lines (the trunk, the side canyons from outside) are the same rivers on every level, within
  the distances of 12.21.2.
- **A line lifted all the way to the land's own lift is not kept**: it changes nothing.
- **The rock's tilt** over the walls' reach is worked out once, into the record, whether or not
  the maps climb with the rock (12.21.8): §12.15's folds on its 16-block lattice, mixed as the
  level-3 fit mixes them, and each fault in the box as its line and throw. A wall's column reads
  its tilt there; no column asks a noise. On plain land with no fault the tilt is 0, and the
  record says so.
- **A column reads the record; it never works it out.** As for the rivers (§12.20), the
  **winners** are found per job (a tile, a node, a far patch): at each point of the lattice of
  multiples of 8 blocks, the piece that gives the lowest term. A column takes the lowest term
  of the winners at its square's four corners, and at the middle where those differ, each
  worked out exactly (a distance and one climb through the stack). Nothing is interpolated, so
  a cliff stays a cliff, and a tile, a node, a far patch and a lone column agree by
  construction.
- **No job starts before what it reads exists.** `Maps::prepare` makes the parts the job's area
  and width need, after the regions they are made from, and `Maps::ready` says no until they
  are made; meanwhile the coarser parent stays drawn (§12.3, item 6). The eye's list makes the
  parts of the view as it makes its regions. A column asked on the thread that ticks before its
  part exists makes it, and is counted as made by others, as a region is
  (`a_prepared_node_is_read_without_making_a_region`).
- **Deterministic** (Rule 1): integer heights and lifts, positions as the maps' (floats with
  `+ - * /`, `sqrt` and `floor`), the search ordered by an integer key.

**Part 3 as 1b builds it** (`canyon/walls.rs`). The lines are every map-level-3 line that drains
at least `A_SIDE`, all at `u = 0`: the trunk, the side rivers from outside, and the few lines
that grow that large on the lifted land itself, which the search of PR 3 will lift (telling
them from the lines from outside needs the upstream order the search walks anyway).

- **The trunk is told by its size**: a line that drains at least half `A_TRUNK`, and its floor is
  `F`. At map level 3 a node's `down` does not follow the trunk: where the trunk is a seed line
  of the map above, the next node down can be one the river list leaves out, and the line is
  drawn on from a neighbour. So the search of PR 3 walks the lines' pieces, not the nodes'
  `down`.
- **A piece is one node's line**: every 12th of its drawn points (a block apart) and its last,
  each with `L` (the bed) and `f` (the channel's half width and the 10-block bank). Every drawn
  point lies within a block of its piece on the test canyons (1% more than half a block away),
  which the bank takes.
- **Its reach** is the farthest its wall can stand under the lifted land: over every square of
  256 blocks it can reach, `f + (top - L_min) / (256 s) + 16` blocks, `top` being the maps' upper
  bound of the square's ground plus the most `U * P` lifts there. Beyond it the wall stands above
  every column (`no_piece_beyond_its_reach_could_cut`).
- **The lists** are per cell of 64 blocks, not 32: on the wide test canyon the record holds
  2.6 MB instead of 8.3, and a lattice point looks at 11.7 pieces instead of 11.1. Each list is
  nearest first, a speed only: the winner is the lowest key, ties to the lower index.
- **The lines are drawn** in the tiles of 1,024 blocks a kept node's line passes, from the
  map-level-3 regions over the lifted land and a margin round it: the farthest a line can lie
  whose wall still stands under the lifted land, from the maps' bound of the land within 4,096
  blocks.
- **The winners** leave a rare step: in the narrow test canyon 103 of 23.7 million pairs of
  neighbouring columns step more than the wall, the land and the plateau allow, by at most 5.5
  blocks (a column whose corners' winners miss a lower term, near where two lines meet); in the
  wide one 6, by less than a block (`a_walls_steps_are_the_walls_slope`).
- **The maps keep** 256 cells and 8 records of walls.

**Part 3 as PR 2 builds it** (`canyon/walls.rs`, `map/rock.rs`): what 1b has, and the rock.

- **The climb**: the stack of the maps' seed (`Stack::new(seed, false)`, the one
  `Maps::with_rock` climbs), made once for the maps with the first record, and two tables over
  2,048 blocks: the least a climb of a cost rises from anywhere, and the most cost a rise needs
  from anywhere, both exact (`the_least_rise_and_the_most_cost_bound_every_climb_and_are_reached`).
  The reach and the margin take the most cost, the winners' shortcuts the least rise; at one
  tilt a shortcut takes the climb itself, over a square's range of tilts the least rise over
  that range of starts (`Stack::min_rise_in`, exact against a search of every start).
- **The tilt**: per cell of 64 blocks, the folds' tilt at the 25 corners of its 16-block
  lattice, mixed as the level-3 fit mixes them, or nothing where the cell is flat (the tilt is
  0). A cell a fault may throw also keeps the fault lines that may reach it, each with its
  throw, and per corner the bend of the folds before the faults. A column's tilt is the rock's
  to the unit where no fault throws, and within 32 units (an eighth of a block) where one does,
  from the order the throws are added in (`the_walls_tilt_is_the_rocks`: 15 at most, measured).
- **The winners are found by the plain climb's wall** (`up`), and a column's term is the
  cliff's (`up_cliff`). The cliff never puts a wall the plain climb puts lower above it, so the
  winner's term is still the lowest; on a ledge two walls tie, and the plain climb tells which
  drops below the ledge first. The bounds are the plain climb's, and so bounds for the cliff,
  which only stands higher.
- **A list is in the order of the least key each piece can give anywhere in its cell** (at any
  tilt, from the table), ties to the lower index, and the search stops at the first piece whose
  least key is above the best found. A lattice point of the wide canyon looked at 71 pieces to
  find one before; the bounds at the point's own tilt cut what the order leaves.
- **A job's patch finds a square's winners when a column first reads it**, not for the whole
  padded area its tile covers: a node job reads a part of it.
- **Part 3 takes** 46 ms (narrow) and 346 ms (wide) once its regions are made, and holds 2.5
  and 4.7 MB. The wide one's margin grew with the most cost a rise can need through soft
  layers (the plain wall needed `rise / s`), so it reads more regions: some 170 ms of it is
  making them, and 26 ms the folds' tilt.

**Part 3 as PR 3a builds it** (`canyon/lift.rs`): what PR 2 has, each line at its lift.

- **Two records.** The search reads the other lines' terms from a record of every line drawn,
  each a piece whatever its reach (at least 4 blocks, so a line that reaches nothing still
  carries the bounds along its course), at `u = 0`. The record kept is made after it from the
  lines at their lift, but those lifted all the way, with the first one's tilt (its lists
  cover every cell the second's do), and each reach worked out once for a line the search
  leaves at its level.
- **The joins**: a line's last point that is another's first, to the bit, or the nearest point
  of another line within 2 blocks (in squares of 4 blocks), never round a loop.
- **Bound 4's columns** come after a first search of bounds 1 to 3, only where those lift a
  point, and skip a line whose least wall there (from its box, lowest `L` and widest floor)
  clears what they allow.
- **Part 3 takes** 82 ms (narrow) and 394 to 396 ms (wide), from 45 and 343 to 348: the second
  record, and on the narrow canyon the search's columns. It is made once a canyon, by a worker.
  With C (12.21.2) the wide canyon's takes 99 to 100 ms: its margin is half as wide.

#### 12.21.5 Every distance

The far terrain draws the same ground. What each width reads (`lod_level`, §12.13):

- **Quads up to 16 wide** read the tile, so the column rule itself.
- **Quads 32 to 511 wide** (map level 3): the column rule at the quad's samples, keeping a
  line's term only where its canyon is at least `q / 2` across, rim to rim (from part 3).
  Narrower ones fall away, as a river narrower than half a cell does (§12.20).
- **Quads 512 to 2,047** (map level 2): the same rule with part 2's lines. **From 2,048** (map
  level 1): with part 1's.
- `U * P` is the same lattice at every width.

At the two switches a line moves by what its two levels' lines differ: at most 34 blocks at
512 and 274 at 2,048 (8 and 61 at p90). §12.7's allowance, a 16th of the quad for 90% of the
cells and an 8th for 99%, is the test (12.21.10). A brook's gully, which only map level 3 has,
falls away by the width rule before 512.

**As built (PR 4a, quads of 32 to 511).** `WorldGen::lod` hands a far patch of map level 3 the
canyons' patch with the walls and the least width `q / 2` (`Maps::canyon_patch`;
`maps::reads_walls` is the one place that says which widths read them). `prepare` makes part 3
for such a patch and `ready` waits for it, as for a tile.

- **How wide a canyon is at a point of the record** (`Walls::width_at`): its floor either
  side, and on each a wall at the canyon's `s` from the line's level up to the highest the
  lifted land can stand over the point's square of 256 blocks (the maps' upper bound of the
  ground there and the most `U * P` lifts it): `2 * (f + depth / s)`. Kept per point with the
  record, linear between two points, and per piece its widest. It is the upper bound's width,
  so a line is never dropped where its real canyon is wide enough.
- **A far quad's sample finds its winners alone** (`Walls::winner_wide`): the lowest key among
  the pieces that reach the lattice point and whose canyon is at least `q / 2` across at their
  point nearest it, ties to the lower index. A far patch's samples lie a lattice cell or more
  apart, so nothing is kept on the lattice for it. The rule after that is the column's
  (`ground_in`), over the far patch's own ground.
- **What falls away, on the two test canyons**: a quad of 32 drops no line (a floor alone,
  channel and banks, is 20 across); one of 64 only a brook's floor at the front, where the land
  is hardly lifted; one of 128 lines whose canyon is up to 80 blocks deep; one of 256 up to 198
  (narrow) and 82 (wide). The trunk is at least 254 (narrow) and 767 (wide) across where the
  land is lifted in full, and every quad of map level 3 keeps it there.
- **No hole where one patch keeps a line and its neighbour drops it.** A dropped line is under
  `q / 2` across, so its canyon is under `s * q / 4` deep, at most `q` at `s` 4; a far patch's
  skirt hangs `4 q` and its error below its edge (`far::PatchHeights::skirt`). The patch that
  drops the line stands higher there, never lower (but for the winners' rare steps, 12.21.4:
  11 and 12 of 143,650 columns round the test canyons' walls at quads of 128 and 256), so its
  envelope still covers what the finer patch draws.
- Quads of 512 and wider read the lift alone until parts 1 and 2 hold their lines (12.21.11):
  from some 33 km at the game's 16 pixels a quad, a canyon is lifted land without its cut.

#### 12.21.6 The bounds

- **Lower: the maps' own**, always right, because lifting never lowers.
- **Upper: the maps' own plus `U` times the largest `P` over the area**, from part 1.
  `surface_bound_known` answers `None` while a part 1 it needs is not made, as it does for a
  region (the far selection then takes the whole range, as now). `surface_bound` and `prepare`
  make it.
- **The largest `P` over an area comes from the maxima of its squares** of 2, 4, 8, ... lattice
  points (`canyon/most.rs`), a third more than the lattice itself. The far plan asks it for every
  patch of a walk, on the thread that draws: read point by point that was 7 to 8 ms a walk
  between a canyon's walls, and is 0.24 (`BENCHMARKS.md` ¹⁴²).
- Everything that reads a bound (the sky test of a node, which chunks of a column stream, the
  box of a far patch, a stand-in's floor) reads these two. None reads the canyon by itself.

#### 12.21.7 Cost

- **No noise per column.** The canyon adds no noise anywhere: its lines are the maps' lines, `P`
  is a distance kept on a lattice, the walls are the stack.
- **A column inside a box**: four reads of `P`, and four or five terms of the winners, each one
  distance and one climb. **A column outside every box**: one comparison (does its cell have a
  canyon whose box holds the job), and the ground to the bit.
- **Budget: a node job inside a canyon costs at most 1.25 times the same job on plain land.**
  Measured by a test in a release build (12.21.10), not by `--bench`: the whole `build_node`
  (ground, blocks, mesh) of the nodes of map levels 0 to 3 the surface passes through over
  squares on a canyon's walls, against the nodes it passes through over the same squares with
  the canyons off, per node, for a canyon on plain land and one across a range. The same place,
  so the rivers and the relief under it are the same and only the canyon differs, its walls'
  faces included. (Not the same node keys: over a wall most of them would be sky with the
  canyons off. A wall has more nodes than flat land; those count as jobs, not as cost.)
- **Levers, if the budget is not met**, both exact: where the tilt is flat, the wall of each
  line point as a short table (the climb is linear inside a layer, so a wall is some ten
  straight pieces; one search instead of two through the stack; in folded land every column
  has its own tilt, so there it does not apply), and skipping the terms in a square where the
  plateau or the floor wins at every corner by more than the steepest wall can close inside
  the square.
- **The record**: the time and bytes of its parts, and a cold start with a canyon in view against
  one without, are measured when it is built and written here.

**Measured with 1b** (the plain wall; `crates/world/tests/canyon_cost.rs` in a release build on
the M3, each world's fastest of five rounds, with other sessions' work on the machine). A node
job over the walls, against the same squares with the canyons off:

| Test canyon | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| wide, on plain land | 1.25 to 1.26x (4.3x the vertices a job) | 1.22x (4.1x) | 0.96x (1.7x) | 0.97x (1.2x) |
| narrow, across a range | 1.08 to 1.09x (3.1x) | 1.16x (2.3x) | 1.04x (2.0x) | 1.01x (1.2x) |

(Four runs of the code as built.)

The first version cost 1.36 to 1.62x. Six exact levers brought it here: **a job keeps each
column it has worked out** (a node job reads a column's ground three to six times); **each
square's winners are found once for the job**, not read from its corners column by column; **a
square whose four corners have one winner reads no term** where those corners alone show that
every column of it is on that piece's floor, or that every column is off it and the lifted land
stands under its wall, with half the square's diagonal allowed either way; **the distance to a
piece has no division** (each segment keeps
`1 / length²`); **each list is nearest first**, so the winner's search passes over the rest by
their boxes; and **a piece keeps every 12th point** instead of every 6th (6.9 ns a distance
instead of 12.4).

Working a column out on a wall adds under 29 ns to it (measured before the winners were found
once a square; a tile's column without the canyons costs 14.6 ns, §12.15), and 4.4 ns where the
lift alone is read. Counted by the columns a job reads, that is at most 5 to 8% of a level-0
job on a wall; the rest of the difference is what a wall's node holds, four times the vertices
of one on flat land, and its parent's (the morph's) the same. **The wide canyon's level-0 jobs
miss the budget by under a hundredth**: 1.25 to 1.26x, and the test fails there in every run.
Making the rule free would give back the 5 to 8%; what is left is the mesher's, a wall job
having four times the faces of a flat one. Whether the budget should count a wall's faces at
all, or the mesher should carry them, is not this section's to settle; the budget stays 1.25.

Part 3 takes 19 ms (narrow) and 46 ms (wide) once its regions are made, and holds 1.3 and
2.5 MB; the maps keep 8. A cold start with a canyon in view is measured when the canyons go on
in the game (PR 4).

**Measured with PR 2** (the walls in rock, hard faces vertical; the same test and machine):

| Test canyon | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| wide, on plain land | 1.24x (4.0x the vertices a job) | 1.14x (2.5x) | 1.00x (1.4x) | 1.00x (0.9x) |
| narrow, across a range | 1.26x (3.7x) | 1.12x (2.9x) | 1.00x (1.9x) | 0.94x (1.2x) |

The test fails at 1.26x, as it did with 1b, and the budget stays 1.25. What was tried, at
level 0 (the worst): the rock's walls with sloping hard faces first cost 1.46x (wide); bounds at
the point's own tilt moved nothing (1.45 to 1.46x); lists in the order of a cell's least key,
the search stopping past the best, 1.42x; a square's winners found only when a column reads
it, 1.36x (and levels 2 and 3 from 1.10 and 1.28x to 1.00 and 1.02x); the hard faces vertical,
1.24 to 1.26x, the wide kind's vertices a job from 4.9x to 4.0x. A profile of the wide canyon's
level-0 jobs puts the canyon's rule at 7.7% of a job and the mesher at 63%, and the same code
with a plain wall measured 1.28x (wide) and 1.14x (narrow): what is over is the walls' faces, as
with 1b, not the rule, and the rule made free would give back some 0.03x.

**Measured with the canyons in the game** (the rock in its coloured bands; the same test, on the
Windows laptop, 2026-12-23, with other work on the machine):

| Test canyon | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| wide, on plain land | 1.10x (3.0x the vertices a job) | 0.97x (2.0x) | 1.04x (0.9x) | 1.02x (0.9x) |
| narrow, across a range | 0.93x (3.6x) | 0.80x (2.0x) | 0.77x (1.5x) | 0.98x (1.0x) |

Another machine than the tables above, so these are read against 1.25 and not against those.
A far patch over a canyon costs 1.1 to 2.1 times the same patch without it (quads of 32 to 256).

**The far terrain settles as fast as without canyons: 35 s** (`far_trees::tests::
a_patchs_trees_come_and_go_with_it`, the whole far selection from a cold start on the same
laptop). First it took 194 s. The top of a quad in the ring round a patch reads the ring round
*that* quad, two quads out, and a patch's area ended half a quad out; a column outside it is
answered alone, and beside a canyon that is by the canyon's whole walls, made with the hundred
regions of land under them, for patches of canyons hundreds of kilometres away. The area now
holds every column a patch reads, and `a_far_patch_reads_nothing_outside_its_area` keeps it so.

**Measured with PR 2b** (the cover: bare rock on the cliffs, grass straight on the rock on the
benches; the same test and machine, two runs, both shown):

| Test canyon | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| wide, on plain land | 1.23x, 1.23x (4.0x the vertices a job) | 1.13x, 1.14x (2.3x) | 0.99x, 0.99x (1.3x) | 1.00x, 0.99x (0.8x) |
| narrow, across a range | 1.23x, 1.23x (3.4x) | 1.07x, 1.08x (2.2x) | 0.96x, 0.96x (1.2x) | 0.91x, 0.91x (0.9x) |

The test passes in both runs: the budget is met, at 1.23x. Nothing was done for it. A bare
wall is stone from its surface down, where it was grass, soil and stone in bands at every step,
so the mesher merges its faces into fewer quads: the narrow kind's vertices a job fall from
3.7x to 3.4x at level 0 and from 2.9x to 2.2x at level 1. The cover itself is one lookup in
the stack a wall column, kept with the ground in the job's patch.

**Measured again after `main`'s #553** (a job works each of its columns out once, on plain land
too) **and #559**, merged into this stack on 2026-12-22 (the same test and machine, two runs, both
shown):

| Test canyon | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| wide, on plain land | 1.33x, 1.33x (4.0x the vertices a job) | 1.23x, 1.23x (2.3x) | 1.16x, 1.16x (1.3x) | 1.17x, 1.19x (0.8x) |
| narrow, across a range | 1.29x, 1.29x (3.4x) | 1.21x, 1.21x (2.2x) | 1.20x, 1.20x (1.2x) | 1.11x, 1.11x (0.9x) |

The test fails, at 1.33x, and the budget stays 1.25. Nothing of the canyon changed: the last
commit before the merge, measured again the same night, gives the 1.23x of the table above (1.60
ms a level-0 job against 1.30, wide). What changed is the part of a job both sides share. At
level 0 it got faster by the same 0.41 ms on both sides (1.18 to 1.19 ms against 0.89), so the
canyon's own 0.30 ms a job, the walls' faces and the rule, weighs more against it. At level 3
plain land gained more than the canyon did: 3.9 ms a job against 3.1 (wide). One likely part of
that, not profiled: the patch kept each column it had worked out before `main` did (the first
lever above), and now that plain land keeps them too, that gains the canyon nothing over it, and
the patch still pays for its own copy (an atomic a column, made for every job). Levers not yet
tried, both exact: the patch's copy dropped where the job keeps its columns, and the lift read
once a lattice cell for a row of columns instead of once a column.

**Measured with PR 3a** (the side canyons' lift; the same test and machine, two runs, both
shown):

| Test canyon | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| wide, on plain land | 1.34x, 1.34x (4.0x the vertices a job) | 1.23x, 1.23x (2.3x) | 1.17x, 1.18x (1.3x) | 1.20x, 1.20x (0.8x) |
| narrow, across a range | 1.30x, 1.31x (3.4x) | 1.22x, 1.22x (2.2x) | 1.22x, 1.22x (1.2x) | 1.13x, 1.13x (0.9x) |

The test fails, at 1.34x, as it did before this step (1.33x), and the budget stays 1.25. The
lift adds 0.01 to 0.02x a job, on the wide canyon too, which lifts no line: a term reads its
line's `u`, and a square is the floor's class only where its winner keeps its level. The
vertices a job do not move. Part 3 takes 82 ms (narrow) and 394 to 396 ms (wide), from 45 and
343 to 348 (12.21.4), once a canyon.

**Measured with C** (the walls the owner asked for on 2026-12-22, 12.21.2: cliffs and ledges at
`s` 3 to 4 in both kinds; the same test and machine, after `main`'s #553 and #559, two runs,
both shown):

| Test canyon | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| wide, on plain land | 1.12x, 1.12x (3.2x the vertices a job) | 1.10x, 1.10x (2.3x) | 1.15x, 1.14x (1.2x) | 1.18x, 1.18x (1.0x) |
| narrow, across a range | 1.31x, 1.31x (3.7x) | 1.26x, 1.26x (2.9x) | 1.27x, 1.27x (1.9x) | 1.17x, 1.17x (1.2x) |

The test fails at 1.31x, at the narrow canyon, which C leaves as it was (its `s` was 3 to 4
already): PR 2's 1.26x there, now that `main`'s #553 and #559 have made the work both sides
share faster (a node job works each of its columns out once, on plain land too). The wide
canyon's walls are half as wide: a level-0 job holds 3.2x the vertices of plain land instead of
4.0x, and every level costs 1.10 to 1.18x. Its part 3 takes 72 ms and 3.1 MB instead of 346
ms and 4.7 MB, because its margin is half as wide and far fewer regions are made for it.

**Measured with C and the cover** (PR 2b's branch with C; the same test and machine, two runs,
both shown):

| Test canyon | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| wide, on plain land | 1.10x, 1.10x (3.0x the vertices a job) | 1.06x, 1.07x (2.0x) | 1.11x, 1.10x (0.9x) | 1.14x, 1.14x (0.8x) |
| narrow, across a range | 1.29x, 1.29x (3.4x) | 1.20x, 1.20x (2.2x) | 1.20x, 1.20x (1.2x) | 1.11x, 1.11x (0.9x) |

The test fails at 1.29x, at the narrow canyon, as it did before C. The wide canyon is within the
budget at every level: its bare walls merge into fewer quads than its benches did.

**Measured with C and the side canyons' lift** (PR 3a's branch with C; the same test and
machine, two runs, both shown):

| Test canyon | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| wide, on plain land | 1.11x, 1.10x (3.0x the vertices a job) | 1.07x, 1.07x (2.0x) | 1.11x, 1.12x (0.9x) | 1.15x, 1.16x (0.8x) |
| narrow, across a range | 1.30x, 1.30x (3.4x) | 1.21x, 1.22x (2.2x) | 1.21x, 1.22x (1.2x) | 1.12x, 1.13x (0.9x) |

The test fails at 1.30x, at the narrow canyon: the lift adds 0.01x to C and the cover, as it
did to B. Part 3 takes 82 ms (narrow) and 99 to 100 ms (wide).

**Measured with PR 4a, after `main`'s #548** (rivers in the blocks; the same test and machine,
with other sessions' work on it; two runs, the first on `main` before 4a, the second with it;
4a changes no node job):

| Test canyon | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| wide, on plain land | 0.97x, 0.96x (3.0x the vertices a job) | 0.89x, 0.89x (2.0x) | 0.93x, 0.93x (0.9x) | 0.97x, 0.98x (0.8x) |
| narrow, across a range | 0.95x, 0.95x (3.6x) | 0.86x, 0.86x (1.9x) | 0.91x, 0.90x (1.3x) | 0.84x, 0.84x (0.9x) |

**The test passes in both runs: the budget is met, and by a margin.** Nothing of the canyon was
made faster for it. The rivers in the blocks made the work both sides share dearer: a level-0
job on plain land costs 2.9 ms (wide) where it cost 1.3 before #548, and one in the canyon 2.8
where it cost 1.6. One likely part of why plain land lost more, not profiled: the same squares
with the canyons off lie along the trunk river at its own level and carry its channel and its
water, and the walls above it carry neither. So the comparison may now flatter the canyon;
nothing of the canyon's own rule changed between the table above and this one.

The two levers left untried above, measured now that nothing needs them:

- **The patch's own copy of each column, dropped**: worse at level 0, 1.08x (wide) and 1.05x
  (narrow) against 0.96 and 0.95x, and the same within 0.03x at levels 1 to 3. A level-0 job
  still reads a column through the patch more than once; the copy stays.
- **The lift read once a lattice cell for a row of columns**: reading it costs 2.3 ns a column
  (`reading_the_lift_at_a_column`), so over the 257 x 257 columns of the widest node job that
  is 0.15 ms of 10 to 25, under 1.5%, and under 0.1% of a level-0 job. Not built.

**A far patch over the walls** (`a_far_patch_over_a_canyon`: `far::generate` for the patches of
quads 32 to 256 that hold wall points, against the same patches with the canyons off; no budget
of its own, §12.21.7's is the node job's):

| Test canyon | Quads of 32 | 64 | 128 | 256 |
|---|---|---|---|---|
| wide, on plain land | 202 ms against 142: 1.42x | 93 against 47: 1.97x | 77 against 51: 1.49x | 72 against 61: 1.18x |
| narrow, across a range | 138 against 95: 1.46x | 77 against 46: 1.67x | 94 against 70: 1.34x | 89 against 72: 1.23x |

A far patch's samples lie a lattice cell or more apart, so each finds the winners at its own
four lattice points with nothing shared between them: some 45 to 60 ms a patch over a wall.
Only the patches that hold a canyon's walls pay it; a lever, not built, is to keep the winners
of the lattice points two samples share (quads of 32, whose samples lie one cell apart). The
widths add 8 bytes a point to part 3: 3,267 KB (wide) and 2,592 KB (narrow), from 3,194 and
2,501.

#### 12.21.8 The rock layers in the game: yes, and when is open

**The owner, 2026-12-21: the land gets the rock layers**, *"steenlagen met verschillende
eigenschappen, die het landschap opbouwen"*: layers with properties of their own that build
the landscape, each with one ore, so that a player knows where to dig for it, and running level,
slanting and upright through the ground, so that ores lie deep as well. Switching them on is
**its own pull request, with a new `WORLDGEN_VERSION`**: every world's land changes. Which
properties and which ore each layer has is the rock's own design, not this section's. **What
stays open is when, not whether.**

**The canyons do not wait for it, and it changes nothing in them.** The walls need the *stack*
(`Stack::new` of the maps' seed: which layer lies at which height, and how hard it is), not the
rock in the climb (`Maps::with_rock`). The record takes the stack, and the rock's tilt over the
walls, from the same functions the rock uses (12.21.4). So:

- with the rock off (the game today), the land is as it is and only the canyons' walls show
  layers: level on plain land, leaning with the folds in a range, and stepped by 50 to 300
  blocks where a fault crosses;
- with the rock on, the land's cliffs and the canyons' walls are the same layers at the same
  heights (`a_walls_layer_edges_follow_the_tilt` holds the walls' tilt to the rock's), so
  switching it on changes nothing in a canyon but the land round it, and a canyon's wall shows
  a player which layers, and so which ores, lie at which height;
- upright layers need steeper folds than §12.15 has today, which is the rock's design too. A
  wall climbs at whatever tilt the stack has, so steeper folds show in the walls with no change
  here.

**What switching the rock on costs** (§12.8, §12.15): a tile column at map level 3 about twice
the time (14.6 to 29 ns), a direct fit five times (0.2 to 1.0 µs); +16.4 kB a region of map
levels 2 and 3, about +4.7 MB over a view of 17 x 17 level-3 regions (on 90.6 MB); a region of
map levels 2 and 3 +40 to 75% in the prototype (the engine's bench rows are still to be taken).
The margins it needs are already in, for every world. Every pin of the game's land moves. The
pillars at rock coasts are mended (#540); one coast column of seed 2000, 38 blocks over its
nodes, has not been looked at.

#### 12.21.9 Colours

The walls show the stack's layers as blocks: **stone in other colours**, the same as stone in
everything else (drops, hardness, the tool it needs). Each layer of the stack is filled with
whole bands of colour, so the edge of a cliff or a bench is always the edge of a band.

**The owner chose the colours on 2026-12-22**, from one picture of the two palettes, A above
B: *"ik vind b iets te flats. meer kleurvariatie van a mag wel. tbh vind ik het gras erdoorheen
ook een beetje vaag. het hoeft niet rommelig, maar vind die kleurlagen juist wel leuk staan."*
So: **palette A**, the bright one of the first trial pictures, for its variety; in clean bands,
not a jumble; and no grass scattered over the walls, grass on the ledges only, which the cover
of 12.21.2 already gives (bare cliffs, grass on the benches). B, the calm palette that was in
use provisionally, is gone from the table.

- **One table** (`cubara_voxel::rock`: the first eight of `ROCKS`, and `BANDS`; `ROCK_LAYERS.md`
  §4.1), read by the world (which colours a layer wears), by the
  textures (`texture_art` draws each colour's texture from it) and, through the textures'
  means, by the far terrain: eight colours repeating every 160 blocks of height.
- **A layer is cut into bands of the palette** (`Stack::colour_at`, built by `rock::bands`).
  From the bottom of the stack up, each layer is laid with the palette's colours in their order,
  going on where the layer under it stopped: as many as come nearest its thickness, stretched or
  squeezed together to fill it. Thick bands lie beside thin ones as in the palette, two that touch
  never look alike, and there are about eight to 160 blocks. The cut runs along the layer, so the
  bands follow the tilt. Hardness and the climb know nothing of it. (4b gave each layer one
  colour. That made three to five bands on a wall, as many as palette B, of which he said *"iets te
  flats"*.)
- **The rock blocks are a fixed set, one for each colour**: `cubara:rock_1` to `cubara:rock_8`,
  always registered, each `stone.ron` under another name and texture. (Fourteen while B, the
  longer palette, was in the table.) Changing a colour in the table changes a texture and no
  block id. Saves keep blocks by name (`PHASE2_ARCHITECTURE.md` §8.1); new names change the
  registry's fingerprint, so a client needs the same assets, as with any new block. No block
  has a tint: each colour has its own texture, a calm grain whose mean is the table's colour
  (`every_rock_texture_averages_to_its_colour_of_the_table`).
- **Where**: at every column a canyon lifts (`Canyon::lift_at` above 0, the ground rule's own
  test of whether a column is a canyon's), every block of stone below the cover is the rock of
  its layer's colour, underground and in a cave's wall too: the rock is the rock. Everywhere
  else, and in a world without canyons, rock stays stone and none of the eight is ever placed.
  As built this is the lifted land, not the box's rectangle: the two differ by the rim of the
  box where `P` is 0.
- **A canyon's coloured rock holds no ore, for the time being** (`WorldGen::stone_or_ore`): the
  picture of an ore is grey stone, and it stood as a loose grey block in the clean bands. That is
  seen since iron lies at every height (2026-12-27); until then it kept under y 40 and a canyon's
  rock held it as stone does. Under a canyon's land there is no iron until the rock lies in layers
  and each rock has an ore in its own colour (§12.22.5, #570).
- **Which layer a block is in**: the stack's at the block's middle height under the column's
  tilt (`WorldGen::rock_colour`), the tilt the walls climb with (`Walls::tilt`, 12.21.4). That
  tilt is kept only where a piece's list reaches the column's cell; in the cells beyond, deep
  inside the plateau, it reads 0, so there the bands lie level and step by the tilt at the
  edge of the lists' cells. No wall is there to show it; a tunnel dug through that edge would.
- **Every level shows it as level 0 does** (§9.3, §9.4). A coarse cell is the block level 0
  has at its place (`material_at`, the one rule). Where none of a cell's columns shows a riser in
  its rows, the cell takes what another height of its riser shows, grass, soil or stone, but the
  rock's colour of its own row: 4b took that height's colour too, one cell in a hundred at level
  1 and one in ten at level 3 (reckoned). A far patch keeps the tilt at the middle column of
  each quad and of the ring round them (`far::PatchHeights::tilts`); a quad's top wears its top
  block's colour, and **its walls are cut at the bands' edges**, one face a band
  (`far::mesh_rock`), so a far cliff shows the bands the blocks show. **A wall is cut at the
  tilt of the lower of its two quads**, the land it stands on: the middle of the higher one can
  lie behind the rim, in the cells whose tilt reads 0. A face carries the colour with the water flag, in
  four bits (`FarFace::pack`: 0 ground, 1 water, 2 to 12 rock; the eleven of `ROCK_LAYERS.md`), and `far.wgsl` draws
  the stone's share of its mix in the mean of that colour's texture. A face that shows no
  stone, grass on the plateau, carries none and merges as it did.
- **A patch over a wall has more faces than one of a top a quad and a wall a line** (3,136).
  The most measured over the walls and floors of the test canyons is 5,694 (quads of 32 across
  the narrow one; 3,711 while each layer had one colour). The renderer refused more than 3,136, so
  the first picture with canyons on stopped the game. Now the limit is `far::PATCH_MAX_FACES`,
  16,384, the most that 16-bit indices reach, and a patch that would still go over it draws its
  walls whole, each in the colour of its top block. Four classes of runs came with it (5,793 to
  16,384 faces); a class with nothing in it costs no draw.

**How many bands a wall shows, measured** (`a_canyons_stone_is_the_rock_of_its_bands_colour`, 72
columns of each test canyon's walls): 90 blocks of wall wear 4.65 bands on the wide one and 5.06
on the narrow one. With one colour a layer that was three. The trial picture he chose from had
eight to 160 blocks, which is 4.5 to 90.

#### 12.21.10 Pinned by tests (each one seen red before it lands)

| Rule | Test |
|---|---|
| Outside a box the ground is the world's without canyons, to the bit | `outside_a_canyon_the_ground_is_unchanged` (both test worlds, many columns, along a box's edge) |
| Lifting never lowers; the lower bound is the maps' | `a_canyon_never_lowers_the_ground` |
| The water falls through the canyon | `every_lines_water_falls_through_the_canyon` (every line of the record, every level) |
| No water over its neighbour's ground | §12.20's `no_land_beside_a_river_is_lower_than_its_water`, on the lifted world |
| The trunk and every line from outside keep their level; lines from the plateau are lifted, by at most `g` a block | `lines_from_outside_keep_their_level_and_side_canyons_rise_upstream` (every point of every line drawn, both test canyons: the trunk's, and one from outside, where it or a point upstream lies where `P` is 0, at `u` 0 with the ground the land's own; on the lifted land under the lift, never above a point upstream, growing by `g` a block at most; 1,142 lifted, 456 part of the way; the trunk all along the stretch and its floor `F` across, as 1b pinned them) |
| `g` by the width | `side_slope_is_s_for_a_brook_and_a_rivers_from_sixteen` (both ends, half and a quarter of the way on the logarithm of the width, never rising with it) |
| Bound 1's least lift over a square | `the_least_lift_of_a_rectangle_is_its_lowest_column` (400 rectangles round both test canyons' fronts, against every column); `the_least_lift_finds_a_dip_inside_a_rectangle` (300 rectangles over a lattice of `P` with dips inside it, against every column; in over 30 the least lies inside, where no corner shows it) |
| A line runs into the line whose first point is its last, else the nearest point of another within 2 blocks, never round a loop | `a_line_joins_the_one_it_runs_into` (ten lines drawn by hand: ends shared, 1.9 and 2.1 blocks off, a tie to the lower line and then the lower point, a loop refused); on both test canyons by brute force in `no_line_could_be_lifted_more` |
| Across a join off the other line's floor, the least of bounds 3 and 4 holds | `a_line_rises_from_the_one_it_joins_by_the_least_bound` (lines by hand, 2 blocks off a trunk's floor: a river 16 wide held by bound 3 at 10/256 of a block, a brook by the trunk's wall at 1,152/256, which is more than half of what bound 3 allows, so a skip by the least wall that is too eager shows) |
| A tie with the lifted land or with another line's floor wears the land's cover | `a_tie_with_the_land_wears_the_lands_cover` (a wall at the height of the lifted land, and of another line's floor, in either order) |
| A river drawn in blocks lies on its floor: a piece's chord strays from its drawn line by less than the bank | `a_rivers_drawn_channel_lies_on_its_floor` (every drawn point of a kept line, and a half width round it, at the land's ground lifted by the line's `u`: of 24,010 columns beside a lifted line none higher, and 56 lower, where another line's floor meets it between the points bound 4 holds at, at most 1 in 50; and the chord within a block and a half of every drawn point, what `THIN` was chosen by) |
| Only a line of at least `A_SIDE` keeps its level; a smaller one is lifted with the land | `only_a_side_canyons_line_keeps_its_level` |
| A plain wall (1b): the floor is the land's own ground, the wall climbs `s` a block, the lifted land caps it | `a_plain_wall_rises_s_a_block` (two lines, the land at their level and under it; the formula worked out without winners) |
| A step between neighbours is the wall's, the land's or the lifted land's; the winners' own are rare and at most 8 blocks | `a_walls_steps_are_the_walls_slope` (and somewhere on the wall a step of `s`) |
| A piece beyond its reach cannot cut; within it the piece is listed | `no_piece_beyond_its_reach_could_cut` |
| The search's `u` is the highest that breaks no bound | `no_line_could_be_lifted_more` (every point of every line drawn, both test canyons: `u` is the least of its four bounds, each worked out again, bound 1 column by column, the joins by brute force; each bound holds some lifted point, 687, 1,089, 244 and 1,018 of them. Then the search again under a cap of a million blocks, which holds only a line that runs into none, so that bounds 2 to 4 hold 4,538, 1,701 and 1,977 points with wall B and 2,342, 1,130 and 1,978 with C; and every least wall a line is skipped by, against its wall. At least 500 points a kind: with C the wide canyon's record holds 810) |
| A wall is the stack at the column's tilt: the bands follow the folds | `a_walls_layer_edges_follow_the_tilt` (the foot of a hard layer's cliff along a kilometre of wall stands at one height above the column's tilt: one height on plain land, leaning across a range; with the rock on, that tilt is the rock's; where the climb ends in a hard layer the column stands on its top) |
| A wall's tilt is the rock's | `the_walls_tilt_is_the_rocks` (every column round the test canyons' walls: to the unit where no fault throws, within 32 units where one does) |
| A wall does not lean back above a ledge (the owner, 2026-12-22) | `a_wall_never_leans_back_above_a_ledge` (both kinds at their gentlest `s`, in 17 stacks: anywhere but on a ledge a block's run rises at least a block) |
| A hard layer's face is vertical | `a_cliff_climb_never_stands_inside_a_hard_layer` (the climb is on a hard layer's top or below it, never inside it, and the plain climb wherever that ends outside one); in the walls, `a_walls_layer_edges_follow_the_tilt` (1,591 and 1,121 columns on a ledge) |
| The climb's bounds hold and are reached | `the_least_rise_and_the_most_cost_bound_every_climb_and_are_reached` (the tables, and the least rise over a range of starts against a search of every start) |
| Bare on cliffs, grass on benches, no soil on a wall, no tree on rock | `a_cliff_is_bare_and_a_bench_is_green` (every column of six nodes of 64 x 64 up each test canyon's walls: the cover worked out from `R`'s slope at the column's height, against the record, level 0's blocks one at a time and a chunk at once, a pit's floor seen from above, a coarse node's cells at steps 2 and 4, the far terrain's tops, sides and tree share over quads of 8, where a tree may grow and where the trees stand; 23 of 24 injected defects caught, the 24th a sealed cell, which needs water no canyon column holds until §12.20); `a_wall_climbs_rs_slope_but_stands_flat_on_a_ledge` (the stack's slope at every boundary and 20,000 heights) |
| A column, a tile, a node and a far quad up to 16 agree | `a_column_a_tile_and_a_quad_agree_in_a_canyon` (the ground and the cover) |
| The record is a pure function: two caches, any order, any part first | `a_canyon_is_the_same_from_every_question`; part 3 by `a_canyons_walls_are_the_same_from_every_question` (asked directly, by a lone column, by a job's `prepare`) |
| The bounds hold, with and without part 1 | `the_bound_holds_over_a_canyon` |
| A job waits for its part; the tick makes none in a flight | `a_job_over_a_canyon_waits_for_its_record`, and the existing count of regions made by others |
| How many, which kind, where | `canyons_are_rare_and_large` (eight seeds: 1 to 2 per 64 x 64 km of land on average; both kinds; none near a coast or on a closed basin; some across a range, so nothing keeps ranges out) |
| Where one goes: inside its cell, down a large wet river, on land, over no basin; `P` is 1 on the stretch, a smoothstep across the front and 0 beyond | `everything_of_a_canyon_lies_inside_its_cell`, `a_stretch_runs_down_a_large_wet_river`, `the_conditions_hold_between_the_samples_too` (the land four times finer than the planner looks; every level-1 node under the lifted land), `p_is_one_on_the_stretch_and_nothing_beyond_the_front` |
| An obstacle: few ways down | `a_canyon_is_an_obstacle` (release; from the trunk's floor where the land is lifted in full, a walk with no step up of more than one block: the squares of 512 blocks in which it comes to the rim, at most 2 per 10 km of wall, chosen and PROVISIONAL. With PR 2 none in 68 km of the narrow canyon's wall and 54 of the wide one's; red at 18.9 with sloping hard faces at `s` 1.5 to 2; with C at `s` 3 to 4, none in either) |
| How wide a canyon is at a point: its floor either side and a wall at `s` to the highest the lifted land can stand; linear between points; a piece's widest | `a_points_width_is_its_canyon_rim_to_rim` (every point of both records, 9,675 and 7,745; the trunk at least 128 across at the full lift; a line a quad drops is shallower than the patch's skirt of four quads) |
| A far quad's winner is the lowest key among the lines wide enough | `a_wide_winner_is_the_lowest_key_of_the_lines_wide_enough` (lattice points round the walls and round the narrowest lines, against a look at every listed piece; a quad of 32 changes no winner, the wider ones 227, 1,076 and 6,389) |
| A far quad of map level 3 reads the walls where its canyon is half a quad across | `a_far_quad_reads_the_walls_where_its_canyon_is_half_a_quad_across` (`WorldGen::lod` at 32 to 256 against the rule with the wide-enough winners, column by column, ground and cover; against the rule with every line the same, or higher where a line fell away, lower at under 1 in 500); `a_far_patch_stands_on_a_canyons_floor` (`far::generate`: the quad over the trunk stands well under the lifted land); a job waits for part 3, `a_job_over_a_canyon_waits_for_its_record` |
| The far terrain at the switches | the definition test (§9.2) at 512 and 2,048 over a canyon: §12.7's allowance |
| Nothing see-through at any speed | the slow-machine flight of §9.13 along a canyon's wall |
| No noise per column | `a_canyon_asks_no_noise` (a tile over a canyon asks the noise as often as the same tile with the canyons off; a count, in CI) |
| At most five terms a column | `a_column_reads_at_most_five_winners` (a count, in CI) |
| The budget | `a_node_job_in_a_canyon_costs_at_most_a_quarter_more` (release, ignored in CI; a canyon on plain land and one across a range; its numbers in the PR and in 12.21.7). It is an integration test, `crates/world/tests/canyon_cost.rs`: the architecture check keeps the wall clock out of the simulation crate's own source |
| The record gives the rule over every line, but for the winners' rare steps | `the_record_is_the_rule_over_every_line` (every line of at least `A_SIDE` within a kilometre, each at the lift the search gave it, worked out with no record, no reach, no lists and no winners) |
| A square whose corners differ reads its middle's winner | `a_square_reads_its_middle_where_its_corners_differ` |
| A square whose corners settle the floor or the lifted land holds it at every column | `a_squares_class_holds_for_every_column` (winding lines of every steepness and floor, every third one lifted; every column of every such square; a lifted floor is never the floor's class) |
| A tie goes to the lower index, whatever order a list is in | `a_tie_goes_to_the_lower_index` |
| The colours are one table | `a_layer_is_cut_into_bands_of_the_palette` (the stack: every edge of a layer ends a band, no two alike touch, all colours, thick beside thin, seven to nine to 160 blocks); `every_rock_texture_averages_to_its_colour_of_the_table` (the textures, and so the far terrain's colours) |
| Where a canyon lifts the land, stone is the rock of its band's colour; elsewhere it is stone | `a_canyons_stone_is_the_rock_of_its_bands_colour` (6,069 and 6,111 blocks on the walls, from a job's patch and for the block alone, at the column's tilt: 1,957 blocks of the narrow canyon wear another colour than level rock would give); `a_chunk_over_a_wall_holds_the_rock` (level 0's chunk and a coarse one); `outside_a_canyon_rock_is_stone` (round the lifted land, and the same columns without canyons) |
| A far wall is cut at the bands' edges, each face in its band's colour | `a_wall_of_rock_is_cut_at_its_layers_edges` (the mesher: every block of a cliff under one face of its colour, as many faces as layers, the skirt on the lowest only, nothing lost, and the plain mesh where no stone shows); `a_far_patch_wears_the_rocks_colours` (`far::generate` over both canyons: 2,656 and 3,352 faces of rock, every block of each in the face's colour at its quad's tilt); `a_face_wears_the_mix_it_carries` (the colour in the face's words and in `far.wgsl`'s lines) |
| No patch has more faces than the renderer takes | `a_canyons_patches_have_room_for_their_faces` (every width of a far quad over the walls and floors of both test canyons: at most half the limit); `a_patch_of_towers_draws_its_walls_whole` (land that would go over it); `the_renderer_and_the_world_agree_on_the_patch_size` (one limit in both crates) |

#### 12.21.11 The pull requests, in order

Behind a switch (`Maps::with_canyons`), off in the game, until the last one:

1. **The record and the lift in the maps**, in two: (a) the cells, the candidates and `P`, with
   the map of 64 km for the owner; (b) part 3 for the trunk and the lines from outside
   (`u = 0`), the ground rule with a plain wall (`s` a block), the bounds, `prepare` and
   `ready`. Built as 12.21.4 says, with `A_SIDE` (12.21.2); a far quad wider than 16 reads
   the lift alone until 4.
2. **The walls in rock**, in two: (a) `W` through the stack at the column's tilt (folds and
   faults), a hard layer's face vertical, and `a_canyon_is_an_obstacle`; (b) bare rock and
   grass.
3. **The side canyons**, in two: (a) `u` on every line of the record by the search, its cover,
   and the obstacle test green with it; (b) the brooks, lines under `A_SIDE` that rise on the
   lifted land (`g = s`: chutes, no way down), and the water lifted with the lines, which comes
   with §12.20.
4. **The far terrain and the near blocks**, in three: (a) the lines' terms in the far quads of
   map level 3, 32 to 511 wide (12.21.5); (b) the colours as blocks, and in the far terrain's
   faces (12.21.9); (c) the canyons on
   in the game: `WORLDGEN_VERSION` up by one, and every golden that shows a canyon listed with
   what changed and why. Parts 1 and 2 of the record, the lines of map levels 1 and 2 for the
   quads of 512 and wider, come after (c): until then such a quad, from some 33 km, draws the
   lifted land without its cut.

§12.20 (the rivers in the blocks) is `G`. Until it is in `main`, the rule is added to the maps'
ground and pinned there, and the water's test comes with §12.20.

The order changed on 2026-12-22: 4 comes before 3b. The far terrain is what a player sees of a
canyon first, and 3b's water waits for §12.20 anyway.

#### 12.21.12 Open, and the owner's

- How many, how deep, how wide (the kinds above), from a map and pictures. The trial's gorge was
  70 across at 390 deep, steeper than `s` 4 allows (about 230 across at that depth). What his
  answer on obstacles asks of the numbers is my reading, not his: the wide kind's steeper walls
  and wider floor (12.21.3), a brook's chute (`g` = `s`, 12.21.2), and at most 2 ways down per
  10 km of wall (`a_canyon_is_an_obstacle`).
- In a range: the full lift (proposed: a deeper gorge, and the peaks within `half` stand `U`
  higher), or a lift that shrinks with the range weight (a shallower gorge there, and none where
  the range is full) (12.21.3).
- How cut up the plateau may be: every big line from outside is a side canyon as deep as the
  canyon itself, a way in at the river's level rather than a way down. The score prefers few;
  the pictures show how many. `A_SIDE` (30 km², 12.21.2) is that number now: 2 to 6 lines enter
  a test canyon.
- Where the water of a smaller line from outside goes at the front, whose bed is lifted with the
  land (12.21.2); proposed: it sinks at the foot of the front.
- When the land gets the rock layers (12.21.8); that it does is settled.
- How bare a wall is (12.21.2): with C the rule gives the narrow kind 91% bare rock and the
  wide kind 85%, the rest green ledges, where the trial showed him about 80%. The pictures of
  C have the cover on.

Settled on 2026-12-21, and so off this list: whether more ways down are wanted (no: few and
natural, nothing built for the player), whether a canyon may cross a range (yes), and whether
the land gets the rock layers (yes). Settled on 2026-12-22: the walls are C, cliffs and
ledges at `s` 3 to 4 in both kinds, a ledge on every hard layer, `T / (s * H)` blocks wide. He
asked for a combination of A and B, then approved C from the rim and the floor of the wide test
canyon, beside A and B (12.21.2).

#### 12.21.13 The floors

*In the game from `WORLDGEN_VERSION` 17 (`Maps::for_the_game`; `Maps::with_canyon_floors`
chooses another kind, for the tests and the pictures).* The rule
of 12.21.2 lifts the land and leaves the river where it was, so what lay between the walls was
the valley's own ground: the plain's grass from wall to wall, with the plain's trees. The owner
saw it in the pictures and asked for something else:

> *"denk zeker dat de binnenkant van de canyon eigenlijk een andere soort biome kan hebben, of
> een brede rivier die vaak de binnenkant vult"*

In English: the inside of a canyon can be a biome of its own, or a wide river that often fills
it. "Often" is his; how often, and what the biomes are, is ours, and PROVISIONAL.

**Three floors, one to a canyon** (`floor::draw`), from the seed, with the climate's wetness
weighing in:

- a **river** from wall to wall, still, up to 8 blocks deep in the wide kind and 5 in the
  narrow: sand along the walls' feet, a broad bar of it inside each bend, and a few long
  islands, green on top with a sandy edge. The chance of it goes from 1 in 10 in the driest
  land to 19 in 20 in the wettest, which makes about half of all canyons;
- a **green** floor: a river of its own of 20 to 30 blocks wide (9 to 16 in the narrow kind; as
  wide as the one that runs in where that is wider), sand at its edge, a lush strip with trees
  along it, and red sand from there to the walls;
- a **dry** one, in dry land only: red sand, and along the bed the river left thin tongues of
  gravel and here and there a patch of cracked mud. No water stands on it.

On all three, fallen rock slopes up against the walls' feet in fans, never into the river's
channel and never across the mouth of a side canyon. Sand, gravel, red sand, rubble and cracked
mud are blocks of their own (`cubara_voxel::rock::LOOSE`), as deep as soil over the canyon's rock.

**Another ground for the walls' rule to start from, and nothing more.** That rule takes a
column's ground without canyons, `g`. Between the walls the floor hands it its own instead, with
what it wears and how high its water stands (`Floor::under`); the walls, the plateau and the
lifted side canyons still start from `g` and are what they were
(`the_walls_and_the_land_are_as_they_were`). On the trunk's own floor the trunk's
floor always goes first, also where the line of a side canyon runs on over it.

**One record, four nodes a column.** The worker that makes a canyon's walls works the floor out
once, on a lattice of 8 blocks (4 in the narrow kind), only in the cells it reaches. A node
holds twelve bytes: how far up the canyon it lies, the bed, the fallen rock, how green it is, how
much of the floor is the canyon's own there, and how far that is from where the floor begins. A
column mixes the four nodes round it in whole numbers. It asks no noise and no line, so a tile, a
coarse cell, a far quad and a lone column have one answer (`it_is_the_same_from_every_question`,
`it_costs_one_read_a_column_and_no_noise`).

**Two lines.** Where the floor ends follows the river's own line, with its small bends: that is
where the wall's foot is. What lies on it follows the canyon's middle, the same line without the
small bends, so a bar of sand fills the inside of a whole bend and an island lies along the
stream. The islands are a list, a few to a canyon, not a noise with a threshold: a noise makes
many small ones and never says how many.

At the canyon's two ends the floor narrows down to the channel of the river that runs in and out.
Where that has two arms round an islet, the arm whose *bank* is the nearest says how far the
channel reaches (`on_the_trunk`), and not the one whose middle is: by that the floor's edge jumped
six blocks at the seam between an arm of twenty blocks and one of a single block, and with the
valley 75 blocks over the pool the ground came down three blocks a column there
(`the_rivers_bank_does_not_jump_between_two_arms`, `a_floor_comes_down_little_by_little`). The
river of a green floor and the bed of a dry one are laid by that width too, and had a notch in their
bank at such a seam. Where no brook of the land runs on over the sand still goes by the arm whose
middle is the nearest, or one that comes in beside a wide arm would end on the sand
(`a_brook_runs_out_into_its_river`).

**The water stands in pools,** each a block under the next one up. The rivers of 12.20 flow, and
a flowing surface as wide as a canyon would need a slope in every block; a pool is level, as a
lake is. Where one runs over into the next the bed rises to a block under the surface from wall
to wall, so whoever has no boat can wade across there and walk on up
(`every_lip_can_be_waded_and_walked_up`): wherever two pools touch, both are a block deep, in
every arm of the river and between two bends of it that touch (`it_hangs_nowhere`). Only at the
canyon's two ends, where the river still lies in the land's own bed, is it as deep as that. Where
the river falls faster than its pools can follow, the floor fades out and it keeps its own channel.

*What is one water has one count.* How far up the canyon a place lies says in which pool it is.
A river that runs into the trunk is counted with the trunk up to the last place where the two have
one floor. Only from there on has it pools of its own, and an arm round an island, which comes back
to the trunk at its head, has none at all: with a count of its own its pool stood three blocks over
the trunk's with nothing between them, in 19 of 50 narrow canyons. And since the ways along two
rivers are not as long, the count goes over from the one into the other between them: without that a
lip jumped up or down at the seam and ended in the midst of the water. No lip lies near the place
where a branch begins a count of its own: the branch knows nothing of it, so there it ended in the
same way.

*A pool is no source.* It stands, and it heals as still water does, but in the rule of running
water it has a class of its own that never makes a source (`Pool`, `WATER_FLOW.md` D4). As still
water it made one of an open cell over the lower pool at every ford: one block of the bed dug there,
and 9,333 blocks of water had come when it stopped. Now what is dug there fills, or some water runs
down to the pool below, and that is all (`what_is_dug_at_a_ford_stays_small`, on all six floors;
`the_river_in_a_canyon_is_at_rest`).

*At a lip* the higher pool ends over whatever is lower beside it. Under water that is the ford; dry
ground there is as high as the higher pool, on the floor and at a wall's foot (`Under::held`), or a
film of its water would run out over the sand.

*In steep land* the valley may stand many blocks over the pool. A floor goes down from it by two
blocks a column at the most (`COMES_DOWN`), in bare rock, however short the way in, counted from the
line where the ground is first lowered: 46 blocks in ten columns it was. (On a dry floor that is
where the land's river is left behind, `a_floor_comes_down_little_by_little`.) The ridge that stays
between two rivers' floors comes down in the same way on both its sides, and so does the ground
where a floor fades out along a river that falls faster than its pools (`Rise`,
`a_floor_fades_out_evenly`). A river that comes in so high runs down that slope, two blocks a step,
in as many columns as it takes and running all the way, as the land's own rivers do in steep land;
the pool begins where it is down (`where_two_rules_of_water_meet_nothing_hangs`, up to 150 blocks).
A fall with a curtain of falling water is for all rivers at once, when the generator can make one
(`WATER_FLOW.md` §10, G0 and L6).

**What runs into it.** On the floor the floor alone says what stands in a column, and the land's
river hands its water over at the edge (`floor::Water`). That word goes ahead of what the floor does
to the ground: in the outermost columns the land's river already has it and its banks are still the
land's, and only from the next column on is the ground cut. Where both began in one column, a bank
was lowered beside water that ran on by the land's rule, and the water hung over it. A side river
may come in some blocks over the pool: then its water goes down to it over the edge of the floor, in
each column as low as the floor may have made the bank beside it. The rule alone is held for every
pair of columns (`where_two_rules_of_water_meet_nothing_hangs`) and each canyon at every place where
waters meet (`no_water_hangs`, `no_column_is_dry_between_two_in_the_water`): no water stands over
the ground beside it.

So a side river that comes in from outside the lifted land runs on into the pool
(`a_side_river_runs_on_into_the_water`), and so does every brook of the land that crosses a green
floor, or the sand between the wall and a river that fills the canyon, in a channel with its water at
the pool's level (`a_brook_runs_out_into_its_river`). Of the valley's own river nothing is left where
such a river takes its place: a bar over its old bed lies whole. On a dry floor the land's river
stands still at the edge and ends against a bar a block over it, at both ends of the canyon and where
a side river comes in (`the_rivers_end_at_its_edge`). At a wall's foot and under fallen rock no water
of the land stands any more. A side canyon that begins on the lifted land brings none.

**At a lip** two waters stand a block apart. The lower one's surface comes up to the foot of the
higher one's side there (`voxel.rs`, `meet_higher_water`): lowered by two sixteenths as everywhere
else, it left that much of the ford's sand bare, from far off a row of single dots across the river.
The same goes for every step of a river of the land.

**Caves.** Behind the walls lie the caves the canyon had without a floor of its own: the level a
square's caves go by is the valley's and not the new bed's (`the_valleys_level_is_its_rivers`). No
cave opens in the sand or in an island of such a river (`no_cave_opens_in_an_island_or_a_beach`).
Under its bed lie eight blocks of rock over its whole width and then a dry cave, as under the sea
(`the_rock_round_the_river_is_whole`). Out of the wall at the river a passage comes as it does out
of any, but it does not lie open under the water a few blocks before it: the first four blocks of
the wall are closed up to the river's level, as a lake's bank is (§12.32), and from there a cave's
floor goes down a block a column at the most (`Water::sill`, `no_cave_lies_open_under_the_river`).
What is dry on a floor holds back the land's own still water in the same way, where a lake's or a
basin's bank comes to it. The land sinks onto no cave in a canyon (`no_sinkhole_lies_in_a_canyon`).

**Trees** stand on the land's grass, and closer together where the floor is lush; nothing grows on
the loose ground.

**Far away** the same record gives the ground, and the far terrain wears the same blocks' mean
colours, so a floor does not change colour where the voxels end
(`what_lies_loose_is_drawn_as_the_reference_says`). What a column wears has one number, near and far
(`SurfaceId`), and those of a floor come first: 0 the land's own ground, 1 to 5 what lies loose, 6 the
lush grass. After them come the lands' own (`BIOMES.md` §7.3), which only a world with biomes has. A
face carries the number in the five bits §12.27.2 gives it, and `far.wgsl` reads its colours, and how
close its trees stand, from one table (`FarGrounds`).

**The bounds** go down by the deepest bed (`FloorKind::deepest`) in canyons that have a floor of
their own and nowhere else (`the_bounds_hold`).

**The tests** (`canyon::tests_floor`) make each test canyon once with each floor, which takes four
seconds, and ask all of the above of it: the names in this section are those checks. The places of
the game's own land where a rule went wrong once are looked at every time (`PLACES`), and an ignored
test looks at every column of 82 canyons in four worlds, in some eleven minutes
(`no_water_hangs_in_the_canyons_of_four_worlds`). On the land of `WORLDGEN_VERSION` 19 it found 257
million columns of water and none that hangs, 3,467 fords, each a block deep on both sides, 40 stones
alone in a river, and nowhere a floor that comes down by more than 2.8 blocks a column. **That holds
for the land it was run on:** a rule that makes the land steeper, or a climate that gives a canyon
another floor, runs it again.

### 12.22 What the owner decided from 21 to 24 December 2026

His answers on the world, in his own words, with what follows for the land. Where an older
line of this document says otherwise, this section holds. Where he named another game or its
maker, the name is left out of the quote. What he left open is filled in by us in 12.22.9.
The sea, the water and the mountains are built in #569, the rock layers and
their ores in #570.

#### 12.22.1 Sea and water

- **Open sea covers 25 to 30% of the world** (*"zou zeggen zon 25-30 procent echt open zee"*).
  Built: 45%.
- **Within three minutes of sailing you always see land**, a coast or an island: *"binnen 3
  minuten varen, zie je altijd land. zo kan je wel het idee hebben van echt lost op zee zijn,
  maar ben je nooit echt lang op zoek naar iets zonder een mogelijk doel te hebben."* Large
  bare seas with nothing to do are what he wants to avoid.
- **An island may lie in any water, and never blocks a river** (*"in elk stuk water kan weer
  een eiland liggen, maar het kan geen rivier blokeren"*).
- **The sea winds into the land**: *"zou het wel mooi vinden als de zee een beetje het land in
  kronkelt, zoals bijvoorbeeld de middelandse zee en de noordzee. dat geeft juist variatie. dan
  heb je die grote meren enzo ook niet per se nodig denk ik."* So gulfs, arms and shallow seas
  deep inside the land, joined to the ocean. Inland seas stay as rare as they are, and giant
  lakes are not needed.
- **Inland water follows the humidity.** The dry end: *"af en toe een oase in de woestijn. of
  een rivier zoals de nijl door een anders droog landschap. het mag best wel 10 kms zijn zonder
  goed water soms."* The wet end: *"de max zon 30% water. anders wordt het wel te veel. met te
  veel water kan je ook niet de hoogte in."*
- **Waterfalls** matter: *"denk vooral ook aan watervallen."*

Two things already built do not fit this yet. Where a lake lies does not read the humidity
(§12.19). And the target of #353 that 95% of the land has water within 1,500 blocks is older
than *"10 kms zonder goed water"*: the target has to follow the humidity too.

#### 12.22.2 Climate

*"een soort koud/hydratatie population map [...] met randomheid. dan kunnen we dat combineren
met de hoogte en daar de biomes en echte temperatuur uit afleiden. bvb een gebied dat warm en
vochtig gegeneereerd wordt, maar wel hoog, wordt dan opeens koud en daardoor een andere biome.
dan heb je ook een wisselende ijshoogte denk ik."*

That is what §12.16 builds: a temperature and a humidity with their own randomness, the real
temperature from the height, the biome from the result, and a snow line that differs from
place to place. Which biomes there are comes later.

#### 12.22.3 Mountains and plains

- **Most of the land is hills and mountains**, and now and then a flat delta: *"een soort
  deltalandschap dat vlak is als nederland lijkt me wel mooi om er ook bij te hebben, maar denk
  het merendeel best flinke bergen of heuvels."*
- **The same heights, with fewer vertical walls, and with passes and slopes between them.** A
  player can always find a way up, or make one by taking away a few blocks: *"dat lijkt me het
  leukst voor speelbaarheid. dat je wel [...] een route omhoog kan vinden/maken door af en toe
  wat blokken weg te halen."* This is the answer to whether the rock may make as many cliffs as
  the prototype showed (§12.10, §12.15).
- **Young and old ranges**: *"de nieuwe mogen lekker stijl zijn en de oude veel gematigder.
  lekekr afwisseling."*
- **Canyons**: §12.21.

#### 12.22.4 Volcanoes

What people recognise as one: *"gewoon vooral een donkere berg met lava denk ik. het hoeft niet
opeens te onstaan."* It is part of the world from the start.

Liked, and not planned: an eruption, or a level of lava that changes, *"zodat je hem soms kan
gebruiken om diep de aarde in te reizen, maar soms ook niet."*

#### 12.22.5 Rock layers you can follow, with an ore in each

This replaces §12.2's *"following one layer gives one or two ores"*.

1. **The ground is built of rock layers, and each ore has a layer of its own.** *"dan zou ik
   graag een ore per laag zien, zodat je weet waar je moet gaan graven. Ores moeten ook diep in
   de grond liggen, dus die steenlagen kunnen horizontaal, verticaal en diagonaal door de grond
   slingeren."*
2. **The layers wind, in both directions; they swell, thin out and end.** *"Steenlagen hoeven
   niet consitent dik te zijn en mogen ook gewoon ophouden. [...] zowel horizontaal als
   verticaal kan het zo golven."* The picture he sent with it is a polished section through
   folded rock: wavy bands of black, white, orange, yellow and red, thick beside thin, some
   ending against others.
3. **No height bands.** *"ik wil niet dat ores echt wisselen per hoogte niveau. zou liever
   hebben dat de grote van de clusters wisselt. [...] ik hoef niet te hebben dat bepaalde
   steenlagen op bepaalde hoogtes niet voorkomen."* Any layer can lie at any height.
4. **What shows at the surface is little; following the layer gives more.** *"wat je dan op het
   oppervlakte ziet, kan je snel minen maar geeft ook niet zo veel. als je echt meer wilt, kan
   je die steenlaag volgen en kom je steeds grotere clusters tegen."* How fast they grow:
   *"denk niet al te snel."*
5. **Diamond has a layer like the others**: *"diamenten zitten wel in een laag. vulkanen komen
   niet vaak genoeg voor om diamanten alleen daar te plaatsen."*
6. **The rock's colour matches its ore**: *"zou zeggen dat de kleur matcht aan de ore."*
7. **Nothing is guaranteed.** *"je hebt steenlagen die random in de grond zitten. [...] je
   graaft gewoon en komt het tegen. prima als dat een half uur graven duurt voordat je iets
   specifieks hebt."* The game is under the ground, not walking about in search of the right
   country: *"het idee is dat de speler de grond in verdwijnt en daar de steenlagen kan volgen
   naar het specifieke erts."*
8. **No tool that points at ore.** He turned down a prospecting hammer.
9. **How rare each ore is comes later**: *"de zeldzaamheid komt later wel. even kijken wat
   werkt."*

#### 12.22.6 What each ore is for

| Ore | Its role |
|---|---|
| Coal | Fuel |
| Copper | The tools between stone and steel; automation, together with the power ore. Rails become copper and power ore |
| Iron | Steel, and the other things iron is used for. **No iron tools** |
| Steel (not an ore) | The tools after copper. An iron block, nine iron, melted in a special furnace: *"Daardoor is de stap naar staal tools groter, waardoor koperen tools echt een functie hebben."* The ratio leans to nine with iron easy to find, and is not final |
| The power ore | Automation, together with copper |
| Gold | Magic: potions and enchanting |
| Diamond | The best tools of this world; the gate to the nether and to enchanting |
| Emerald | A kind of currency, rare |
| Quartz | A building block, not an ore |

Not in the game: lapis and bronze. Later: the nether, and once, after the end, a further
dimension with a higher tier of tools of its own. So the list of tiers keeps room above
diamond, and neither the world code nor the save format may assume there is one world.

What is made of copper, of iron or of steel is decided recipe by recipe, starting from what
the classic voxel game has: *"Eigenlijk willen we de meeste van die features ook hebben."*

#### 12.22.7 Caves

Later (*"hier komen we later op terug"*), with a direction: *"een soort scheuren in het
landschap te genereren en de grotten enzo op basis daarvan te maken. [...] Je wilt namelijk wel
dat grotten ook door het gesteente heen gaan en juist door lagen gesteente heen werken."* So
caves grow from a network of cracks that cuts through the layers, and do not depend on the kind
of rock. Underground rivers are welcome (*"opzich ben ik niet tegen ondergrondse rivieren"*).

#### 12.22.8 Asked for on 23 December 2026

*"een light engine en goede fluid simulation voor het water zouden nice zijn. daar kan je denk
veel agent kracht voor gebruiken om dat lekker door te werken"*, and *"Je kan ook alvast
bedenken hoe structures zouden werken en in de wereld zouden zitten. hoe zouden dorpen
werken?"* The designs are written now, each in a document of its own.

**The light has two modes, and performance comes first**: *"kijk vooral wat goed werkt qua
performance ook. we hoeven niet ray tracing opnieuw uit te vinden. [...] de klassieke [...]
modus, met een lichtniveau per blok die relatief makkelijk te berekenen is. en de shaders/ray
tracing optie die meer performance kost, maar er wel uitziet als een moderne game. afhankelijk
van de gpu kan je dan een modus kiezen (of wellicht een halve modus ertussen)."* Classic is
built first (`docs/LIGHT.md`), then the one in between, then modern (`docs/LIGHT_MODERN.md`).
Filled in by us: that there is a mode in between, that the game picks a mode by the GPU and the
player can change it, and that the rules of the game are the same in every mode.

**Every choice about looks gets a second opinion** (*"Vraag bij elke design keuze qua looks ook
gemini wat ie mooier vind en waarom"*). `CLAUDE.md` says how.

#### 12.22.9 The gaps, filled in

*"heb genoeg dingen omschreven om helemaal uit te werken. alle gaten die nog open zijn lijken me
logisch te vullen"* (23 December). So nobody asks him about these: they are filled in here, by
us, from what he did decide. Each value stands in one place in the code, so that it is easy to
change. He sees it in the result, and his word replaces ours.

| What he left open | What we build |
|---|---|
| Which biomes there are | The two maps, the height and the real temperature of §12.22.2 come first. Then the nine climate biomes of #365 with six new blocks, grass as a block of its own per climate, and six tree species; oak and birch are bare in winter |
| How long a day and a season last | A day of 50 minutes, four days a season. A new world starts on a spring morning (#367) |
| How a sapling grows | All at once after two to three days of growing season, if there is room; if not, it tries again in the next one (#375) |
| The steel ratio | One steel from one iron block. He leans to it: *"ijzer makkelijk te krijgen is, maar dan wel de 9 ratio"* |
| Which recipes take copper, iron or steel | Gone through one by one in [`ORES_AND_TOOLS.md`](ORES_AND_TOOLS.md) §9. Copper: the first tools, and what touches water, ticks or carries a signal (bucket, rails). Iron: what is heavy, shuts or points. Steel: what cuts or stops a blow |
| How fast clusters grow along a layer | *"niet al te snel"*: fast at first and slower with the distance, no step a player would notice |
| A bottom to the world | None |
| What else changes with depth | Nothing but the size of the clusters |
| How wide a crack becomes in each rock layer | A number of its own per layer: how well it dissolves |
| How many caves | A middle amount, one constant |
| At what height caves have their levels | At the height of the river nearby, if the cost allows; else fixed heights above the sea |
| Where caves open to the air | In walls, and a few open sinkholes as a deliberate exception to the roof rule (#535) |
| Special caves (lava tubes, sea caves, ice caves) | Not yet |
| How deep caves go | A few hundred blocks under the lowest level |
| Volcanoes: how large and how many | A steep dark cone, as on earth. Rare, one constant |
| How the breath's bubbles look | As in #568 |
| How a canyon's wall wears the colours | In bands of 8 to 52 blocks, thick beside thin, about eight to 160 blocks of rock, every edge of a cliff or bench the edge of a band (`rock::bands`, 12.21.9). The other choice: one colour a rock layer, three to five bands on a wall |
| Where a canyon's wall is green | On the ledges only; a cliff is bare. His *"gras erdoorheen ook een beetje vaag"* (12.21.9) |
| Whether the later dimension's higher tier does something in this world | Tiers and worlds stay open lists in the code |
| What a salt flat (a dry closed basin) is made of | The land's own surface, flat at the pan's height, no water (`Basin::level` is `None`). A pale cover comes with the rock layers' surface (#365); until then it is the land's own, one place in the code (12.23) |
| How many lakes there are | The prototype's chance (`lakes::lake_chance`), until #569 makes inland water follow the humidity. PROVISIONAL only for that reason |

### 12.23 The water level of a closed basin (#353, part 3)

Behind the same switch as the lakes (`Maps::with_lakes`) in what it draws; the level itself is
data and is made with every maps. Nothing is in the blocks yet (that is §12.20's empty place, the
next pull request); the pins are not touched (`Region::to_bytes` hashes the four fields it
always did).

1. **The rule is the prototype's `blevel`**: the height at which a lake is just large enough to
   evaporate what flows in. `Basin::level` takes the deepened heights of the nodes of map level 1
   that drain into the basin, sorts them, and gives the `need`th lowest, never over `rim - 2`
   blocks, with `need = inflow / (evaporation x 4096)` (the area of a node of map level 1 in cells
   of 32 x 32). `need` under one node, no inflow or no node is a **dry basin**: `None`, a salt
   flat. What a salt flat is made of is #365's: nothing is drawn for it yet (PROVISIONAL: a
   dry basin is the maps' ground, bare). Integers all through (the quotient in `i128`, floored:
   the prototype's float quotient floored), so every platform agrees.
2. **The inputs.** Three fields came to `Basin` (not hashed): `bounds`, the box of the nodes of map
   level 0 that drain into it (found where the rim is, `level::compute_window`), `inflow`, the
   water that arrives at its starting node, and `evap_ppm`, what open water there loses per cell,
   in millionths, at the starting node's height (`water::evaporation_ppm`: the prototype's third
   value of `water` at that height, not at the sea's like `NodeWater::evap`). The last two are
   set in one place, from `water::SinkWater` (#569 may feed them from the climate there); maps
   made with no water give 0 and every basin is dry.
3. **One level from every region.** `Maps::basin_level(&Basin)` reads the box on map level 1
   (`Basin::level_1_box`: the level-0 box in level-1 nodes and one level-0 node more all round)
   and keeps the answer by the basin's id (a cache, never the decider: `basin_level_uncached` is
   the same value). The record is one record on every level and from two windows
   (`a_basin_is_the_same_record_from_two_windows`, `the_level_is_the_same_from_every_region_that_sees_the_basin`).
4. **What the data says** (`the_basins_measured`, the nine regions of map level 0 round the
   origin): seed 1000 316 basins, 42 dry, 274 with water, none under the sea; seed 2000 275, 43,
   232, 3 under the sea; seed 3000 307, 45, 262, 3 under the sea. So about one in seven basins is a
   salt flat and a basin lake can stand under the sea (down to its floor, up to 400 blocks): the far
   box's `lowest_water` (`SEA_LEVEL - 1`) has to take it in when the basins' water is drawn.
   A shallow basin can have its rim under its floor; its level is then under every node and
   nothing of it is wet.
5. **`lake_chance`** (`lakes.rs`) is now the one place that says how many lakes there are, with
   the prototype's chance unchanged and marked PROVISIONAL: the owner decided that inland
   water follows humidity (#569). The climb never reads the climate, so that is not a change of
   this function alone; #569 settles it.

#### 12.22.10 Asked for on 24 December 2026

After playing, and on pictures and clips of the game.

| His words | What follows |
|---|---|
| *"het landschap voelt wel een beetje te eentonig [...] je bent uren bezig en je ziet geen duidelijke piek. wellicht dat een duidelijke piek in de verte wel helpt ook. nu golft het alleen maar. [...] wellicht toch ook meer hoogte variatie soms, waar sommige heuvels veel steiler zijn opeens"* | A lone mountain to steer by, and country where the hills are suddenly much steeper (#357). *"de basis is goed"*: the land itself stays |
| *"denk zeker dat de binnenkant van de canyon eigenlijk een andere soort biome kan hebben, of een brede rivier die vaak de binnenkant vult"* | The floor of a giant canyon is a place of its own: often a wide river from wall to wall, else dry red ground or a green wood (12.21, #348) |
| No grass on the narrow ledges of a canyon's wall | A ledge under eight blocks is bare rock (#357) |
| *"denk dat een skybox ofzo ook nice kan zijn. en wolken. dan heb je iets om naar te kijken in de lucht"*, with the skies of a well-known maker of open worlds as the example | A sky worth looking at: clouds, a sun, a moon and stars, and light on the land that follows the hour and the side of the sky (`docs/LIGHT.md` §7, #366) |
| On running water: *"ik vind het witte iets te heftig, maar het idee is goed. nu lekker itereren totdat het geweldig is"*, and on a waterfall: *"vind [...] de onderkant wel erg nice [...] hoe het water daar ook iets verder stroomt"* | Less white, the foot of a fall stays as it is, and the look is worked on in rounds (#347) |
| *"iets van particles ofzo. dat zou het mooi maken. dan kan je losse druppels laten spatten"* | Loose drops where water falls, and at a fall's foot (#347) |
| *"ik zie blokken in elkaar morphen. het lijkt alsof ze dezelfde ruimte willen opnemen"*, and *"je ziet constant blokken en kleuren verschiuven door die detailniveaus"* | Two levels of detail change over without sharing a space, and without a shift of colour (#492) |

### 12.24 Lakes in the blocks (#353 part 2 and #354 decision 6; behind the switch)

The empty place §12.20 leaves in the column function, filled. Still behind
`Maps::with_lakes`: the game's maps have no lakes, so nothing in the game changes.

1. **One step after the rivers** (`Reach::lakes_step`, `river_ground.rs`; the prototype's
   `column` loop over `c.lakes`). `Rivers` carries the lakes of the same `Near` query as
   the lines (`Near::lakes`, so a lake is the record the maps made) and a column is worked
   out in the order plane, rivers, lakes:
   - **inside the outline** the ground is `hydro::lake_ground` (`0.12` a block from the shore
     under the water, at most 40, and half a block more) and the water stands at
     `lake_top` (decision 12 applies: a lake under a block over the sea is drawn at the sea);
     a **dry lake** is bare ground flat at its height, no water (its cover is the land's
     own: what a salt flat is made of is #365's, §12.22.9);
   - **outside**, where no river's water stands: the ground is lifted to the water and 0.3
     within 14 blocks of the shore, and held to `top + 0.4 + 1.2 sv d^2 / (d + 8)` (`sv` the
     steepness of the 32-block cell, `d` the distance from the shore), so the shore is a bank
     and not a wall; the cap never takes it under `top + 0.3`.
   - a plane under the sea is the sea floor: no lake is cut in it (the sea beats a lake, as in
     the prototype).
   A lake pulls the columns within `LAKE_REACH` radii and `LAKE_PAD` (60) blocks of its middle
   and no others (the prototype's `2.2 r + 60`), so the answer is the same whichever area
   asked for the lake. Lakes alone in reach (no line) make the same `Rivers`, with no segment
   work (`Grid::of` for no segment; the winners are not asked).
2. **Every level.** The single column (`lone_rivers`), the tile and a coarse cell read the
   same `Rivers`; `Rivers::wet_cell` gives a lake's cell like a river's (the cell's middle
   inside a lake that holds water: whole or absent, its water at the lake's top, its
   ground a block under it); `highest_water` takes in the lakes' tops, so `water_bound` holds
   them. Far quads wider than 16 are the next step.
3. **The bound** (`Maps::lakes_widen`, in `surface_bound` and `surface_bound_known`): the low
   side takes in the floor of every lake the bound level's regions list that reaches the
   area (`LAKE_FLOOR_MAX` under its top, 40.5 blocks), a dry lake its flat; the high side
   its water's top (the nodes inside a lake stand under its water: on the big lake of seed
   1000 the box's top was half a block under the water). For a bound level of 0 or 1 (areas
   over 16 km across) the regions list no lake of the finer levels, so the low side goes
   down by the deepest floor outright. A closed basin's own water, when it is drawn, must
   feed the box's `lowest_water` as well: measured basins lie under the sea (§12.23 item 4).
4. **Proof** (`lake_block_tests.rs`, `river_ground::tests`, seeds 1000 to 3000 on the game's
   land with the lakes on): water at the lake's top and the floor in every sampled column of
   the biggest lake of seed 1000 (and 20 blocks deep at most); a dry lake's columns bare and
   flat; the lone column, the tile and the coarse cell agree; no wall at the shore (the
   largest step of the ground between two columns beyond it is 2 blocks, 360 rays);
   the bound holds the floor and the water of squares of 63 to 4,095 blocks (the closest a
   column came to the low side: 112/256 block). The rule itself number by number
   (`a_lake_cuts_its_floor_lifts_its_bank_and_caps_the_land`).
   Seen red: no lakes step (3 tests of the 6), the bound not widened (the bound test); the
   bank's lift taken out survives the land tests, since on the maps' own land the plane
   stands at the water or over it at the shore, and is held by the unit test of the rule.

### 12.25 Lakes in the far terrain (the lakes' half of #355; behind the switch)

Without it a lake was bare ground at the water's height from the quads of 32 blocks up: the
maps' plane inside a lake stands at the water level, a far quad draws the plane, so there was
neither water nor a pit (`a_far_lake_is_water_at_its_top`, injected: 0 of 1,024 quads well inside the
biggest lake of seed 1000 were water at the quads of 32). Quads of 16 and under took the
tile and had lakes since §12.24.

1. **One query per patch, never per column.** `WorldGen::lod` (the generator of a far patch)
   asks `Hydro::lakes_area` once for the patch's area: the lakes of the map level that answers
   the quad width (`lod_level(q)`, the thin rule `q / 32`), no river line (a wide quad draws
   none until the rivers' half). `Rivers::over_lakes` keeps them in the generator's `rivers`
   (lakes alone: no climbs, winners or memo for an area wider than the tile's; the steepness
   of a column's 32-block cell is read only where a column needs it for a shore). `carved_at`
   reads them for a lod generator.
2. **The same column.** A column is the same from the single column, the tile and a far patch
   inside a lake (`a_far_patch_has_the_lake_in_its_columns`: quads 32 to 2,048, water at the lake's
   top and the floor to the bit); the far quad reads the column record, so a quad whose top is
   under the lake's top is drawn as water at the top (`standing`), as the sea is drawn.
3. **Seams.** At quad 16 (the tile) and every wider level the quads well inside the biggest lake of
   seed 1000 are water at its top: 1024 of 1024 at 32, 892 of 892 at 64, 223 of 223 at 128, 26 of
   26 at 256, 1 of 1 at 512 (`a_far_lake_is_water_at_its_top`), so two levels meet over a lake
   with water at one height. The voxels against the far terrain, the sea's join test over the largest
   lake of seed 1000 (`the_far_water_meets_the_voxels_water_along_the_join_at_a_lake`, quads of 16 there):
   water on both sides at 498 columns, ground on both at 494, shore within a quad at 8 of 1,000 (the sea:
   180, 796, 24); no column of the far side disagrees with the voxels by more than a quad.
4. **Cost** (`tests/lake_far_cost.rs`, release, a loaded machine, median of 7, ms): the
   generator of a patch over the lake, quads 32 to 512: 0.001 to 0.003 with the lakes against
   0.000 to 0.002 without (the query is a lookup of the lists the regions keep). A patch built over
   the biggest lake with the lakes on and with the lakes off (a different land beside it, since
   the lakes move the maps, so only the wider levels compare): quad 64 117.6 against 116.9, 128
   150.6 against 122.0, 256 152.4 against 129.6, 512 88.1 against 72.2; the same level far from
   any lake, lakes on: 156.9, 155.7, 159.4, 40.9. The cost is the lake's outline per sampled column
   inside its box: up to +23% on a patch that lies on a lake, none elsewhere.
5. **The box**: a far patch's box reads `surface_bound`, which takes in a lake's top (§12.24 item 3).

### 12.26 The water of closed basins in the blocks (#353 part 3; behind the switch)

The prototype's rule (`column`, `kind 4`): the basin level of the node that weighs most in the
column's fit is the column's `lev`; where the fitted ground is under it, the column is water at
`lev`. Built as the lakes' sibling, in the same step of the column function (after the rivers and
the lakes), so the single column, the tile and the far patch are one function.

1. **Data.** `Ground` keeps, per node, the basin it drains to (`basin_at`, 2 bytes a node, nothing
   for a region with no basin node) and the region's basins. `Hydro` lists, for the area of a query
   and the map level that answers it, the nodes of basins with water as `Pool {x, z, level,
   reach2}` (`Near::pools`, next to `Near::lakes`; `Maps::basin_level` is the level). A level under
   one block over the sea is dropped: decision 12 draws it at the sea, and the sea's rule
   draws a basin whose water would stand under the sea (§12.23 item 4: 3 basins of seeds 2000 and
   3000). So `lowest_water` of a far box (`SEA_LEVEL - 1`) holds.
2. **The step** (`Reach::pools_step`): the nearest node of ALL nodes within `2.7` spacings squared
   (the prototype's heaviest node of the fit; `Near::pools` lists the nodes with no water too,
   with level minus infinity, but only where a node of it holds water); if that node is a pool,
   the column holds no river water and its ground is under the node's level, the water is the
   level. So a column over the divide, whose nearest node drains elsewhere, holds none (the
   coordinator's review, point 1). The ground is the maps' deepened one: no floor is shaped and
   no bank lifted (the prototype draws none). `a_basins_water_never_stands_over_the_divide`
   looks, from the regions' own nodes: 0 of 21,000 wet columns (11 basins, far patches of 32,
   128 and 512) stand over a divide, **with the earlier rule too** (the nearest of the wet nodes
   only): the fault the review read in the code does not show on these samples, the rule is
   kept because it is the prototype's and costs nothing.
3. **The bound.** The top takes in `rim - 2 blocks` of every basin whose box of level-0 nodes
   (one node more all round) touches the area (`Maps::lakes_widen`). The cap, not the level: the
   level reads regions that a bound never makes, and the bound is one rule made or not
   (`surface_bound_known`). It is looser than needed over a half-full basin, tight over the
   full ones (nearly all: the measured basins stand at `rim - 2`). The low side needs nothing: no
   water is drawn under the ground. `highest_water` takes in the levels too (the water bound of a
   tile).
4. **Measured** (`the_basin_water_measured`; after review point 1 of #573, a level that is not
   over the lowest node is a salt flat): basins in the nine regions round the origin: 316 (seed
   1000, 183 dry, 133 wet, none under the sea), 275 (158 dry, 117 wet, 1 under the sea), 307
   (177 dry, 130 wet, 1 under the sea); almost every level stands at `rim - 2` (the rule
   itself; #569 changes it); the largest of seed 2000 stands at 392.9 blocks (before the recount) the largest of seed 2000 stands at 392.9
   blocks (rim 394.9), 837 of the 512-block grid's columns are water, about 220 square km.
   Proofs: `a_wet_basin_is_water_at_its_level_and_never_over_its_rim`, the tile and the far patch
   agree, `the_bound_holds_a_basins_water`, `the_pools_of_a_query_stand_over_the_sea_and_under_the_rim`.

### 12.28 A river line falls only outside its lakes (#353 and #354 decision 6; behind the switch)

Review of #575 and #577 (points 1 and 2): a river line fell inside its own lake (its heights are
spread over the cost of the climb along every segment), and the lake took its node's height, so
the nodes round a lake stood up to 2 blocks under its water: a side river stepped up into it
near the shore, and the lake stood behind a dam past the first 14 blocks of shore.

1. **The rule.** A stretch of a line whose middle lies inside a lake of the level costs nothing
   when the drop is spread (`river_line`, `LineEnv::lake_list`): inside the lake the line stands
   at the lake's level and the whole drop is outside. The climb's seeds read the parent's lakes
   (`Seeds::from_parent`, `parent.lakes`), the query reads the lakes that touch the node's box
   (`Hydro::gather_lakes`); the two are the same records (§12.18 item 2). Without lakes the list is
   empty and no bit moves.
2. **Measured** (`the_lakes_edges_measured`, ignored, 5 minutes; 1,052 wet lakes of map levels 0 to
   2 of seeds 1000, 2000, 3000): no line rises on its way into a lake by more than a quarter
   block (0 of 1,052); one lake has more than half of its sixteen rays dammed (50 of 16,832
   rays 40 blocks out of the shore stand 2 blocks under the water or more); a line leaves a lake
   up to 12 blocks over its water (3,067/256: a river that crosses a lobe of the outline at its
   own level; bounded in the test). Before: the review's estimate was three lakes in ten.
   Strict version over every 40th lake (about 26): `no_river_steps_up_into_a_lake_and_no_lake_stands_behind_a_dam`.
3. **Also** (from the same review): the lake's cap leaves a river's bank alone (within
   `NEAR_REACH` of its water) and asks the steepness only where the cap can bite
   (`LEAST_STEEPNESS`); a far quad wider than 16 draws inland water only where it covers half of
   its samples (`WorldGen::cell_top_and_water_sampled`).

### 12.29 The lakes' size, the outlet and overlapping lakes (#353, review of #575; in the game with world version 8)

1. **`LAKE_RADIUS` is 0.09 to 0.13 of a spacing** (least and greatest: `sp * (.0 + (.1 - .0) * hash)`). The
   prototype's own formula is `0.09 + 0.13 x hash`, which reads 0.09 to 0.22; the port first took the
   pair as the two ends and the comment said the other. Both were tried: at 0.09 to 0.22, over 1,051 wet
   lakes of map levels 0 to 2 (seeds 1000, 2000, 3000, counted by `the_lakes_edges_measured`), 136 lakes had
   a river line over their water within 60 blocks of the outline (worst 17 blocks), and two stood behind a
   dam on more than half of their 16 rays, one of them on all 16. The owner does not need giant lakes, so
   the 0.13 stays and #569 chooses the size (`docs/LAND.md` section 5.2 carries the note).
2. **A line leaves a lake held at the lake's level** until its own bed is at or under the water
   (`Hydro`, the run that starts at the shore). Over 1,052 wet lakes at 0.09 to 0.13 the worst rise of a line on
   the way out of a lake was 3,067/256 (12 blocks, a river over a lobe at its own level) without the rule and is
   0 with it. The count of lakes with any line within 60 blocks of the outline more than a block over their water
   (passing rivers included) is 67 without and 48 with the rule; those that remain are rivers that pass.
   `no_river_steps_up_into_a_lake_and_no_lake_stands_behind_a_dam` asserts the rise is 0.
3. **Dams**, at 0.09 to 0.13: 1 of 1,052 lakes of the three seeds has all 16 rays dammed (seed 1000, level 1,
   radius 188, water 35 blocks over the sea); on the game's seed 2 of 468 (both level 0, radius about 1,800). Not
   looked into one by one; #569 asks for a rule that no lake stands behind a dam on most of its rim.
4. **Where lakes overlap** one lake answers for a point: the one with the highest water, a tie the lower id
   (`hydro::lake_over`). The column (`lakes_step`), the coarse cell (`lake_cell`) and the end of a river's
   line (`covered`) used the last, the highest and the first found.
5. **A lake's floor is written once**, `hydro::lake_ground`; `lakes_step` calls it. A far quad over a
   lake counts inland water only where half of its samples hold it (section 12.25).

### 12.30 A line knows the lake its river runs into (#599; in the game with the lakes, world version 8)

Found by the second reading of #583. §12.19 item 3 raises the bed of a line to the lake's level where
the climb has it dip under that level before the shore. The raise reached only the line that ends on
the shore. The line upstream of it ends at its own, lower bed, so the bed stepped up at the joint
between the two: round the small lakes (up to 300 blocks in radius) on the lines a column reads (map
level 3), 45 of 866 lakes of five seeds by more than a block and 7 by more than three, the worst 9.4
blocks.

1. **The rule.** Every line knows the lake its river runs into: the first lake a line further down
   the same river enters. Where the line's own bed lies under that lake's level it stands at the
   level, as the line at the shore does, up to the point where its own bed is higher. No distance to
   a lake and no heading are in it. A rule by distance and heading was tried first (a line that heads
   for a lake and ends within four spacings of its outline) and made it worse, 14 joints and the worst
   52 blocks: a river in a valley beside a perched lake heads for the lake too, and was raised.
2. **How it is found** (`Hydro::lake_ahead`). The river tree says which node is next (`RiverNode::down`).
   The line from a node to the next is laid where `river_line` lays it (`river_line::line_place`: the
   place of a line reads no height and no land) and asked point by point for the lake that holds it
   (`hydro::lake_over`, from the lakes its box touches, with the canyons' guard). That is the lake
   `Hydro::remember` cuts that same line at, so the line upstream and the line at the shore name one
   lake.
3. **Carried on `Job`, not a pass over the lines after they are made: the choice, and why.** The
   coordinator left two ways open: walk the tree after the lines of a question are drawn, or carry the
   lake on the line's `Job`. A pass afterwards can only see the lines the question drew, which are
   those of the nodes near the area asked for and of the nodes the caller's scratch still remembers.
   The line at the shore may lie outside the area, so the same line would stand at the lake's level
   in a tile that holds the shore and at its own bed in the next tile, in a far quad, in the single
   column of the spawn, or in the same tile asked in another order: a seam, and the end of §12.17's
   "a piece is a function of (seed, map level, node, arm)". The walk on `Job` reads only the regions'
   river lists and the lakes' records, from the node itself, so it gives one answer to the column,
   the tile, the far quads, the spawn, every region and any order
   (`a_line_held_by_the_lake_ahead_is_the_same_from_any_place`: 80 lines asked alone, each equal to
   the line in the large answer). All lines of a node share their way down, so the walk is made once
   a node and every arm takes its answer.
4. **Where the walk ends.** The rule has no bound; the walk has two, and they are what a line may
   cost, not what it means.
   - `LAKE_DIP`, 16 blocks: the walk ends once the river has fallen that far below the line's lowest
     bed. A lake stands at most so far over the bed of the river that enters it (the deepest seen is
     9.4 blocks), so no lake further down stands over the line. This ends the walk after a few nodes
     wherever the land slopes.
   - `LAKE_WALK`, 32 nodes: on flat land the river does not fall and the walk would go on. Round a
     lake the rivers of the finer levels lie flat, a few blocks under the lake's level, and wind along
     the shore before they enter: with a walk of 8 nodes 11 of 557 small lakes still stepped by more
     than a block, with 16 nodes 4, with 32 and with 64 none.
   - What the bounds leave (`a_lake_past_the_walk_stands_under_a_block_over_a_lines_bed`, which walks
     four times as far and as deep): of 185,480 river nodes round lakes, 7,213 lie under a lake the
     walk finds; 278 more have their lake past the 32 nodes, the deepest 0.54 block under it. Those
     keep a step of under a block where the walk ends, on flat land, more than 32 nodes up the river.
   - The steps of the walk are remembered in the caller's own scratch (`Near`, as its lines are): a
     walk along a river reads each node once.
5. **What it reads beyond a question's area, and the canyons.** The walk reads the river lists of
   the regions down the river, up to 32 nodes on (half a region of its level), and asks the canyons'
   guard about the lakes it meets there.
   - `Maps::prepare` is not grown by it (tried: every job then makes the regions 37 nodes round its
     area, and a job that shows no ore had made the ore's land). Under the blocks the eye's list has
     made those regions long before; at a cold start a tile on flat land can make a neighbouring
     region where it is asked, and it is counted (`Maps::made_by_others`).
   - **A canyon is decided from lines that do not look for the lake ahead** (`Hydro::unguarded`,
     the query of part 1): a plan reads the rivers of map level 1 as the maps have them, no further
     than it did, and no canyon moves by this rule.
   - **A canyon's walls are made from the lines the columns read**, with the rule
     (`Maps::walls_hydro`), so the wall stands where the column's river is; the regions part 3 is
     made from are 32 nodes wider (`canyon::walls::regions`).
6. **Not in it: a line held down after it leaves a lake** (§12.29 item 2) was held only to its
   own end (repaired by #609, §12.31: the hold lasts across the joint). Where a river crosses a lobe of an outline well over the lake's water, the next line
   starts at its own bed again. Seen on map level 2 round lakes of map level 1 (up to 12 blocks);
   round the small lakes on map level 3 no joint steps by more than a block after this rule. It
   needs the lake a line comes from, which is a walk up a tree that branches, and is left for #569.
7. **Measured** (`no_river_rises_downstream_across_a_joint_near_a_lake`: wet lakes the guard leaves, up
   to 300 blocks in radius, lines of map level 3, joints within 400 blocks of the outline; a lake
   counts by its worst joint):

   | Seed | Lakes with a joint | Before: over 1 block | Before: over 3 | Before: worst | After: over 1/4 block | After: over 1 | After: over 3 | After: worst |
   |---|---|---|---|---|---|---|---|---|
   | 1000 | 175 | 10 | 2 | 6.13 | 0 | 0 | 0 | 0.00 |
   | 2000 | 224 | 18 | 2 | 9.42 | 0 | 0 | 0 | 0.07 |
   | 3000 | 158 | 5 | 0 | 2.71 | 2 | 0 | 0 | 0.75 |
   | 4000 | 213 | 5 | 0 | 2.43 | 1 | 0 | 0 | 0.31 |
   | 5000 | 96 | 7 | 3 | 6.43 | 0 | 0 | 0 | 0.00 |
   | all | 866 | 45 (5.2%) | 7 (0.8%) | 9.42 | 3 | 0 | 0 | 0.75 |

   Before the rule 150 of the 866 stepped by more than a quarter block.
8. **What it moves in the world.** The beds of river lines that run into a lake and lay under its
   level: they stand at the lake's level now, up to 9.4 blocks higher, so the river's channel and its
   water there are higher, and the bank with them. Nothing else of a line moves (no point, no width,
   no water), no lake moves, no canyon moves, and the maps (the regions' pins) do not change by a bit.
   It goes into the game with the lakes, as world version 8.

### 12.31 A line knows the lake that still holds its river (#609)

§12.29 item 2 holds a line that leaves a lake down at the lake's level until its own bed is at or
under the water. The hold was a variable of that one line (`Hydro::remember`), so it ended where the
line ended: the next line down the river started at its own bed, which on steep land beside a lake
is higher, and the bed stepped up at the joint (§12.30 item 6). Seen on this land at one small lake
of 1,101 of five seeds: seed 2000, the lake of level 1 at (113340, 76152), radius 222, 5.05 blocks.
(With the mountains of #357, world version 18, the rivers beside the lakes run elsewhere: without
the rule none of 1,494 lakes of eight seeds steps up by more than 0.73 block. The rule's test stands
on the land before them, `Maps::without_mountains`.)

1. **The rule.** A hold lasts until the river's own bed is at or under the lake's water, over as many
   lines as that takes. The line downstream of a held line starts at the level the held line ends
   at, and stays at it up to the point where its own bed is at or under it. Nothing is raised by it
   and no fall is made: the rule only moves beds down.
2. **The arms beside a held river.** All lines of a node end at one point. Where a lake still holds
   one of them there, every other arm of the node ends at that level too: it slopes down to it in a
   straight line from its own first point (or from the shore of the lake it left), wherever that is
   lower than its own bed. So no arm drops onto the held river at the joint and the line downstream
   starts at one height for all of them. Of two arms held by two lakes the lower level counts.
3. **How it is found** (`Hydro::hold_out`, the mirror of `Hydro::lake_ahead`). The river tree says
   which nodes run into a node (`Hydro::arms_of`, the rule `jobs_of` draws the arms by). The line of
   each arm is laid where `river_line` lays it (`river_line::line_place`) and asked point by point for
   the lake that holds it (`hydro::lake_over`): it touches no lake, it ends in one, or it leaves one
   (`hydro::Leave`). A node's lines are held at their end by the lake an arm leaves, or by the hold
   of the node an arm comes from if that arm touches no lake, and only where the bed at the lines'
   end (`RiverNode::h_mid`, the lowest of a line) is still over the level. A line's `Job` carries
   two levels: `held`, the hold of the node its arm comes from (where it starts), and `ends`, the
   hold of its own node (where all arms end).
4. **Carried on `Job`**, for the reason of §12.30 item 3: the walk reads the regions' river lists, the
   lakes' records and the lines' places, never a line a question drew, so a line stays a function of
   (seed, map level, node, arm) from every place, in any order, with a cold or a warm scratch
   (`a_line_held_from_above_is_the_same_from_any_place`). The walk's steps are remembered in the
   caller's own scratch (`Near`), as the steps down are.
5. **Where the walk ends.** The rule has no bound; the walk has one, which is what a line may cost.
   - `HOLD_WALK`, 8 lines (`hydro/mod.rs`; chosen, not derived): a line looks at most that many lines
     up for the lake it is held by. A node's `ends` looks one line further than its arms' `held`, so
     a line that starts held finds its own hold at its end.
   - What the bound leaves (`the_holds_past_the_walk_measured`, which walks four times as far): of
     205,957 river nodes round lakes of three seeds, on map levels 1 to 3, 40 are held at their end;
     the lake was left 1 line up at 26 of them, 2 lines at 8, 3 or 4 at 5, 5 to 8 at 1, and further
     up at none. The deepest hold lies 48.9 blocks under the line's own bed one line down, 3.7 blocks
     two lines down, 0.46 block three or four down, 0.21 block five to eight down. With a walk of 4
     lines the lake of #609 kept a step of 3.05 blocks where the walk ended (on map level 3, where a
     line is 32 blocks long); with 8 it keeps none. A hold from further up than the walk looks would
     leave a step up where the walk ends; none is seen.
   - **Most nodes are not walked** (`Hydro::no_lake_above`): where the lakes of the square the walk
     can reach are all in one region's list and none touches it, there is nothing to find. On map
     level 3, which chooses no lake of its own, the list of the region of map level 2 answers as
     well. A walk under way is given up the same way once what is left of it has no lake to find.
     It is a shortcut and not a rule: `a_hold_past_the_walk_is_counted` asserts that the nodes it
     skips, and every fourth of the others, have the answer of a query that walks everywhere
     (`Hydro::walking_everywhere`).
   - **What it costs.** Drawing the lines of a square of 128 nodes a side round the origin of two
     seeds, in questions of 8 nodes a side from one scratch, against the same lines without the
     walk (`Hydro::holding(0)`): map level 3, 951 and 1,410 lines, 3.5 to 4.3 ms and 4.9 to 6.1 ms
     (about a quarter more; of 256 nodes sampled there 157 are not walked); map
     level 2, 60 to 79 ms and 62 to 82 ms; map level 1, 399 to 455 ms and 300 to 352 ms. Measured
     once with a test that is not kept; `--bench worldgen` has not been run on it.
6. **What it reads beyond a question's area.** The river lists of the regions up to 9 nodes up the
   river and of the nodes beside those, and on map level 3 the lakes of the node's region of map
   level 2. A canyon is decided from lines without it (`Hydro::unguarded`, as §12.30 item 5): no
   canyon moves by this rule.
7. **Measured** (`no_river_rises_downstream_across_a_joint_near_a_lake`, the lakes and joints of
   §12.30 item 7, on the land of world version 9):

   | | Small lakes | With a joint within 400 blocks | Step over 1/4 block | Over 1 block | Over 3 blocks | Worst |
   |---|---|---|---|---|---|---|
   | Before, seeds 1000 to 5000 | 1,101 | 1,092 | 3 | 1 | 1 | 5.05 |
   | After | 1,101 | 1,092 | 0 | 0 | 0 | 0.06 |

   The test allowed one exception before and allows none now.
   `the_hold_of_a_lake_lasts_across_the_joint` pins the case by rule at the lake it was seen at.
8. **What it moves in the world.** The beds of river lines downstream of a lake whose outline the
   river leaves over land higher than the lake's water: they stay at the lake's level for a few
   lines more instead of stepping up, so the channel is cut deeper there (it was already cut that
   deep on the line at the shore), and the arms that join such a river slope down to it. No point,
   width or water of a line moves, no lake moves, no canyon moves, and the maps (the regions' pins)
   do not change by a bit.

### 12.32 Still water is held by a bank (#354 faults B and C; filled in by us; world version 13)

Still water stood beside lower or higher running water with nothing in between: a lake up to
14 blocks over a river along its shore and 52 over the river that leaves it at a cliff (fault
C), a basin's water 8 blocks over the river that had run into it (fault B). In the blocks that
is a wall of water.

1. **The rule, per column** (`river_ground.rs`, `Reach::lakes_step` and `Reach::pools_step`).
   - **A lake's column** within `STILL_BANK` (6 blocks) of a river's column whose water stands a
     block or more under or over the lake's level is **bank**: ground at the higher of the two
     waters and `BANK_LIFT`, no water. The lake is drawn in from that side.
   - **A basin's water takes the lower river in it**: a river's column under the basin's level
     is the basin's water (it kept a trench of lower water inside the basin). Within `STILL_BANK`
     of a river's column a block or more over the basin's level the column is bank, as a lake's is.
   - **Which river columns those are** is asked of the columns themselves (`Reach::off_level`): the
     water of every channel column within the 6 blocks, as the river's own rule has it, but for
     those inside a lake's outline, which are the lake's or its bank. The heights of the
     lines whose channel comes that near (`Raised::beside`) are a bound of it, so that a column
     beside a river at the lake's level, nearly all of them, does not look. (Taking the bound for
     the answer drew the lake in by the width of the channel and the bank together, 17 blocks at
     fault C, since a line's height reached as far along the river as beside it.)
2. **The river passes the bank** (`Mouth`). Where a line ends on a lake's shore, running in or out,
   its channel goes through the bank at the lake's level, as wide as the river is, and slopes
   away behind it. **A river that falls** there, more than 6 blocks within its first 6, passes
   through a notch three columns wide (`NOTCH`, chosen): at fault C a channel 21 wide at the
   lake's level over a drop of 52 would be the wall of water again. The round end of such a channel
   on the lake's side of the shore, a pool at the lake's level over the drop, is bank too. The
   fall itself is fault A and not built here.
3. **No dry ground beside a lake lies under its level.** Every column of a bank, and every dry
   column of the shore the lake lifts (`SHORE_LIFT_REACH`, 14 blocks), stands at the lake's level at
   least; a cave opened in it again, and the seal that keeps water from standing beside air left
   one block of ground between the lake and a dry pit (fault C, in the first form of the bank:
   180 columns, 2 to 40 blocks under the lake; a lake's shore could have one anywhere). Such a column knows the level it holds back
   (`Column::bank`), and no cave is carved in it from that level down 4 blocks (`RIVER_SEAL`): what
   lies above the level keeps its caves, whose floor is then the lake's level, and deeper ones
   keep a roof.
4. **How it differs from the rule that was asked for**, and why. The coordinator's rule lowers
   a lake to the river beside it where the land leaves no room for a bank, and takes away a lake
   that is then too small. This rule never lowers and never takes a lake away: a bank of 6
   blocks always has room, because it is taken out of the lake itself. A lake's level and its
   outline are the maps' (the climb and the river lines read them), so lowering one moves the
   lines that end on it and the land round it, and a lake that depends on its river lines while
   the lines depend on the lakes is no longer a function of the seed and the lake. The column
   already knows the river beside it; nothing of the maps moves, so the sea's share and the count
   of lakes cannot.
5. **`STILL_BANK` is 6**, chosen, not derived: the least that leaves no still water within four
   columns, straight or diagonal, of a river a block off its level (the counter looks that far).
   One place: `river_ground::STILL_BANK`.
6. **Near and far.** The single column and the tile read the same step, and a coarse cell of up to
   16 blocks whose middle column is bank is not the lake's. A far quad wider than 16 reads no
   river line (§12.25), so it draws the lake to its outline: the bank is 6 blocks, under half of
   the narrowest such quad.
7. **Not in it.** Where a river falls steeply into or out of still water the river itself steps
   by more than a block between two columns: that is the waterfall (`docs/WATER_FLOW.md`, `MOUNTAINS.md`
   §6; fault A), not built here, so the notch ends as a lip of water over the drop. And **a basin has
   no shore in the rule**: a cave can still open a dry pit under a basin's water behind one block of
   ground, as it could before (the counter prints how many).
8. **Measured** (`the_still_water_beside_rivers_measured`; a fault is still water and a river two
   blocks apart or more within four columns; the numbers are in the pull request). In the suite
   `no_still_water_stands_two_blocks_off_a_river_beside_it` asks two squares of 16 km for no
   fault, no pit beside a lake, and no wall across the mouth of a river;
   `the_basin_of_fault_b2_and_the_lake_of_fault_c_stand_behind_a_bank`,
   `no_dry_pit_lies_in_the_bank_of_fault_c` and
   `the_river_that_leaves_the_lake_of_fault_c_runs_on` ask the places by name;
   `no_lake_water_faces_air_below_its_top` and `no_basin_water_faces_air_below_its_top` are no
   longer ignored.

### 12.27 The designs of 23 December 2026, and what they share

#### 12.27.1 Where each design is

Each of these is the design to build from. Where one of them and an older section here differ, the newer document holds.

| Document | What it designs | Issues |
|---|---|---|
| [`LIGHT.md`](LIGHT.md) | Day and night, light a block, lamps: the classic mode | #366 to #368 |
| [`LIGHT_MODERN.md`](LIGHT_MODERN.md) | The two modes above it. Its measurement comes after the torch | |
| [`WATER_FLOW.md`](WATER_FLOW.md) | Rivers that visibly run, waterfalls, water a player lets loose, the bucket | #345 |
| [`LAND.md`](LAND.md) | Winding seas, islands, passes, deltas | #569 |
| [`MOUNTAINS.md`](MOUNTAINS.md) | Valleys with rock walls, lakes and a way up; where a river falls, anywhere (the record `Fall`) | #357 to #359 |
| [`BIOMES.md`](BIOMES.md) | The real temperature, ten biomes, their grounds and trees | #360 to #365 |
| [`SEASONS.md`](SEASONS.md) | Snow, ice, the year of the trees, saplings and growth | #370 to #375 |
| [`ROCK_LAYERS.md`](ROCK_LAYERS.md) | Winding layers with an ore in each | #570 |
| [`ORES_AND_TOOLS.md`](ORES_AND_TOOLS.md) | What each ore is for: the tools, the blast furnace, the suit, the recipes. Its steps 1, 2, 5 and 6 come before the ores go on | #570 |
| [`VOLCANOES.md`](VOLCANOES.md) | A dark cone whose lava rises and falls | #351 |
| [`CAVES.md`](CAVES.md) | A network of cracks, streams under the ground, halls | #535 |
| [`STRUCTURES.md`](STRUCTURES.md) | Villages, ruins, the roads between them, and what emerald is for. Built after the land and the biomes | |

**World versions**, one step each: the canyons 7, the lakes 8, the land with its climate and the start that has a winter 9, the biomes 10. Whoever comes after that takes the next number when
the pull request goes on, not when the work starts.

#### 12.27.2 The three words of a far face

Five of these designs wanted the same spare bits of `FarFace`. This table is the one place that hands them out. **Who needs a bit changes this table in the same pull request.**

| Word | Bits | |
|---|---|---|
| 0 | `i0:6 j0:6 i1:6 j1:6 dir:3 border:1 kind:4` | `border` on a top, which has none, is free |
| 1 | `top:14 rise:13 surface:5` | `surface`: 0 the land's own ground, 1 to 6 a canyon's floor (§12.21.13), from 7 on the lands' (`BIOMES.md` §7.3). The low 5 bits of `rise` on a top, which has none: `mean:5`, as in word 2 of a wall, so the rock's bits and the ground's stand in one face together |
| 2 | by what the face is, below | |

| Word 2 | 0 to 7 | 8 to 15 | 16 to 23 | 24 to 31 |
|---|---|---|---|---|
| A top of ground or rock | `mix[0]` | `mix[1]` | `open` | `trees` |
| A wall | `mix[0]` | `mix[1]` | `open` | `mean:5`, how much of the mean of all rock is in the colour (`ROCK_LAYERS.md` §3), `fall:3`, the streak of a narrow waterfall (`WATER_FLOW.md` §7.4) |
| Water, kind 1 | `fill16:4 foam:2` (`WATER_FLOW.md` §7.4), `ice:2` (`SEASONS.md`): 0 the sea, 1 a lake or a slow river, 2 never freezes | free | `open` | free |
| Lava, kind 13 | free | free | `open` | free |

- **`kind`**: 0 ground whose stone is plain, 1 water, 2 to 12 the eleven rocks, 13 lava, 14 basalt, 15 ash. **The sixteen are used up.** The next kind of ground is a `surface`, not a kind.
- **`kind` and `surface` are both read.** `kind` is the colour of the face's stone, `surface` the colour of its ground, and `mix` says how much of each shows. So `surface` needs no rock and no volcano of its own: 30 of the 32 are spoken for (`BIOMES.md` §10).
- `top` in 14 bits is -8,192 to 8,191. The land spans -6,500 to 4,096, and a volcano adds 1,500 at most. A step taller than 8,191 is two faces.

#### 12.27.3 What all of it may cost together

Every design has budgets of its own, each against the commit before its step. This section adds them up and says what the sum may be.

**The baseline is fixed: `main` at `aaef30cd`, world version 6**, the last commit before a step of these designs is on `main`.

**Every step reports two differences**, in its pull request and in its `BENCHMARKS.md` row: against the row before it, and against the baseline. The first is the step's own verdict, and it is
measured as `LIGHT.md` §11.3 has it: the commit just before and the step, in one session, in turns. The second is what the sums below are held against. Where it decides something, the
baseline's build is run in that same session and not read from an old row.

| What | Measured with | All steps together, against the baseline |
|---|---|---|
| Making a level-0 chunk | `--bench worldgen`: a chunk that holds the surface, and the chunk wholly in rock that `ROCK_LAYERS.md` §1.5 adds | no more |
| A level-0 job: ground, blocks, mesh | the job `canyon_cost.rs` times (§12.21.7) | 1.5 times |
| A level-2 node | `--bench worldgen` | 1.35 times |
| The cold start | `--bench walk` without `--world`, and `node_burst_report` | 1.25 times |
| The work of a frame, at p99, in flight | `--bench flight` and the gate's flights: their frame work | twice |
| The gate | as it stands in `ROADMAP.md` | met on every machine where it is met at the baseline |

**The step that goes over a sum finds the time**, in its own work or in an earlier step's, before it is on in the game. No sum moves for a step, and the gate is not a design's to move.

**The M3's numbers below are estimates until that machine has measured them.** It has not run the gate's eyes on the land of today (`BENCHMARKS.md` ¹³⁷ ¹³⁸), and most of what the designs
give for it is worked out from a laptop's numbers. The laptops that build a step measure it; the M3's row follows when the machine is free.

**What the designs ask for.** Their own budgets and estimates, labelled as each document labels them: [M] measured, [E] estimated, [C] computed, [B] a budget set before any number. A blank is
not said.

| | A chunk made | A level-0 job | A level-2 node | The cold start | A frame | Memory |
|---|---|---|---|---|---|---|
| The baseline, as the designs cite it | 50 µs with the surface, on the M3 [M]; 73 to 84 µs of iron noise in a chunk of rock, on a laptop [M] | 1.3 ms on plain land, 2.9 ms along a river, on the M3 [M] | 0.73 to 0.87 ms, on the M3 [M] | | spare at the M3's gate eyes on the old land: valley 0.18 ms, pass 0.23 ms, the peak none | |
| The canyons (§12.21, version 7) | | 1.25 times inside one [B]; 1.08 to 1.26 [M] | 0.96 to 1.04 times [M] | | | |
| `LAND.md` | a region of the maps costs what it did [M] | | | | | |
| `LIGHT.md` | 0 | +20% on the mean job [B]; 0.11 ms a flood [M] | +10% at most [B] | +10% [B] | 0.012 ms in three steps [B], and 0.015 to 0.021 ms for 8% more vertices at level 0 [C] | 8 MB |
| `SEASONS.md` | 0 | +1% [E] | | 50 ms of one worker | 0.02 ms and 3% more vertices [B] | 0.3 MB |
| `BIOMES.md` | +10 µs [E] | +25% in a wood [E] | +2%, and 30 µs in a wood [E] | 2.9 ms a far patch, on 17 to 220 [E] | 0.03 ms for the far land; in a forest 0.35 to 0.5 ms on 1.0 [E] | 0.3 MB |
| `ROCK_LAYERS.md` | 43 to 57 µs a chunk of rock, where the noise took 73 to 84 [M]; its target is no more than today | | +0.24 ms [E]; +0.08 at level 1, +0.8 at level 3 | | | 1.1 KB a chunk of rock |
| `CAVES.md` | 4 µs at the mean, where the noise took up to 27 [C]; its target is no slower | | less: a box test where the noise was sampled | | fewer cave walls [E] | a few hundred bytes a job |
| `WATER_FLOW.md` | 0 | | 0 | | +2.5% on water's pixels [M, a laptop]; the server's fluid tick under 0.5 ms at p99 while water moves [B]; 0.2 ms [M, a machine of GitHub's] | 12 MB more for the water's vertices; 12 KB a cached chunk, 12 MB at most |
| `VOLCANOES.md` | | the canyons' 1.25 times is its bound | | 0.45 to 0.69 ms for a cell's plan, once [M] | nothing at the gate's eyes; the lava's light 16 to 21 ms of a worker a second while it moves beside a player [C] | |

`LIGHT_MODERN.md` adds nothing in the classic mode. `STRUCTURES.md` is not in the table; its designer adds its row.

**Added up.** A share of a job multiplies with the shares before it.

| Sum | What the designs' own numbers come to | May be | |
|---|---|---|---|
| A chunk made | 50 + 10 µs from `BIOMES.md`: 1.2 times, until the noise caves leave in `CAVES.md`'s step 5 and give back up to 23 µs [C] | no more | **Over between those two steps**, if both estimates hold |
| A level-0 job | 1.20 x 1.01 = 1.21 on open land. In a wood x 1.25 = 1.52. In a canyon 1.52 without a wood and 1.89 with one | 1.5 | **Over in a wood by a hair, and well over in a canyon** |
| A level-2 node | 1.10 x 1.02 x 1.28 to 1.33 = 1.43 to 1.49, and 1.55 in a wood | 1.35 | **Over.** The rock's third is most of it |
| The cold start | 1.10 from the light. Nobody has counted the rock's dearer coarse nodes or the biomes' far patches as a start | 1.25 | **Not known** |
| A frame at p99 in flight | the mean at the M3's old flight eye, 0.106 ms (¹³¹), plus 0.012, 0.02 and 0.03: 1.6 times. No design estimates a p99 | twice | Inside for the mean; the p99 is not known |
| The gate | some 0.08 to 0.09 ms at an eye with far land in view: under half of the room at the valley and the pass | met where it is met | Fits at the valley and the pass [E]. The peak does not meet it at the baseline |

So, with everything on, **two sums are over by the designs' own estimates before anything is measured: the level-0 job where a wood or a canyon is, and the level-2 node.** The light and
the wood have to give on the first, the rock on the second.

**The first lever for each**, as the designs name them:

| Sum | First lever | Named in |
|---|---|---|
| A chunk made | the rock's whole-cell test, then rows as vectors, then corners kept between neighbouring chunks | `ROCK_LAYERS.md` §1.5. `BIOMES.md` names none for its 10 µs |
| A level-0 job | faces merge on light in steps of two levels; in a wood, fewer triangles a crown | `LIGHT.md` §10.1; `BIOMES.md` §8.3 |
| A level-2 node | the rock's corners kept per node, asked along the surface only | `ROCK_LAYERS.md` §3 |
| The cold start | over open water a level-0 chunk takes `15 - depth` by row and no solve; then the rock's corners per node | `LIGHT.md` §9.2; `ROCK_LAYERS.md` §3 |
| A frame at p99 in flight | while nothing changes, the voxels go through pipelines with the season compiled out; a wood's three boxes from 160 blocks | `SEASONS.md` §10; `BIOMES.md` §8.3 |

#### 12.27.4 The save's version, the random streams, the hole in the ice

Three things more than one design touches, each with one owner.

- **`FORMAT_VERSION`** (`crates/sim/src/save.rs`) was 6 when this was written. `WATER_FLOW.md` saves its queues, `SEASONS.md` its list, and `LIGHT.md`'s calendar the date. **Each takes the next free number on
  the day its pull request goes on**, as the world versions of §12.27.1 do, and no document names the number. A field that loads with a default from an older save needs none
  (§9.32's breath did not). An older save loads with the new state empty.
- **One file holds every salt of the generator's random streams**: `crates/world/src/worldgen/salts.rs`, each a named constant, and no stream takes its salt from anywhere else.
  Today they are spread out: numbers added to the seed where a hash is called (some forty places in `crates/world/src`), named `SALT_` constants in `climate.rs` and `canyon/mod.rs`,
  and constants mixed into the seed (`CAVE_SEED_MIX`, `ORE_SEED_MIX`, `CONTINENT_SEED_MIX`). The designs add more: the rock's, the cracks', the volcanoes', the villages'. Two streams
  that share a salt draw the same numbers, and nothing shows it but a pattern in the land.
  The first pull request of these designs that adds a stream makes the file and moves the constants that exist into it, bit for bit: every pin of the land stays as it is, and that is
  the proof. With it come `no_two_salts_are_equal` (two places that must draw the same stream name the same constant, which is one entry; a salt that takes a range, as the maps' level
  does, holds the whole range) and a rule in `scripts/check-architecture.sh`, with its fixture, against a number added to a seed anywhere else in the generator.
  **So far** (#570): the file and its test are there with the rock's thirteen salts. The older streams still have theirs where they are used; the file lists their ranges and the test keeps the
  rock's out of them. Moving them in, and the rule, are a pull request of their own: it touches every stream of the land and nothing of the rock.
- **`cubara:water_open`**, the hole a player hacks in the ice, is `SEASONS.md`'s block (its §7). What the flow rule makes of it is one line in `WATER_FLOW.md` §4.1: the code of
  the water it stands for. Nothing else knows the block by name: what asks "is this water" asks the block's class.

## §13 One rule per problem: the round after the review of 2026-12-29 (blocks 3.0d to 3.0g)

### 13.1 Where this comes from

On 2026-12-29 the owner asked for a critical look at the code and the goal behind it, the
engine first: what is good, what could be better, what is programmed in vague ways, and what
could be much simpler. Twelve reviewers read `main` at `9014f731`, one area each, and the
strongest findings were checked in the code. Nothing was compiled or run for it. Every defect
named below is therefore read from the code, and the block that fixes it confirms it with a
test seen to fail first. Line numbers are those of `9014f731`.

**What is good.** The arena and its culling, the mesher's core, the fixed-point simulation and
the seam between client and server, node selection, the visibility search, and the idea the
land is grown from.

**What is not.** The code grows by addition only: about 150,000 lines of Rust on 2026-12-15
and 300,907 on 2026-12-29 (production code from about 43,000 to 82,395). Three patterns:

- a repair on a repair where one rule should be;
- the same thing written two or three times;
- old things kept beside their successors.

The owner, 2026-12-30: *"ik had al het vermoeden dat de code base alleen aan het groeien was.
zeker het lod engine verhaal is vgm echt omslachtig geworden en kan denk logischer en
makkelijker"*. And of the plan in this section: *"ja zet het in het ontwerp zodat volgende
sessies en agents er automatisch mee aan de slag kunnen"*.

This is `ROADMAP.md`'s admission rule, what does it replace or remove, turned on what is
already there. Six of the issues still open from 3.0a and 3.0b (#465, #318, #478, #380, #423,
#392) are about the LOD engine's stack of mechanisms, and so far a fix added one to it: the
veil for #465, the cover pass for #423. Track 3.0f does them by replacing the stack. The other
two (#388, #394) are done on what that leaves.

Block 3.0 was closed out on 2026-12-15 with its imperfection accepted (the owner's decision of
2026-12-14). This round reopens it.

### 13.2 The rules every block of this round holds

1. **It removes more production lines than it adds, or its PR says why not**, with the lines
   per crate before and after.
2. **Behaviour is pinned before it is rewritten** (Rule 6). From 3.0d2 on, a golden image and
   a bench go through the game's own frame.
3. **A benchmark row with the delta** (Rule 7). The phase's exit gate does not move.
4. **A change a player sees comes with pictures from the ground and a second opinion**, and
   with the owner's word where it changes something he approved.
5. **This section holds over an earlier one from the block that implements it.** Where §13 and
   §9, §10, `docs/PROPOSAL_LOD_TRANSITIONS.md` or the phase 1 document disagree, that block's
   PR marks the replaced paragraphs there. Until then the earlier text describes the code.
6. **No track starts before the one before it is done**, or waits on the owner (rule 9). A
   change to the LOD path that is not a block of this round says in its PR which mechanism it
   adds to, and why it cannot wait for 3.0f4.
7. **A mechanism is removed by showing what goes red without it**, not by argument (3.0f0).
8. **The review read; it did not run.** A block first confirms what it is about to fix. A
   reading that turns out wrong is corrected in this section by that block's PR, and the block
   shrinks to what is true.
9. **Nobody waits on a block.** A block that waits for the owner's word on its pictures gets
   the `blocked` label while it waits, so that `./scripts/next-block.sh` offers the next one.

**How the blocks are numbered.** The number at the start of an issue's title is its place in
the order. A block whose number ends in `.0` has issues beside it (`.1`, `.2`): earlier issues
that it closes, kept as its acceptance tests.

**What stays as it is.** Node selection (`crates/world/src/node.rs`), the cave-visibility
search, the mesh pool, the arena and its culling, `FarPlan::step`, the far height field, and
the tests in the two streaming files, which say what "no hole" means.

### 13.3 Track 3.0d: the tools tell the truth

Every later block leans on the benches, the golden images and the checks, so these come first:
what is measured and what is tested must be what is played.

#### 3.0d1: the defects the review found ([#646](../../issues/646))

**Today.** Six defects, read from the code and not run:

- **A move input too small to normalise.** `sanitized()` (`crates/sim/src/input.rs:96`) clamps
  finite values to +-1, so `1e-30` passes. `wish.normalize()`
  (`crates/sim/src/physics.rs:316`) of a vector whose squared length underflows is not finite,
  and the cast to `i64` saturates. `move_axis` (`physics.rs:522`) then walks layer by layer
  with no bound. One packet can stall the server or throw the sender away. By the review's
  reading the spectator path (`crates/sim/src/player.rs:174`) has the same shape.
- **Pause, then E, then Esc.** `toggle_inventory` (`crates/app/src/game.rs:1717`) opens over
  the pause menu, `escape_action` (`crates/app/src/main.rs:346`) asks the pause menu first, and
  `toggle_pause` (`game.rs:2073`) refuses while the inventory is open. Esc does nothing until E
  is pressed again.
- **An unknown or misspelled command-line flag is ignored.**
- **`swap_lags` grows for the whole session** (`crates/app/src/streaming.rs:2682`, `3502`).
- **A far patch over `PATCH_MAX_FACES` is meshed again without its rock**, and says nothing
  (`crates/world/src/far.rs:1556`).
- **`SelectSlot` and `ClickSlot` write the same wire tag** (`crates/server/src/wire.rs:652`,
  `669`). Only tests build `SelectSlot`.

**Decisions.**

1. `normalize_or_zero()` and a bound on the sweep per tick. The hostile-input test gets values
   too small to normalise. The world hash must not move for a legitimate input; if it does, the
   PR says so.
2. One `enum Screen` with one key router, so that one screen at a time holds by construction.
3. An unknown flag is refused, with the list of flags. The argument table itself is not this
   block.
4. `swap_lags` is bounded here. It leaves the game's build in 3.0e2.
5. The patch that lost its rock is counted and shown in the bench line. Its fix is 3.0f6's.
6. `SelectSlot` goes.

**Done when.** Each of the six has a test that was seen to fail, listed in the PR's table.

#### 3.0d2.0: one frame function for the game, the benches and the golden images ([#647](../../issues/647))

**Today.** A frame is put together in three places in the app (the window at
`crates/app/src/main.rs:1194`, the flights at `crates/app/src/flight.rs:1834` and `2069`), and
the pass is driven in three (`render.rs` for the window, `headless.rs` for golden images,
`crates/app/src/bench.rs`). They have drifted. `set_props`, `set_floor` and `set_held` are
called only at `main.rs:1287`, so `--bench walk` does not pay for plants, floor items or the
hand. `set_moving_fog`, `prepare_veiled`, `flush_covers`, `flush_lifts` and `set_late_bands`
run only in the window's driver, so a golden image never passes through upload pacing, the
veil, the fades or the flushes. The six-call protocol between the two streamers (`update`,
`voxel_box`, `far.update`, `hand_over`, `set_far_shown`, `fog_reach`) is written out by each
caller, and its order is load-bearing.

**Target.** One function owns a frame. What is measured and what is tested is what is played.

**Decisions.**

1. One `frame()` in the app owns the protocol and what a frame is given. The window, the
   flight and walk benches and the studies call it.
2. `headless.rs` and `bench.rs` drive the pass through `Renderer::offscreen`. A test that
   needs everything uploaded asks for a drain; it does not get its own driver.
3. `scripts/check-single-render-path.sh` fails on a second caller, with its fixture.
4. Golden images that move are re-recorded in this PR, each explained.
5. Benchmark rows carry a note: from here the walk pays for plants, floor items and the hand.

**Done when.** Outside tests `SceneFrame` is built in one place, and the check that says so is
in CI. #388 (the stutters in the owner's window) is measured on this frame.

#### 3.0d3: the measuring tools measure what they say ([#648](../../issues/648))

**Today.** The GPU timer keeps 1024 slots while the bench measures 2000 frames
(`crates/app/src/bench.rs:768`, `1009`), so the GPU time is that of the first 1024. 134 of
3,094 tests are `#[ignore]`, and no workflow or script runs `--ignored`. `ARCHITECTURE.md`
says a source check bans unordered iteration; `scripts/check-architecture.sh` has none. Its
trigonometry rule matches only calls with empty parentheses. By the review's reading its
dependency rules miss the `[dependencies.wgpu]` form, and a sim or server crate that depends
on the renderer.

**Decisions.**

1. GPU time over every measured frame. Rows taken before get a note.
2. Every ignored test either runs (a named script listed in `CONTRIBUTING.md`, and a CI job
   where its cost allows) or is deleted. None stays ignored without a word.
3. The check gets the rules its document names, each with a fixture under
   `scripts/selftest/`. Where the code breaks a new rule today, the PR fixes it or records the
   reasoned exception.

**Done when.** The selftest proves each new rule, and the PR lists what became of each ignored
test.

#### 3.0d4: the size of each crate is recorded ([#649](../../issues/649))

**Today.** Nothing fails when the code only grows.

**Target.** Growth is seen, and argued in the PR that causes it.

**Decisions.**

1. `scripts/check-size.sh` counts the production lines of each crate (not tests, not comments)
   in under a second and compares them with a file recorded in the repo.
2. A PR that raises a crate's number changes the recorded number in the same PR, with one line
   of why and of what it removed. That is the roadmap's admission rule, part (c), made a check.
3. A PR that lowers a number may record the lower one. This round's blocks do.
4. A ratchet, not a cap: no number is a limit.
5. It runs in `architecture rules` with its fixture, and `CLAUDE.md` names it with the other
   three.

**Done when.** The fixture trips it, and the recorded file holds the numbers of the day.

### 13.4 Track 3.0e: delete, with no change in behaviour

Nothing in this track changes what the game does. The determinism fixtures, the world hash
and every golden image stay identical. Each deletion is its own commit, so it can be taken
back alone. A deletion that turns out to change behaviour is not this track's: it is left,
and the PR names it. The lines of each crate before and after go in the PR.

#### 3.0e1: what nothing calls goes ([#650](../../issues/650))

**Today.** Code stays after its last caller has left. By the review's reading, which the
block checks caller by caller:

- `crates/world/src/streaming.rs` is a second streaming policy that only tests call, among
  them the radius-64 smoke test.
- In the voxel crate: `build_mesh_lod`, `downsample` and `build_mesh_bounded_occluded_node`.
- In the world crate: `plan_node_updates`, `plan_node_updates_3d`, `mesh_node_faces` and
  `mesh_node_with`; and `merge_groups` with the far top-merge loops, which merge nothing at
  a level the game draws.
- `ChunkState::Unloaded` is a state nothing can enter. `advance_one_by_one` is public and
  only tests call it.

**Target.** What the game's build holds is what the game calls.

**Decisions.**

1. Every caller of an item is checked before the item goes. The list is read from the code,
   not proven.
2. `crates/world/src/streaming.rs` goes. Its radius-64 smoke test moves to the node path,
   the policy the game uses.
3. The listed functions of the voxel and the world crate go, with the tests and pinned
   hashes that exist only for them. If removing the far top-merge moves a golden image, it
   is not this track's.
4. `ChunkState::Unloaded` goes. `advance_one_by_one` becomes test-only.
5. Sharding (`crates/server/src/shard.rs`, `coordinator.rs`) stays, though only tests call
   it: it is block 2.16 of the roadmap, the check of Rule 8. `ARCHITECTURE.md` says so beside
   the rule, so that it is not taken for dead code again.
6. `residency()` in the app's streaming stays: block 3.0f3 uses it.

**Done when.** Every item above is gone, or the PR says why it stayed; the fixtures, the
hash and the golden images are identical; the lines per crate before and after are in the
PR.

#### 3.0e2: what exists only to measure or to slow down leaves the game's build ([#651](../../issues/651))

**Today.** Switches and probes made for one measurement stayed in the production path. By
the review's reading:

- The `Watertight` cargo features (`crates/world/Cargo.toml`,
  `crates/world/src/mesh.rs:718`) choose between four variants of one pass. Its own comment
  calls it a measurement switch, not a setting.
- `MeshPool::new(workers, slow)` and `ThreadBudget.slow` put a loop in every production
  worker that repeats a job, to imitate a slow machine.
- `NodeGeometry.scale` is always 1.0 (`mesh.rs:811`). `drawn_row_blocks()` always returns 1
  (`crates/world/src/node.rs:172`).
- `swap_pending`, `swap_lags` and `late_nodes.rs` are kept up for a line of a bench.
- Counters are bumped on every read (`crates/world/src/worldgen/map/maps.rs:795`,
  `crates/world/src/worldgen/mod.rs:2026`).
- In the renderer: `set_hold_bias`, `trees_tried`, `TintView::FromAbove`, the clear-colour
  branch that skips the sky (`crates/render/src/scene.rs:1771`), and the `Instant::now()`
  calls in the tree upload.

**Target.** Nothing in the game's build exists only to be measured or to be slowed down.

**Decisions.**

1. What a bench or a test still needs lives behind one cargo feature, `probes`, off in the
   game's build, or under `cfg(test)`. One feature, not one for each probe.
2. Of the `Watertight` variants the one the game builds stays, as plain code. The others
   go.
3. A value that never varies is not a parameter: `NodeGeometry.scale` and
   `drawn_row_blocks()` go.
4. `swap_lags`, bounded in 3.0d1, leaves the game's build here with `swap_pending` and
   `late_nodes.rs`.
5. The block checks each item first. One that turns out to change what the game does is
   left, and the PR names it.

**Done when.** The game's build holds none of the items above, or the PR says why one
stayed; a benchmark row is in the PR, and no change is expected.

#### 3.0e3: studies leave the suite ([#652](../../issues/652))

**Today.** `crates/app/src` holds study modules under `cfg(test)`, about 11,000 lines by the
review's count: `far_census.rs`, `far_census_horizon.rs`, `far_trees_census.rs`,
`transition_study.rs`, `fog_edge.rs` with both its tests ignored, and the rest. Each is
patched by hand whenever `Flight` gets a field.

**Target.** The suite holds tests. A study is run on purpose, or it is gone.

**Decisions.**

1. A module that asserts something and runs is a test, and is named as one.
2. A study is deleted, or moves to one `probes` crate outside the suite.
3. The PR's table says which, per file.
4. `Flight` gets a `Default`, so a new field no longer edits every caller.

**Done when.** No study is left under `cfg(test)` in `crates/app/src`, and the table is in
the PR.

#### 3.0e4: one world and one way to build a region ([#653](../../issues/653))

**Today.** `crates/world/src/worldgen/map/maps.rs` has 21 constructors, by the review's
count, and a ladder of private builders that ends in three booleans (lakes, canyons, layers).
The game uses one of them, `Maps::for_the_game` (`maps.rs:235`). `RegionBuilder`
(`map/region.rs:109`) builds a region a second way, beside `Maps::compute` (`maps.rs:578`).
Only tests, examples and `check.rs` use it, so the halo tests run a path the game does not
take.

**Target.** One world that must stay identical, and one way to build a region of it.

**Decisions.**

1. One `MapsConfig`, with a constant for the game, in place of the constructors and the
   ladder.
2. Tests are pinned again on the game's world or on the frozen test land. A variant that no
   test of a living rule needs goes, with its twin constants.
3. `RegionBuilder` goes. Tests, examples and `check.rs` build through `Maps::compute`, with
   the margin as a parameter.
4. If the two rain-shadow sources (`ground_of_nodes`, `ground_lod`) turn out to differ, that
   is a finding, and the PR says so.
5. No byte of the game's world changes: the regions' `fingerprint` and the determinism
   fixtures hold, and `WORLDGEN_VERSION` stays.
6. Rock layers (#570) are untouched: a block in progress, switched off until it is done.

**Done when.** The game and the halo tests build a region through the same function; the
fingerprints and the fixtures are identical; the PR lists each variant that went and each
test that was pinned again.

#### 3.0e5: a comment says what is ([#654](../../issues/654))

**Today.** There are about 42 comment lines to every 100 lines of production code and, by the
review's count, about 1,200 references to issues in them. Several documents describe what is
gone:

- "Called by nothing in the game yet", above the maps the game runs on
  (`crates/world/src/worldgen/map/mod.rs:42`).
- A noise height field (`crates/world/src/worldgen/mod.rs:3`).
- "A study prototype" (`crates/world/src/morph.rs:3`).
- "does not yet drive the live renderer" (`crates/world/src/node.rs:13`).
- "Deliberately a no-op", above a call that does something
  (`crates/app/src/game.rs:1559`).

By the review's reading four doc comments sit on the wrong item
(`crates/render/src/render.rs:2359`, `3159`; `crates/render/src/scene.rs:519`, `791`).

**Target.** A comment can be trusted, because it says what the code does now.

**Decisions.**

1. A comment states the rule and its reason. How the rule was found (bench times, pixel
   coordinates, run counts) belongs to the PR and the issue.
2. This block fixes the documents the review listed. Every later block cleans the files it
   touches. It is not a rewrite of all comments.
3. `scripts/check-stale-docs.sh`, with a fixture, trips on the phrases that went stale ("not
   yet called", "nothing calls this yet", "called by nothing", "does not yet drive") in
   production code.

**Done when.** The listed documents say what is; the check runs in `architecture rules`, and
`scripts/check-architecture-selftest.sh` shows that its fixture trips it.

### 13.5 Track 3.0f: the LOD engine, one rule per problem

The LOD engine has three kinds of trouble: a seam between two levels that meet, a pop when a
level changes, and pieces that arrive late. Today each has a stack of mechanisms, and several of
them repair another. The target is one rule for each.

| Problem | Today | Target | Block |
|---|---|---|---|
| A change of level must not pop | the cross-fade, and beside it the old slide and morphs | the cross-fade alone | 3.0f1 |
| What is resident and what is drawn | about eleven containers in the app, eight tables in the renderer, three hidden states | one table a side and one swap rule | 3.0f3 |
| Voxels hand over to the far terrain | a box-shaped hole and six kinds of exception | a mask on the level-3 grid | 3.0f4 |
| Two levels meet without a crack | five layers, one repairing another | one closing rule | 3.0f5 |
| Every level shows the same ground | the world read three times | one column record, read at a level | 3.0f6 |

The blocks are done in order, 3.0f0 to 3.0f8.

#### 3.0f0: measure what each mechanism still does ([#655](../../issues/655))

**Today.** The review counted about twelve mechanisms for transitions in the renderer:
dissolve, slide, distance morph with squash, lifted depth, late cover, the unseen hold, the
veil, the stand-in, the hole join and skirts, the water cover rule, tree fade and tint, and the
crack seal. It counted about eight more that keep the surface closed in the world crate.
Several were added to repair another. Since the cross-fade became the game's, nobody has
measured which are still needed.

**Decisions.**

1. No production change. Where a switch does not exist, the mechanism is switched off on a
   branch that is not merged.
2. The benches that exist are the measure: `--bench flight` with its hole and flicker frames,
   `--bench reload` with its outside-in frames, and the ten times slowed machine (after 3.0e2
   behind the `probes` feature). Each mechanism is switched off in turn, and what goes red is
   recorded.
3. The seam test walks all three axes. Today `crates/world/src/mesh.rs:2411` walks two.
4. The table goes into this section as §13.5.1: the mechanism, what it costs in lines and in
   CPU a frame, and what breaks without it, with the commands that made it. It decides 3.0f5
   and the cover pass.
5. A mechanism nothing needs is deleted by the block that owns it, not here.

**Done when.** The table is in this document, with the commands that made it.

#### 3.0f1.0: the cross-fade is the only transition ([#656](../../issues/656))

**Today.** The game cross-fades a swap: the dither of `crates/render/src/dissolve.rs`, the
game's since 2026-12-24. The system before it is kept behind `--transition morph` and is wired
through every layer: the 250 ms slide, the distance morph with its squash, the colour morph
read from the parent's mesh, lifted depth, latent risers, the parent cache and, by the
review's reading, 12 morph bits in a vertex. Every later feature is built twice
(`crates/render/src/late.rs:169`, `crates/render/src/scene.rs:1619` against `1745`) and tested
twice (`swap_slide.rs`, `swap_dissolve.rs`, `morph_parity.rs`). `crates/render/src/fade.rs:217`
still starts on the old one, though the type's default is the cross-fade.

**Decisions.**

1. The cross-fade stays and is the only transition. The owner agreed to it with the plan on
   2026-12-30.
2. R6's requirement stands: never a one-frame pop (#380). Its slide does not.
3. These go: `--transition`, `Slide`, `lift`, `MAX_LIFT`, `HOLD_BIAS`, the `drawn` half of
   `LateBands`, most of `morph.wgsl`, `swap_slide.rs` and `morph_parity.rs`. In the mesher:
   `key_morph`, the latent risers and the morph bits. `crates/world/src/morph.rs` goes with
   the parent cache (489 lines and 2,041 of tests, the review's count), and
   `crates/voxel/src/parent.rs` goes if nothing else reads it.
4. Whether a mesh still carries the distance and colour morph under the cross-fade is read
   first. If it does, pictures from the ground with and without them, and the second opinion,
   come before they go. If they must stay, the block says what needs them and removes the rest.
5. Golden images of the old transition are deleted, not re-recorded.
6. The closeout of 2026-12-15 measured the slow machine at x10 with no flicker frame under the
   morph and 4 under the cross-fade (#484). The game has drawn by the cross-fade since
   2026-12-24, so nothing a player sees changes here. 3.0f0 takes the number again, and 3.0f4
   answers it.
7. A benchmark row.

**Done when.** `--transition` and the old system are gone, a swap is built and tested once,
and no swap is a one-frame pop (#380).

#### 3.0f2: one way into the mesher ([#657](../../issues/657))

**Today.** By the review's counts, `greedy_mesh_morph` (`crates/voxel/src/voxel.rs:846`) is
384 lines with ten parameters, `push_quad` takes 16 and `push_skirt` takes 17, and there are 22
entry points in the voxel crate and 15 in the world crate. They differ in which optional input
is present, and several are called by tests only.

**Decisions.**

1. One input: the lattice, its neighbours (occluded, may be solid, outside solid, beside; open
   air by default) and options. It lives in a `NodeBuild` context with one `build` and one
   `faces`.
2. `voxel.rs` splits by job: the chunk and its storage API, the sweep and merge, the shade
   rules, and water. The simulation's block container no longer shares a file with the LOD
   code.
3. No output changes. The mesh hashes and the golden images prove it.

**Done when.** Every caller meshes through the one context, and the mesh hashes and the golden
images are identical.

#### 3.0f3.0: one node table a side and one swap rule ([#658](../../issues/658))

**Today.** In the app, by the review's count, a node's state lives in about eleven containers
that must agree: `resident`, `held`, `blocked`, `beyond`, `veiled`, `given`, `visible`,
`selection`, `links`, `swap_pending` and the mesh pool's `in_flight`. Leaving `resident` is
mirrored by hand in `take_answer`, `give_back`, `take_over` and `let_go`. The enum that was to
replace them, `residency()`, is called by nothing (`crates/app/src/streaming.rs:3318`).
`NodeStreaming` had 41 fields on 2026-12-29. In the renderer eight per-node tables are cleaned
up in six hand-written sequences (the review's count), and "resident but not drawn" exists
three times: `Veil`, water's `veiled` set and the unseen hold.

**Target.** The rule the roadmap gave 3.0a, that a coarse node leaves only when all of its
replacements are resident (an atomic swap per group), is the only swap rule, and it is a
property of one table.

**Decisions.**

1. App: one map from a node to an entry with one `State` (queued, hidden, drawn, retiring and
   why).
2. Renderer: one per-node record, one `evict(id)`, and one "resident, not drawn" bit that
   blocks, trees and water read.
3. A node and the nodes that tile its space swap in one renderer call. A test holds it: no
   frame in which a region is drawn by neither or by both.
4. `enum Leaving` takes the place of the float codes (`UNSEEN: f32 = -1.0`,
   `crates/render/src/uploads.rs:68`).
5. Flight tests that pin exact frames are pinned again, each change explained.
6. Saves and determinism hashes are untouched: this is client code.

**Done when.** `--bench flight` shows zero sky-where-terrain-belongs frames (3.0a's measure,
#318), and `NodeStreaming` has fewer fields than the 41 it had.

#### 3.0f4.0: the hand-over between voxels and far terrain is a mask on the level-3 grid ([#659](../../issues/659))

**Today.** The far terrain has a box-shaped hole where the voxels draw. Around it stand: the
hole that shrinks at once and grows when drawn (`next_far_hole`), the strip stand-in with its
own slots, trees and prefetch ring, the opening frontier after a jump (five functions), the veil
and its exception `cut_quads`, hand-over and give-back. Each approximates one case of one rule.

**Target.** One rule says who draws a cell, and the cases above follow from it.

**Decisions.**

1. The hole is a mask on the level-3 grid. A cell is the voxels' once its nodes are drawn
   (3.0f3's state) and the far terrain's otherwise. Nothing else decides who draws a cell.
2. In both directions whoever draws a cell keeps drawing it until the other is drawn there.
   That is 3.0f3's swap rule, with a far patch as the replacement.
3. #465 (a jump back) and #478 (the slow-machine strip) should then hold by construction. That
   is this design's claim, not a measurement: their own measures are this block's acceptance.
4. Goes: what the mask makes unnecessary of the strip, the stand-in, the frontier,
   cut-to-nodes, the veil, `cut_quads`, hand-over and give-back. What must stay is named with
   what it still does.
5. The far shader's hole test changes, so golden images and the gate are measured again.
6. #385 (3.3a: the far hole is a footprint, not a cube) asks for the same mask. This block
   says whether it is then done; the issue keeps its place until then.

**Done when.** #465's measure holds (`--bench reload` at 2, 5 and 20 km: no outside-in frame,
the time to settled no worse, and no frame that shows the far terrain through the voxels), and
so does #478's (the slow-machine low flight at x10 and x25: no FLICKER frame under the far
strip, held by a test that fails without the fix); golden images and the gate are measured
again and the gate holds; the PR names what went and what stayed, with what each thing that
stayed still does.

#### 3.0f5: one rule closes the seam between two levels ([#660](../../issues/660))

**Today.** A coarse top is a mean of the columns under it, so levels do not nest ("It does not
nest as the max did", `crates/world/src/worldgen/mod.rs:3491`). By the review's reading the
crack that follows is closed by five layers: conservative border faces and skirts
(`border_samples`, `crates/world/src/mesh.rs:1534`), a prediction of the neighbour
(`certainly_solid_at_v`, `GroundCache`, three `CellRing`s), the shader's crack seal, the
watertight pass that repairs what the seal opens (`crates/voxel/src/watertight.rs`), and the
cover pass for a node that arrives late.

**Target.** One rule closes a seam, and what it makes unnecessary is gone.

**Decisions.**

1. One closing rule, chosen from 3.0f0's table. There are two candidates: skirts alone, dropped
   by the largest error of the level; or a border that takes the finer level's values, so
   levels nest at the border. The block records the choice and its measurements in this
   section.
2. What the chosen rule makes unnecessary goes.
3. The cover pass (#484: a late coarse node stands on its envelope) is what a player on a slow
   machine sees. It goes only if 3.0f0 shows that nothing needs it, and then with pictures and
   the owner's word. Its slow-machine case stays the open point that the closeout of 2026-12-15
   recorded.
4. "What does a coarse node draw here" has one answer. The border asks the generator's own
   function, not a prediction of it.

**Done when.** The choice and its measurements stand in this section; the flights show no hole
frame with the one rule; the benchmark row is in the PR.

#### 3.0f6.0: one reading of the world for every level ([#661](../../issues/661))

**Today.** The world is read three times: level 0 through `ChunkCells`, coarse nodes through
`NodeGround`, `coarse_block` and their helpers (about 1,900 of the 4,456 production lines of
`crates/world/src/worldgen/mod.rs`, the review's count), and the far terrain through
`PatchHeights` with its ten kinds of data (`crates/world/src/far.rs:415`). They are tied
together by `quad_top` and by tests, so a feature of the world is written two or three times.
Near and far take different branches inside the generator (`match self.lod`,
`crates/world/src/worldgen/wears.rs:366`). `WorldGen` is one type in many modes: fifteen
fields, nine of them optional (`crates/world/src/worldgen/mod.rs:1365`), and by the review's
reading what `surface_height` means depends on which are set.

**Target.** A feature of the land is written once, and every level shows it.

**Decisions.**

1. One column record, read at a level. Coarse nodes and far patches derive from it. None keeps
   its own model of rivers, woods or water.
2. `WorldGen` splits in three: what the world is (seed, maps, rock, surfaces, wood: what a
   `World` holds and equality compares), one job's view of an area (tile, rivers, canyon patch,
   memo, caves), and the far patch's ground. The block names them; `Land` and `Area` are taken.
   The coarse code leaves the generator's spine.
3. The far height field stays. Coarser voxels in its place would lose a cheap horizon.
4. Level 0 does not change by a block: the determinism fixtures hold and `WORLDGEN_VERSION`
   stays. A coarse level or a far patch that changes is shown in pictures.
5. §9 (#423) is this block's history. Its rules that still hold are restated here by the block,
   and the rest are marked replaced.

**Done when.** #423's play-test case matches on every level; #632 (a tree drawn once for every
node of its column) is answered or given its own place; one existing feature of the land is
shown to touch one place.

#### 3.0f7.0: what falls out in the renderer ([#662](../../issues/662))

**Today.** The game's swap shader is made by find-and-replace on another shader's text at
start-up (`crates/render/src/haze.rs:109`, `DISSOLVE_EDITS`). The vertex layout and other
constants are written twice, in Rust and in WGSL, and held together by tests that look for
literal shader text (`crates/render/src/render.rs:6737`). The fog term is written out in every
shader that needs it: nine, by the review's count. The LOD tree is known in two ways in the
render crate (`dissolve.rs:116` against `water.rs:59`, the review's reading). Some per-frame
work does not depend on change: the far
`prepare` walks all 4,096 slots twice and sorts for a still camera, and near trees rewrite
their instance list on a turn (#392; the review's reading, not measured).

**Decisions.**

1. Real `mesh_vertex` and `mesh_colour` functions with thin entry points, in place of the text
   edits.
2. A constant prelude generated from the Rust constants, in place of the text assertions.
3. One `fog()`.
4. The LOD tree is known in one place.
5. `prepare` works on change.
6. The golden images check the pixels. Shader text changes once.

**Done when.** The golden images hold, or each one that moved is explained; no test looks for
literal shader text; the benchmark row is in the PR.

#### 3.0f8: no resolution is special ([#394](../../issues/394))

**Today.** #394's goal stands. PR #468, last updated on 2026-12-16, conflicts with `main` and
edits what 3.0f1 to 3.0f5 remove or replace (rings, far terrain and its trees, the crack seal).

**Decisions.**

1. The PR is not rebased first. This block is done on the simplified engine, with the PR as its
   reference for what to carry over, and it closes the PR.
2. Fog range and viewport as frame data instead of pipeline constants
   (`crates/render/src/shaders/mesh.wgsl:23-41`) are looked at here and measured on the M3,
   because the constants were chosen for speed there.

**Done when.** #394's goal is met on the simplified engine; PR #468 is closed; the M3
measurement of decision 2 is recorded, with what was decided from it.

### 13.6 Track 3.0g: the world generator's doubles

This track comes after 3.0f. 3.0g2 and 3.0g3 change what the owner approved, so each of them
brings pictures first.

#### 3.0g1: the halo holds on many seeds ([#663](../../issues/663))

**Today.** That two regions meet without a seam rests on a measured margin
(`crates/world/src/worldgen/map/mod.rs:108`: the needed margins are those "from which the
prototype saw no difference between two windows", and the used ones leave room), checked on
three seeds (`crates/world/src/worldgen/map/tests.rs:12`). Nothing notices a miss at run time.

**Target.** A miss is noticed by a test on the game's own path, before a player meets a seam.

**Decisions.**

1. After 3.0e4 the two-window tests run the game's path. They run over many seeds, in the slow
   tier if they cost too much for every push.
2. A tripwire: per region, count the drainage paths and catchments that touch the window's
   outer ring. A count above zero fails the test.
3. Whether to bound the climb, so that the halo holds by definition, is decided from those
   counts and not before: it changes the world and needs a version.

**Done when.** The two-window tests and the tripwire run on the game's path over many seeds,
and the PR gives the counts they found.

#### 3.0g2: one rule for the height of water ([#664](../../issues/664))

**Today.** Where a river meets a lake its height is stitched per query by clamps and bounded
walks (`crates/world/src/worldgen/hydro/mod.rs:74`: `LAKE_WALK = 32`, `HOLD_WALK = 8`), which
by their own documents leave steps. A second layer repairs per column (`off_level` over a 13
by 13 disc, the review's reading). River, lake, basin and swamp pool override each other by
call order (the review's reading).

**Target.** One function answers "the water at this column", and the steps are gone.

**Decisions.**

1. River heights are settled once in the map layer, where the drainage is known, and a column
   reads them: one function answers "the water at this column".
2. It changes water the owner approved: pictures from the ground of the same places before and
   after, the second opinion, and his word before it merges. `WORLDGEN_VERSION` moves.
3. The property tests on generated blocks (`no_river_water_faces_air_below_its_top`,
   `river_water_never_rises_downstream`) stay and pass unchanged.

**Done when.** A column's water comes from one function, the property tests pass unchanged, and
the owner has seen the pictures and given his word.

#### 3.0g3: the canyon's river is the land's river ([#665](../../issues/665))

**Today.** The canyon floor is a second water model (about 2,600 of the canyon's 6,450
production lines, the review's count). It is reconciled with the land's by `enum Water`
(`crates/world/src/worldgen/canyon/floor.rs:285`) and, by the review's count, 22 repairs.

**Target.** One water model: the land's.

**Decisions.**

1. A canyon's river is the land's river made wider. The floor keeps no water model of its own.
2. As 3.0g2: pictures from the ground, the second opinion, and the owner's word before it
   merges.
3. It comes after 3.0g2.

**Done when.** The floor's own water model is gone, with the repairs that only it needed, and
the owner has seen the pictures and given his word.

#### 3.0g4: maps.rs by job ([#666](../../issues/666))

**Today.** `crates/world/src/worldgen/map/maps.rs` is 2,556 lines and a hub: the cache, the
scheduling, the views and the canyon scheduling (lines 1171 to 1550) in one file, with
`lattice.rs` reaching back up into it.

**Target.** Each job of the maps has its own module, and no byte of the world changes.

**Decisions.**

1. A pure move: cache and scheduling; view and tile; bounds; the canyon part to `canyon/` as
   functions over `&Maps`.
2. No byte changes.
3. Unique salts are the follow-up of #570, not this block.

**Done when.** The move is in, and the region fingerprints and the determinism fixtures are as
they were.

#### 3.0g5: a block query works its column out once ([#572](../../issues/572))

**Today.** #572 measured a player's tick beside a river: every cell that is asked works its
column out again. The review adds a cause inside one query: `is_solid` asks for the column and
`solid_on` asks again, using the first answer only in a debug assertion
(`crates/world/src/worldgen/mod.rs:3935`, `4097`), and `is_solid_with_trees` can ask a third
time (the review's reading).

**Target.** #572's goal: a player's tick costs the same beside and in a river as on dry land.

**Decisions.**

1. #572's own design decisions hold: measure first, keep the last columns across ticks, an
   accelerator and never a result.
2. First, inside one query, the column is worked out once and passed in. That needs no table.
3. No result changes.

**Done when.** #572's own done-when holds, and its rows are in `BENCHMARKS.md`.

### 13.7 Not scheduled

What the review found that is no block of this round. It is taken up when it is in the way.

- Render passes as objects: `encode_scene` is 628 lines.
- One argument table for the 55 flags.
- Assets found without `CARGO_MANIFEST_DIR`, before any release.
- One `Server::tick(inputs)`, a complete world hash, furnaces and dormancy for every player.
- A save that writes what changed (`crates/world/src/region.rs:272`: every chunk ever edited
  is generated again on each save).
- Names in the generator that say what they are (`wears`, `eyes`, `places`, `Lies`, `Among`).

Fluid, light, sky and clouds were not reviewed.

### 13.8 Choices filled in, and when the round is done

Filled in by us on 2026-12-30. The owner's word replaces each.

- The round sorts before the open world blocks, by the block number in its issue titles.
- The cross-fade is the only transition: from his yes to the plan that named it.
- A block that changes what he approved brings pictures first: 3.0f1 if the morphs show under
  the cross-fade, 3.0f5's cover pass, 3.0g2, 3.0g3.
- Earlier issues are moved under the block that does them, as its acceptance test: #388 under
  3.0d2; #380 under 3.0f1; #318 under 3.0f3; #465 and #478 under 3.0f4; #423 and #632 under
  3.0f6; #392 under 3.0f7. Two are a block themselves: #394 is 3.0f8 and #572 is 3.0g5.
- PR #468 is redone on the simplified engine in 3.0f8. It is not rebased first.
- A block that waits for his word is labelled `blocked` while it waits, and the next one goes
  on.
- Rock layers (#570) are untouched.

**The round is done when** the flights of #318 and the jump back of #465 show no hole frame
through the game's own frame; the benchmark row at distance 64 is no worse than the first row
taken through that frame (3.0d2) and the phase's gate holds; there is one swap, one node table
a side, one hand-over, one seam rule and one frame function, each with a check or a test that
fails on a second; and the render, world and app crates hold fewer production lines than on
2026-12-29.
