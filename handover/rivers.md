# Hand-over: lane `rivers` (#353, the water of the rivers as data)

Branch `feat/353-river-water` (from `feat/519-rock` 6ad30f6), pushed. Commits: `793cb5a` (step 1, normal) and `285383c` (WIP: a draft test file, not compiled).
Worktree was `.claude/worktrees/rock`. Read `lead/scratch/briefs-1216/rivers.md` + `common.md` first.

## How far
- Step 1 of the brief (port `water` for plain land, compare with the prototype): DONE and proven (below). The lead has NOT yet been messaged about it (do that: SendMessage to "main").
- Step 2 (property tests): only one test written (`the_water_is_the_prototypes_on_the_prototypes_climate`, passes, 11 s debug for 23 regions). Draft of `every_river_runs_down` is in `crates/world/src/worldgen/map/tests_water_part2.draft` (append to `tests_water.rs`, rename, compile). Not written: `every_river_ends_in_the_sea_or_a_basin`, `a_dried_up_river_does_not_start_again`, `a_finer_level_never_undercuts_its_parent` (definition used by the prototype: a SEED node with a lower non-seed neighbour; see worldmap.rs ~line 750 `und`; engine has no diagonal info per node, use orthogonal + receiver/upstream links and say so), `rain_makes_rivers` (knob `RegionBuilder::with_wet_shift(per_mille)` exists), two-window test with water (compare `Region.water.nodes` of margin and margin+8), Nile test (pure fn `water::downstream`), `lattice_against_exact`.
- The existing `worldgen::map` tests were NOT seen to pass after my change (the run was killed when this hand-over was asked). Region bytes are untouched by construction (no field of `to_bytes` changed); run `cargo-serial test -p cubara-world --lib worldgen::map` first.
- Steps 3-7 not started (query `Hydro::near`/`near_lod`, `water_is_never_far`, picture, §12.17 + PR, lakes/basins PR).

## How the water is made and stored
- `map/water.rs`: constants `QSTART=75`, `QEND=40`, `KAPPA=2` (PROVISIONAL, owner's), `runoff`, `downstream` (pure loss formula), climate lattice (`corners`, `Corners::mix`, `LATTICE_NODES=[8,16,16,16]`), `ground_of_nodes` (level-0 ground as `View::ground_lod` gives it, from a node grid), `ground0_area`, `prototype_climate` (prototype's `clim`, for the comparison only), `make_water` (the prototype's accumulation over the climb order, reversed).
- `map/node.rs`: `NodeWater {q, state}`, `wet_state::{NEVER,WET,DRY}`, `NodeGrid.water` (dense, working data of windows/patches), `Upstream.main_wet`.
- `map/river_line.rs`: `LinePoint.q/.w`, `LineWater` (the prototype's `curve` water rule), `river_line(.., water: Option<LineWater>, ..)`, `LineEnv.water: Option<&WaterEnv>`.
- `map/seeds.rs`: `Seeds.q/.wet/.head` (the parent's water per seeded cell; reset wherever key is reset).
- `map/level.rs`: calls `make_water` at the end when `env.water` is set.
- `map/rivers.rs`: `RiverNode` (~56 bytes: position, line shape, heights, water, state) and `RiverList` (sparse, wet or dry-bed nodes plus "guests": the main upstream node of a river that starts, state NEVER). `Region.water: Arc<RiverList>`; `Made.water`; kept on all four levels (level 3 keeps nothing else of its rivers). Byte count not yet taken (brief expects ~500 nodes/region on level 3).
- `map/region.rs`: `cut_region` builds the list; `assemble_patch` rebuilds dense water for parent patches; `RegionBuilder` makes water by default (`without_water`, `with_prototype_climate`, `with_exact_climate`, `with_lattice_nodes`, `with_wet_shift`) and takes the level-0 ground from a level-0 patch.
- `map/maps.rs`: `Maps::compute` passes a `WaterEnv` whose `ground0` is `view(0, ..).ground_lod`. Open issue: on levels >= 1 this can make level-0 regions that are not parents (cost only at start-up; no cycle possible). `climate.rs`: `SHADOW_STEP(S)` made `pub(crate)`.
- Not yet: the query (needs `river_line` split so the env is not needed for levels >= 2 without rock; levels 0/1 and rock need the steepness for the height spread; my plan: build a `LineEnv` from `Maps` inside the query), `rock` + water pins (not run).

## Comparison with the prototype (step 1)
Prototype `docs/worldgen/worldmap.rs` got a `dumpw` command; built with `rustc -O` to `lead/scratch/rivers/wm` (rebuild below). With the prototype's own climate (`ClimateKind::Prototype`) and `ENGINE=ranges FIXES=1`: 32 regions (3 seeds x 3 places x 4 levels), every node: state differs 0, wet q equal everywhere, dried-up counts equal. Totals over those regions (land nodes / wet / dried): level 0 14730/14169/66, level 1 29324/29245/0, level 2 36372/14782/0, level 3 36864/2309/15, prototype = engine in all. So nothing differs when the climate is the same; with the game's climate (#361) numbers differ (wet level 3: 1932 vs 2309) only because the climate is another field.

## What the climate lattice does (engine, game climate, lattice vs per-node `at_point`, 3 seeds, 3 places per level)
step in nodes: share of land nodes whose state differs, median / p90 relative error of q:
- L0: 1: 1.4% .05/.33; 2: 2.4% .11/.69; 4: 3.0% .23/1.5; 8: 3.4% .36/3.3; 16: 3.4% .47/4.7
- L1: 1: 1.0% .01/.17; 2: 2.8% .02/.34; 4: 4.9% .06/.71; 8: 8.1% .14/1.5; 16: 13.5% .26/5.3
- L2: 1: .3% .005; 2: .3% .012; 4: 1.3% .022/.48; 16: 2.7% .12/1.2
- L3: 1,2,4: 0%; 16: 0.15% .026/.22; 128: 1.5% .38/.40
Chosen: [8,16,16,16] for cost. Level 2/3 corners read the level-0 ground on the 4096-block lattice and mix (cheap). Level 1 at 16 nodes is coarse (13.5% states); 4 nodes would be 5% but costs about 3x the corners: the lead's call (+25% budget). Region time (release, example `map_water time ranges 1000`, machine loaded by other work): with water / without: L0 81.1/79.6 ms, L1 13.6/13.0, L2 6.3/5.9, L3 8.3/7.9 (+2..7%). Retake on a quiet machine.

## Commands
```
export CARGO_TARGET_DIR=$PWD/target.noindex   # in the worktree
C=$LEAD/cargo-serial
$C build --release -p cubara-world --example map_water
$C test -p cubara-world --lib the_water_is_the_prototypes
rustc -O -C target-cpu=native docs/worldgen/worldmap.rs -o <dir>/wm     # the prototype
E=target.noindex/release/examples/map_water
$E sites ranges 1000 ; $E time ranges 1000 ; $E dump ranges <proto|lattice|exact> <seed> <level> <rx> <rz> <file> [lattice nodes]
<dir>/wm dumpw <seed> <level> <rx> <rz> <file>    # with ENGINE=ranges FIXES=1
```
Tools (copied to `handover/rivers-tools/`; edit the paths at their tops: E, P, D): `compare_water.py <ranges|rock> <proto|lattice|exact>` (engine dump vs prototype dump, aggregated per level), `lat_vs_exact.py ranges`, `lat_sweep.py` (the table above), `pins.py` (prints the `PROTOTYPE_PINS` lines from the prototype dumps; FNV-1a over q (8 bytes LE, zero unless wet) + state per node, SEA/BAD nodes zeroed), `pins.txt` (its output). Site list per seed = output of `map_water sites ranges <seed>`.
Rules still in force: every cargo through cargo-serial, no --bench, status line at the top of `lead/scratch/status/rivers.md` (last line there is from ~12:5x).
