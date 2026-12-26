//! Save/load's own bar (`docs/PHASE1_ARCHITECTURE.md` §7.5, issue #60):
//! round trip, a committed cross-platform fixture, regeneration, byte
//! stability, and the two hard-error guards.

use std::path::PathBuf;

use cubara_sim::{
    load_world, save_world, InputFrame, LoadError, Player, PlayerId, PlayerInputs, Sim, WorldHash,
    FORMAT_VERSION,
};
use cubara_voxel::{
    Angle, BlockId, BlockRegistry, ChunkCoord, DropRule, Faces, Interact, Material, Shape,
};
use cubara_world::fluid::{Stratum, Waiting};
use cubara_world::{TerrainBlocks, World, WORLDGEN_VERSION};

/// The single player these fixtures drive.
const P: PlayerId = PlayerId::LOCAL;

/// No real registry loaded from disk here (that's `cubara-render`'s job) --
/// three synthetic materials, same pattern `cubara_world`'s own tests use,
/// enough to give save/load's id table something real to remap.
/// The items the fixture worlds use. Block 2.8 made both save entry points take
/// an `ItemRegistry`, because a saved stack is stored by *name* and has to be
/// resolved against whatever ids this run assigned (§8.1).
fn test_items() -> cubara_voxel::ItemRegistry {
    let def = |name: &str, durability: Option<u16>| {
        (
            std::path::PathBuf::from(format!("{name}.ron")),
            cubara_voxel::ItemDef {
                name: name.to_string(),
                max_stack: if durability.is_some() { 1 } else { 64 },
                durability,
                tier: 0,
                speed: None,
                tool: None,
                burn_ticks: None,
                rarity: cubara_voxel::Rarity::Common,
                places: None,
                group: None,
            },
        )
    };
    cubara_voxel::ItemRegistry::from_defs(vec![
        def("cubara:stone", None),
        def("cubara:soil", None),
        def("cubara:grass", None),
        def("cubara:raw_iron", None),
        def("cubara:oak_log", None),
        def("cubara:stone_pick", Some(130)),
    ])
    .expect("fixture items are valid")
}

fn test_registry() -> BlockRegistry {
    BlockRegistry::from_materials(vec![
        // Water: a required core block, and the one that is not solid
        // (issue #340).
        (
            PathBuf::from("water.ron"),
            Material {
                pass: cubara_voxel::RenderPass::Water,
                name: "cubara:water".to_string(),
                solid: false,
                faces: Faces::All("water".to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::Nothing,
                requires_tier: 0,
                hardness: None,
                tool: None,
                interact: Interact::None,
                wood: cubara_voxel::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        ),
        (
            PathBuf::from("grass.ron"),
            Material {
                pass: Default::default(),
                name: "cubara:grass".to_string(),
                solid: true,
                faces: Faces::All("grass".to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                tool: None,
                interact: Interact::None,
                wood: cubara_voxel::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        ),
        (
            PathBuf::from("soil.ron"),
            Material {
                pass: Default::default(),
                name: "cubara:soil".to_string(),
                solid: true,
                faces: Faces::All("soil".to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                tool: None,
                interact: Interact::None,
                wood: cubara_voxel::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        ),
        (
            PathBuf::from("stone.ron"),
            Material {
                pass: Default::default(),
                name: "cubara:stone".to_string(),
                solid: true,
                faces: Faces::All("stone".to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                tool: None,
                interact: Interact::None,
                wood: cubara_voxel::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        ),
    ])
    .expect("fixture registry is valid")
}

/// A fresh, unique scratch directory for one test -- process id + thread id
/// keeps parallel test runs from colliding, same pattern
/// `cubara_voxel::registry`'s and `cubara_world::region`'s own filesystem
/// tests use. Removed at the end of each test.
fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cubara-sim-save-test-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A generous, fixed region around the origin -- everywhere every test
/// below's edits and short walk can plausibly land, not tuned to any one
/// scenario's exact path.
fn hash_region() -> Vec<ChunkCoord> {
    (-3..=3)
        .flat_map(|x| (0..=2).flat_map(move |y| (-3..=3).map(move |z| ChunkCoord::new(x, y, z))))
        .collect()
}

#[test]
fn round_trip_edit_hash_save_load_hash_is_equal() {
    let registry = test_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x00AB_CDEF_0123_4567;

    let mut world = World::with_seed(seed);
    let mut sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 40.0, 0.5]),
            Angle::from_radians(0.6),
            Angle::from_radians(-0.2),
        ),
    );

    // A scripted edit sequence, then some ticks so tick/RNG/player state are
    // all non-trivial too, not just the world's edit overlay.
    world.set_block(0, 0, 0, BlockId::AIR);
    world.set_block(2, 1, -1, blocks.stone);
    let walking = InputFrame {
        move_axes: [0.0, 0.0, 1.0],
        look_delta: [pixels(0.3), Angle::ZERO],
        ..InputFrame::default()
    };
    for _ in 0..30 {
        sim.tick(&mut world, &PlayerInputs::one(P, walking), blocks);
    }
    let _ = sim.roll(); // advance the RNG stream too, so it's not still at its seeded start

    let region = hash_region();
    let before = WorldHash::compute(&sim, &world, &region, blocks, 1);

    let dir = scratch_dir("round-trip");
    save_world(&dir, &sim, &world, &registry, &test_items(), blocks).expect("save");
    let (loaded_sim, loaded_world) =
        load_world(&dir, &registry, &test_items(), blocks).expect("load");
    let after = WorldHash::compute(&loaded_sim, &loaded_world, &region, blocks, 1);

    assert_eq!(
        before, after,
        "hash before saving must equal hash after loading"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_unedited_chunk_is_bit_identical_after_a_save_load_round_trip() {
    // The aggressive test of Rule 1 §7.4 names directly: an unedited chunk
    // isn't written at all, so this only passes if worldgen regenerates it
    // exactly, through the real save/load pipeline (not just calling
    // WorldGen twice, which `cross_platform_block_array_is_bit_identical`
    // in `cubara_world::worldgen` already covers).
    let registry = test_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x00A5_A5A5_A5A5_A5A5;
    let unedited = ChunkCoord::new(6, 1, -6); // far from the edit below

    let mut world = World::with_seed(seed);
    let sim = Sim::new(
        seed,
        Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
    );
    world.set_block(0, 0, 0, BlockId::AIR); // an edit elsewhere, so save/load has real work

    let original = world
        .edited_chunk_at(unedited, blocks)
        .write_payload()
        .expect("encode original");

    let dir = scratch_dir("regeneration");
    save_world(&dir, &sim, &world, &registry, &test_items(), blocks).expect("save");
    let (_, loaded_world) = load_world(&dir, &registry, &test_items(), blocks).expect("load");
    let after_load = loaded_world
        .edited_chunk_at(unedited, blocks)
        .write_payload()
        .expect("encode after load");

    assert_eq!(
        original, after_load,
        "an unedited chunk must regenerate bit-identical"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_placed_block_keeps_its_own_material_across_a_round_trip() {
    // The property block 2.1c (#141) added: the edit overlay records *which*
    // block, not just "solid". A round trip has to preserve that, or breaking
    // an oak log and reloading would hand you stone.
    //
    // Placing grass deep underground is what makes this a real test: the
    // terrain there is stone, so a regression that flattened edits back to one
    // material -- exactly what the pre-#141 bool did -- reads back stone and
    // fails, rather than passing by coincidence because the two agreed.
    let registry = test_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0011_2233_4455_6677;
    assert_ne!(
        blocks.grass, blocks.stone,
        "this test needs two distinguishable materials to mean anything"
    );

    let (x, y, z) = (4, -60, 2);
    let mut world = World::with_seed(seed);
    world.set_block(x, y, z, blocks.grass);
    let sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 40.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );

    let dir = scratch_dir("placed-material-round-trip");
    save_world(&dir, &sim, &world, &registry, &test_items(), blocks).expect("save");
    let (_, loaded) = load_world(&dir, &registry, &test_items(), blocks).expect("load");
    std::fs::remove_dir_all(&dir).ok();

    // Read it back through the chunk the renderer would get, rather than
    // adding a test-only accessor.
    let coord = ChunkCoord::from_block(x, y, z);
    let chunk = loaded.edited_chunk_at(coord, blocks);
    let size = 16i32;
    let local = |v: i32| v.rem_euclid(size) as usize;
    assert_eq!(
        chunk.get(local(x), local(y), local(z)),
        blocks.grass,
        "a placed block must come back as itself, not as the terrain's material"
    );
}

/// **A world saved before water could flow reads its water as before** (issue
/// #345). Its save names `cubara:water` and none of the forms water has had
/// since; what stood there is that block still, and it is a source. Saved with
/// a registry whose water is one block, loaded with the game's own.
#[test]
fn a_save_from_before_flowing_water_reads_its_water_as_before() {
    let then = test_registry();
    let blocks_then = TerrainBlocks::from_registry(&then);
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
    let now = BlockRegistry::load(&assets).expect("assets/blocks");
    let blocks = TerrainBlocks::from_registry(&now);

    let seed = 0x0011_2233_4455_6677;
    let mut world = World::with_seed(seed);
    // Deep in the rock, where no water is but this.
    world.set_block(4, -60, 2, blocks_then.water);
    let sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 40.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    let dir = scratch_dir("water-of-one-block");
    save_world(&dir, &sim, &world, &then, &test_items(), blocks_then).expect("save");
    let (_, loaded) = load_world(&dir, &now, &test_items(), blocks).expect("load");
    std::fs::remove_dir_all(&dir).ok();

    let block = loaded.block_at(4, -60, 2, blocks);
    assert_eq!(now.name_of(block), Some("cubara:water"));
    assert_eq!(
        now.fluid_state(block),
        Some(cubara_voxel::FluidState::Source)
    );
    assert_eq!(block, blocks.water, "what the generator's own water is");
}

/// The cells of water that wait to be asked are the world's: they come back from a
/// save as they were, each with its tick, and a save from before there were any loads
/// with none.
#[test]
fn the_water_that_waits_comes_back_from_a_save() {
    let registry = test_registry();
    let items = test_items();
    let blocks = TerrainBlocks::from_registry(&registry);
    let mut world = World::with_seed(3);
    let all = [
        (Stratum::Moving, Some(41), [1, 2, 3]),
        (Stratum::Moving, Some(40), [-70, 900, 5]),
        (Stratum::Standing, Some(43), [1, 2, 3]),
        (Stratum::Moving, None, [4, -200, 6]),
        (Stratum::Standing, None, [4, -200, 7]),
    ];
    for (stratum, due, at) in all {
        world.fluids_mut().wait(Waiting { stratum, due, at });
    }
    let nobody = Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO);
    let sim = Sim::new(3, nobody);
    let dir = scratch_dir("water-that-waits");
    save_world(&dir, &sim, &world, &registry, &items, blocks).expect("save");
    let (_, loaded) = load_world(&dir, &registry, &items, blocks).expect("load");
    assert_eq!(loaded.fluids(), world.fluids());
    assert_eq!(loaded.fluids().waiting().count(), all.len());

    // Water at rest writes nothing of it, so with the number of before this is a save of
    // before.
    save_world(&dir, &sim, &World::with_seed(3), &registry, &items, blocks).expect("save");
    let level = dir.join("level.ron");
    let text = std::fs::read_to_string(&level).expect("read level.ron");
    let now = format!("format_version: {FORMAT_VERSION},");
    assert!(text.contains(&now) && !text.contains("fluid"), "{text}");
    std::fs::write(&level, text.replace(&now, "format_version: 7,")).expect("write level.ron");
    let (_, older) = load_world(&dir, &registry, &items, blocks).expect("load version 7");
    std::fs::remove_dir_all(&dir).ok();
    assert!(older.fluids().is_empty());
}

#[test]
fn saving_the_same_world_twice_produces_byte_identical_files() {
    let registry = test_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0044_4455_5566_6677;
    let mut world = World::with_seed(seed);
    world.set_block(1, 1, 1, blocks.stone);
    world.set_block(-9, 4, 20, BlockId::AIR);
    let sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([1.0, 2.0, 3.0]),
            Angle::from_radians(0.5),
            Angle::from_radians(-0.1),
        ),
    );

    let dir_a = scratch_dir("byte-stability-a");
    let dir_b = scratch_dir("byte-stability-b");
    save_world(&dir_a, &sim, &world, &registry, &test_items(), blocks).expect("save a");
    save_world(&dir_b, &sim, &world, &registry, &test_items(), blocks).expect("save b");

    assert_eq!(
        std::fs::read(dir_a.join("level.ron")).unwrap(),
        std::fs::read(dir_b.join("level.ron")).unwrap(),
        "level.ron"
    );

    let mut names_a: Vec<_> = std::fs::read_dir(dir_a.join("region"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let mut names_b: Vec<_> = std::fs::read_dir(dir_b.join("region"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names_a.sort();
    names_b.sort();
    assert_eq!(names_a, names_b);
    for name in &names_a {
        assert_eq!(
            std::fs::read(dir_a.join("region").join(name)).unwrap(),
            std::fs::read(dir_b.join("region").join(name)).unwrap(),
            "{name:?}"
        );
    }

    std::fs::remove_dir_all(&dir_a).ok();
    std::fs::remove_dir_all(&dir_b).ok();
}

/// The fixture's known hash -- this implementation's own computed value for
/// `tests/fixtures/save_fixture/` (committed to the repo), run once and
/// pinned here, same as `cubara_sim::tests::determinism`'s own fixture. Not
/// cross-checked against another implementation; what matters is that it
/// stays exactly this value on every future run, on every platform.
///
/// **Changed once, deliberately, in block 2.1b (#136):** the player's
/// inventory joined the world-state hash. The committed fixture file itself is
/// untouched -- what moved is the digest taken over the world it loads to, and
/// a loaded player now hashes an (empty) inventory that did not exist before.
/// Note the fixture's *bytes* are unchanged, so this is not a save-format
/// change; block 2.8 is what will make the inventory survive a round trip.
///
/// That is the only reason this may be re-blessed: a stated change to what is
/// hashed. If it moves without one, save/load has diverged and blessing it is
/// the same mistake as blessing a golden image to make a rendering test pass.
///
/// | Value | Why it changed |
/// |---|---|
/// | `0x2a6e_809c_6c6c_8930` | block 1.9 (#60), the original pin |
/// | `0xf1cf_74d0_987d_efb4` | block 2.1b (#136), inventory added to the hash |
/// | `0x01ba_197a_381f_63c2` | block 2.2b (#148), crafting grid + cursor added |
/// | `0x4d7d_54f3_c4cb_fcf2` | block 2.9a (#172), health + regen counter added |
/// | `0xfdea_8337_8a61_7fcc` | fixed-point positions — representation, not new state |
///
/// Four moves is worth noticing rather than shrugging at. All four are the same
/// *kind* of change -- new player state joining the digest -- and each is a
/// one-line addition to `write_sim`, so the trigger the previous note set (a
/// move for a *different* reason) has not fired.
///
/// The fifth move is a different *kind* from the first four. Those added new
/// player state to the digest; this one changed the **representation** of state
/// already in it — positions and velocities are integers, so the digest no
/// longer contains raw `f32` bits at all. The fixture's `region/` files did not
/// change at all, which is the evidence that the world itself is untouched and
/// only the header moved.
///
/// The sixth move is the same kind as the fifth, and finishes it: yaw and pitch
/// are binary angles now, so `level.ron` holds **no floating-point value at
/// all**. That is a schema change with the same field names and different
/// meanings, which is exactly what `FORMAT_VERSION` exists for — hence 3 → 4,
/// and hence the committed fixture was re-blessed rather than migrated.
///
/// The re-blessed fixture is worth reading, because it is small enough to check
/// by eye:
///
/// - `format_version: 3 → 4`
/// - `yaw: 0.43200046 → 295300224` — the same angle: 295300224 / 2³² of a turn
///   is 0.4320004 radians
/// - `pitch: -0.1 → -68356528` — likewise −0.1 radians
/// - `pos.x: 267414 → 267412` — **two units of 1/65536 of a block**, or 0.00003
///   blocks, which is the integer trigonometry differing from the platform's
///   `sin`/`cos` in the last place and the player having walked on it for 120
///   ticks
///
/// `vel`, `pitch`'s sign, the inventory, and every file under `region/` are
/// unchanged. Nothing about the world moved; the way two numbers are written
/// did.
///
/// It is worth saying plainly that this will keep happening: hunger and mobs
/// will each add player state and each move both pinned hashes again. That is
/// the cost of pinning a digest of everything at one number, and it is a cost
/// worth paying while the alternative -- pinning per subsystem -- would let a
/// real divergence hide in a subsystem nobody re-pinned. Revisit if the two
/// values ever move *apart*.
///
/// **Moved in block 2.10** (`0x29f8_32dd_1c6a_97cb` before it), and the sentence
/// above turned out to be right sooner than expected: the world holds many
/// players, so the digest folds a player count, the id counter, and each
/// player's id. The fixture on disk is untouched.
///
/// **The fixture is deliberately still `format_version: 4`, and must stay so.**
/// `CUBARA_BLESS=1` would rewrite it as a version-5 save, and that would delete
/// the only coverage there is of the version-4 migration path -- the case that
/// matters most, because it is the one the owner's existing worlds on disk take.
/// This constant was updated by hand for that reason. A committed fixture is a
/// golden; it does not get regenerated to make a test pass.
// Updated 2026-09-18: `WorldHash::write_player` now hashes `Player::creative`
// (see `crates/sim/tests/determinism.rs`'s `KNOWN_FIXTURE_HASH` note) -- the
// fixture file itself is untouched (still `format_version: 4`; deliberately
// not fast-forwarded to the current save format by this change, which is a
// separate concern), only the hash this loads it to moves.
//
// Updated for block 3.1b (#340), `WORLDGEN_VERSION` 4 (`0x10b9_a9d8_d9a7_3463`
// before it): the generator changed, so the chunks this hash folds that the
// fixture does not hold -- regenerated on load, as every unedited chunk is --
// now hold the sea. The fixture's own files are as they were but for one
// line, `worldgen_version: 3 -> 4` in `level.ron`, edited by hand as #259
// did for mountain ranges: without it the save is refused before anything
// about the version-4 format is tested. It is still `format_version: 4`,
// and was not re-blessed.
// Issue #350, `WORLDGEN_VERSION` 5: one more hand edit of the fixture's
// `level.ron`, `worldgen_version: 4 -> 5`, for the same reason as the last
// (without it the save is refused before the version-4 format is tested);
// the files are otherwise as they were. The hash this loads it to moves with
// the land its unedited chunks regenerate to: 0xc654_91ec_1899_9da8 before,
// 0x38af_bf85_1f2c_56a2 now. The player comes from the file; it stands at
// the file's own place, whatever the land is under it, and this test is about
// the format, so the file is left alone.
// Issue #354, `WORLDGEN_VERSION` 6 (rivers in blocks): the same hand edit,
// `worldgen_version: 5 -> 6`, for the same reason. The hash does not move:
// the rivers change none of the blocks the fixture's region regenerates to.
// Issue #343 (swimming and drowning): the fixture's files are untouched, and
// it is still `format_version: 4`. Its player has no `breath`, so it loads
// with a full one (the field's default), and the digest folds that breath
// now (see `KNOWN_FIXTURE_HASH`'s note). Nothing else moved it: with the
// breath left out of the digest the old value 0x38af_bf85_1f2c_56a2 still
// came out. Updated by hand, not re-blessed.
// Issue #348, `WORLDGEN_VERSION` 7 (the giant canyons): the same hand edit of
// `level.ron`, 6 to 7, and the hash did not move: no canyon lies near the
// fixture's region.
// Issue #353, `WORLDGEN_VERSION` 8 (the lakes): the same hand edit, 7 to 8,
// and the hash did not move (0xd64a_4681_38f8_02d7 before and after): no lake
// lies near the fixture's region.
// Issue #569, `WORLDGEN_VERSION` 9 (the land as the owner decided it): the
// same hand edit, 8 to 9, and this time the hash moved (0xd64a_4681_38f8_02d7
// before): the whole land is other ground, the fixture's region with it, and
// what the region regenerates to is folded. The fixture's own files (its
// edits and its player) are otherwise untouched.
// Issue #614, `WORLDGEN_VERSION` 12 (the islands repaired): the same hand edit,
// 9 to 12, and the hash did not move: no island lies near the fixture's region.
//
// Issue #535, `WORLDGEN_VERSION` 16 (the caves along cracks): the
// same hand edit, 12 to 16. The hash moved (0xfe7c_42f0_1a8d_24c8 before): the region's
// unedited chunks held some of the caves of before.
//
// Issue #348, `WORLDGEN_VERSION` 17 (the canyons' floors): the same hand edit, 16 to 17,
// and the hash did not move: no canyon lies near the fixture's region.
//
// Issue #357, `WORLDGEN_VERSION` 18 (the mountains): the same hand edit, 17 to 18. The hash
// moved (0x5079_80cc_47c7_6acd before): every column of the region is other ground.
const FIXTURE_HASH: u64 = 0x9382_866f_7fbe_e076;

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/save_fixture")
}

/// A `Sim`/`World` with a fixed, non-trivial history: some edits, then
/// enough ticks that tick/RNG/player state are all non-default too -- what
/// [`the_committed_fixture_loads_to_a_known_hash`]'s fixture is built from.
fn fixture_state() -> (Sim, World) {
    const SEED: u64 = 0x00FE_ED5A_7E5E_ED01;
    let mut world = World::with_seed(SEED);
    let mut sim = Sim::new(
        SEED,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 40.0, 0.5]),
            Angle::from_radians(0.3),
            Angle::from_radians(-0.1),
        ),
    );

    // Resolved from the fixture's own registry, not `BlockId::STONE`: ids are
    // assigned by sorted name, so the constant is `cubara:grass` here, not
    // stone. `World::chunk_at`'s doc comment tells that story; this is the same
    // trap, one layer up.
    let blocks = TerrainBlocks::from_registry(&test_registry());
    world.set_block(0, 0, 0, BlockId::AIR);
    world.set_block(3, 2, -1, blocks.stone);
    world.set_block(-5, 10, 5, BlockId::AIR);

    let walking = InputFrame {
        move_axes: [0.0, 0.0, 1.0],
        look_delta: [pixels(0.5), Angle::ZERO],
        ..InputFrame::default()
    };
    for _ in 0..120 {
        sim.tick(&mut world, &PlayerInputs::one(P, walking), blocks);
    }
    (sim, world)
}

#[test]
fn the_committed_fixture_loads_to_a_known_hash() {
    let registry = test_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let dir = fixture_dir();

    // Regenerating the reference is deliberate, never automatic -- same
    // convention as the golden-image tests
    // (`cargo test -p cubara-render --test golden`): only do this when the
    // format change is intended, and inspect the new fixture before
    // committing it.
    //
    //   CUBARA_BLESS=1 cargo test -p cubara-sim --test save_load the_committed_fixture
    if std::env::var_os("CUBARA_BLESS").is_some() {
        let (sim, world) = fixture_state();
        let _ = std::fs::remove_dir_all(&dir);
        save_world(&dir, &sim, &world, &registry, &test_items(), blocks)
            .expect("regenerate fixture");
        let hash = WorldHash::compute(&sim, &world, &hash_region(), blocks, 1);
        eprintln!("BLESSED {} (hash = {:#x})", dir.display(), hash.value());
        return;
    }

    let (sim, world) = load_world(&dir, &registry, &test_items(), blocks).expect("fixture loads");
    let hash = WorldHash::compute(&sim, &world, &hash_region(), blocks, 1);
    assert_eq!(
        hash.value(),
        FIXTURE_HASH,
        "the committed fixture's hash changed -- if this fires on only one of \
         macOS/Windows CI, save/load has diverged cross-platform. If intended:\n    \
         CUBARA_BLESS=1 cargo test -p cubara-sim --test save_load the_committed_fixture"
    );
}

#[test]
fn loading_with_a_registry_missing_a_saved_block_name_is_a_named_error() {
    let full_registry = test_registry(); // grass, soil, stone
    let blocks = TerrainBlocks::from_registry(&full_registry);
    let seed = 0x0066_6677_7788_8899;
    let world = World::with_seed(seed);
    let sim = Sim::new(
        seed,
        Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
    );

    let dir = scratch_dir("missing-name");
    save_world(&dir, &sim, &world, &full_registry, &test_items(), blocks).expect("save");

    // A registry missing "cubara:soil" -- as if that mod were uninstalled.
    let partial_registry = BlockRegistry::from_materials(vec![
        // Water: a required core block, and the one that is not solid
        // (issue #340).
        (
            PathBuf::from("water.ron"),
            Material {
                pass: cubara_voxel::RenderPass::Water,
                name: "cubara:water".to_string(),
                solid: false,
                faces: Faces::All("water".to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::Nothing,
                requires_tier: 0,
                hardness: None,
                tool: None,
                interact: Interact::None,
                wood: cubara_voxel::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        ),
        (
            PathBuf::from("grass.ron"),
            Material {
                pass: Default::default(),
                name: "cubara:grass".to_string(),
                solid: true,
                faces: Faces::All("grass".to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                tool: None,
                interact: Interact::None,
                wood: cubara_voxel::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        ),
        (
            PathBuf::from("stone.ron"),
            Material {
                pass: Default::default(),
                name: "cubara:stone".to_string(),
                solid: true,
                faces: Faces::All("stone".to_string()),
                shapes: vec![Shape::Full],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                tool: None,
                interact: Interact::None,
                wood: cubara_voxel::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        ),
    ])
    .expect("partial registry is valid");

    let err = load_world(&dir, &partial_registry, &test_items(), blocks).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("cubara:soil"),
        "message should name the missing block: {message}"
    );
    match err {
        LoadError::UnknownBlockName(name) => assert_eq!(name, "cubara:soil"),
        other => panic!("expected UnknownBlockName, got {other:?}"),
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn loading_a_worldgen_version_mismatch_is_a_named_error() {
    let registry = test_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0088_8899_99AA_AABB;
    let world = World::with_seed(seed);
    let sim = Sim::new(
        seed,
        Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
    );

    let dir = scratch_dir("version-mismatch");
    save_world(&dir, &sim, &world, &registry, &test_items(), blocks).expect("save");

    let level_path = dir.join("level.ron");
    let text = std::fs::read_to_string(&level_path).unwrap();
    let needle = format!("worldgen_version: {WORLDGEN_VERSION}");
    assert!(text.contains(&needle), "level.ron:\n{text}");
    let tampered = text.replacen(&needle, "worldgen_version: 999999", 1);
    std::fs::write(&level_path, tampered).unwrap();

    let err = load_world(&dir, &registry, &test_items(), blocks).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("999999"),
        "message should name the mismatch: {message}"
    );
    match err {
        LoadError::WorldgenVersionMismatch { expected, found } => {
            assert_eq!(expected, WORLDGEN_VERSION);
            assert_eq!(found, 999999);
        }
        other => panic!("expected WorldgenVersionMismatch, got {other:?}"),
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// **A save made before the maps (worldgen version 4) is refused by name**
/// (#350): written with the header `worldgen_version: 4` literally, not the
/// constant's value less one, so the test keeps saying what it says when the
/// number moves again.
#[test]
fn a_save_of_worldgen_version_4_is_refused() {
    let registry = test_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0011_2233_4455_6677;
    let world = World::with_seed(seed);
    let sim = Sim::new(
        seed,
        Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
    );
    let dir = scratch_dir("version-4");
    save_world(&dir, &sim, &world, &registry, &test_items(), blocks).expect("save");
    let level_path = dir.join("level.ron");
    let text = std::fs::read_to_string(&level_path).unwrap();
    let needle = format!("worldgen_version: {WORLDGEN_VERSION}");
    let old = text.replacen(&needle, "worldgen_version: 4", 1);
    assert_ne!(text, old, "the replace must have found something");
    std::fs::write(&level_path, old).unwrap();
    assert!(
        matches!(
            load_world(&dir, &registry, &test_items(), blocks).unwrap_err(),
            LoadError::WorldgenVersionMismatch { found: 4, .. }
        ),
        "a version 4 save loaded"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn loading_an_unsupported_format_version_is_a_named_error() {
    let registry = test_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x00CC_CCDD_DDEE_EEFF;
    let world = World::with_seed(seed);
    let sim = Sim::new(
        seed,
        Player::new(cubara_voxel::FixedVec3::ZERO, Angle::ZERO, Angle::ZERO),
    );

    let dir = scratch_dir("format-version-mismatch");
    save_world(&dir, &sim, &world, &registry, &test_items(), blocks).expect("save");

    let level_path = dir.join("level.ron");
    let text = std::fs::read_to_string(&level_path).unwrap();
    // Against the constant, not a literal: this test hardcoded "1" and broke
    // the moment block 2.8 bumped the version, which is a test rotting rather
    // than a bug being caught.
    let needle = format!("format_version: {FORMAT_VERSION}");
    let tampered = text.replacen(&needle, "format_version: 99", 1);
    assert_ne!(text, tampered, "the replace must have found something");
    std::fs::write(&level_path, tampered).unwrap();

    let err = load_world(&dir, &registry, &test_items(), blocks).unwrap_err();
    assert!(
        matches!(err, LoadError::UnsupportedFormatVersion(99)),
        "{err:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// Phase 2's exit-gate round-trip criterion, verbatim:
///
/// > save the world mid-script, reload it, run the rest of the script, and land
/// > on the same hash as the uninterrupted run.
///
/// Deliberately not "the fields round-trip". That weaker test would pass while
/// the format quietly forgot anything the *hash* covers -- which is exactly the
/// state block 2.8 exists to add, and exactly how this would have shipped
/// half-done.
#[test]
fn a_world_saved_mid_script_finishes_where_an_uninterrupted_one_does() {
    let registry = test_registry();
    let items = test_items();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0BAD_F00D_1234_5678;

    // The script: give the player a loaded inventory and a part-crafted grid,
    // put a running furnace in the world, drop some items on the floor, then
    // tick. Every one of those is phase 2 state the format did not carry.
    let setup = |sim: &mut Sim, world: &mut World| {
        let stone = items.id_of("cubara:stone").unwrap();
        let raw = items.id_of("cubara:raw_iron").unwrap();
        let log = items.id_of("cubara:oak_log").unwrap();
        let pick = items.id_of("cubara:stone_pick").unwrap();

        sim.player_mut(P)
            .inventory
            .set_slot(0, Some(items.new_stack(stone, 41).unwrap()));
        sim.player_mut(P)
            .inventory
            .set_slot(7, Some(items.new_stack(pick, 1).unwrap()));
        sim.player_mut(P).inventory.select(3);
        sim.player_mut(P).crafting.set_width(3);
        sim.player_mut(P)
            .crafting
            .set_cell(4, Some(items.new_stack(raw, 2).unwrap()));
        sim.player_mut(P)
            .crafting
            .set_held(Some(items.new_stack(log, 5).unwrap()));

        world.add_furnace([2, 40, -3]);
        let f = world.furnace_at_mut([2, 40, -3]).unwrap();
        f.input = Some((raw, 6));
        f.fuel = Some((log, 3));
        f.output = Some((items.id_of("cubara:stone").unwrap(), 2));
        f.burning = 17;
        f.progress = 4;

        for i in 0..3 {
            sim.entities.spawn_item(
                items.new_stack(stone, i + 1).unwrap(),
                cubara_voxel::FixedVec3::from_f32([i as f32, 45.0, 0.0]),
                cubara_voxel::FixedVec3::ZERO,
            );
        }
    };

    let tick_n = |sim: &mut Sim, world: &mut World, n: usize| {
        for _ in 0..n {
            sim.tick(world, &PlayerInputs::default(), blocks);
            sim.tick_entities(world, blocks, &items);
        }
    };

    // The uninterrupted run.
    let mut world_a = World::with_seed(seed);
    let mut sim_a = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    setup(&mut sim_a, &mut world_a);
    tick_n(&mut sim_a, &mut world_a, 20);

    // The interrupted one: same script, saved and reloaded at the halfway mark.
    let mut world_b = World::with_seed(seed);
    let mut sim_b = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    setup(&mut sim_b, &mut world_b);
    tick_n(&mut sim_b, &mut world_b, 10);

    let dir = scratch_dir("round-trip-mid-script");
    save_world(&dir, &sim_b, &world_b, &registry, &items, blocks).expect("save mid-script");
    let (mut sim_b, mut world_b) =
        load_world(&dir, &registry, &items, blocks).expect("reload mid-script");

    // Guard against a vacuous pass: two *empty* worlds would also hash alike, so
    // assert the reload actually carried phase 2's state before comparing.
    // Without block 2.8 every one of these is empty and the hash test below
    // would still have passed.
    assert_eq!(
        sim_b.player_mut(P).inventory.slot(0).map(|s| s.count()),
        Some(41),
        "the inventory came back"
    );
    assert_eq!(
        sim_b.player_mut(P).inventory.selected_slot(),
        3,
        "and so did the selected slot"
    );
    assert_eq!(
        sim_b.player_mut(P).crafting.width(),
        3,
        "the bench grid came back"
    );
    assert!(
        sim_b.player_mut(P).crafting.held().is_some(),
        "and the cursor"
    );
    assert!(
        world_b.furnace_at([2, 40, -3]).is_some(),
        "the furnace came back"
    );
    assert_eq!(sim_b.entities.len(), 3, "and the items on the floor");
    assert_eq!(
        sim_b.entities.next_key(),
        3,
        "including the key counter, so new drops cannot collide with old ones"
    );

    tick_n(&mut sim_b, &mut world_b, 10);

    let region = hash_region_coords();
    let a = WorldHash::compute(&sim_a, &world_a, &region, blocks, 1);
    let b = WorldHash::compute(&sim_b, &world_b, &region, blocks, 1);
    assert_eq!(
        a.value(),
        b.value(),
        "a world saved and reloaded mid-script diverged from the uninterrupted run"
    );
}

/// A small region around the origin, which is where the script works.
fn hash_region_coords() -> Vec<ChunkCoord> {
    let mut out = Vec::new();
    for x in -1..=1 {
        for z in -1..=1 {
            for y in 0..=3 {
                out.push(ChunkCoord::new(x, y, z));
            }
        }
    }
    out
}

/// The mouse motion these scripts used to be written in.
///
/// `InputFrame::look_delta` is an `Angle` now (§3.5: nothing that crosses the
/// wire is a float), and the pixels-to-angle conversion moved to the client.
/// These scripts predate that and are written in pixels, so this is the same
/// conversion the client does -- which is what keeps them meaning what they
/// meant, rather than quietly turning 454 times as far.
fn pixels(px: f32) -> Angle {
    Angle::from_raw((px * cubara_sim::SENSITIVITY_PER_PIXEL as f32) as i32)
}

// ---------------------------------------------------------------------------
// Block 2.10: many players, and the version-4 migration.
// ---------------------------------------------------------------------------

/// A three-player world round-trips: everyone comes back, with their own
/// inventory and their own health, under their own id.
#[test]
fn a_world_of_three_players_round_trips() {
    let registry = test_registry();
    let items = test_items();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0031_0031_0031_0031;

    let mut world = World::with_seed(seed);
    let mut sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    let b = sim.join(Player::new(
        cubara_voxel::FixedVec3::from_f32([8.5, 51.0, 2.5]),
        Angle::ZERO,
        Angle::ZERO,
    ));
    let c = sim.join(Player::new(
        cubara_voxel::FixedVec3::from_f32([-4.5, 49.0, 7.5]),
        Angle::ZERO,
        Angle::ZERO,
    ));

    // Distinct state per player, so a save that collapsed them into one, or
    // handed everyone player 0's things, cannot pass.
    let stone = items.id_of("cubara:stone").unwrap();
    let pick = items.id_of("cubara:stone_pick").unwrap();
    sim.player_mut(P)
        .inventory
        .set_slot(0, Some(items.new_stack(stone, 7).unwrap()));
    sim.player_mut(b)
        .inventory
        .set_slot(3, Some(items.new_stack(pick, 1).unwrap()));
    sim.player_mut(c).health = 11;
    // Breath is saved too (issue #343): half of one, and one that has run
    // out and is counting toward the next point of damage.
    sim.player_mut(b).breath = 450;
    sim.player_mut(c).breath = -25;

    let dir = scratch_dir("three-players");
    save_world(&dir, &sim, &world, &registry, &items, blocks).expect("save");
    let (loaded, _) = load_world(&dir, &registry, &items, blocks).expect("load");

    assert_eq!(loaded.player_count(), 3, "not everyone came back");
    assert_eq!(
        loaded.player(P).inventory.slot(0).map(|s| s.count()),
        Some(7),
        "player 0's stone"
    );
    assert_eq!(
        loaded.player(b).inventory.slot(3).map(|s| s.item()),
        Some(pick),
        "player 1's pick"
    );
    assert_eq!(loaded.player(c).health, 11, "player 2's health");
    assert_eq!(
        [P, b, c].map(|id| loaded.player(id).breath),
        [cubara_sim::MAX_BREATH, 450, -25],
        "everyone's breath"
    );
    assert_eq!(
        loaded.next_player_id(),
        sim.next_player_id(),
        "the id counter must survive, or a restart re-issues a live id"
    );

    let region = hash_region();
    assert_eq!(
        WorldHash::compute(&sim, &world, &region, blocks, 1),
        WorldHash::compute(&loaded, &World::with_seed(seed), &region, blocks, 1),
        "a three-player world did not come back the same world"
    );
    let _ = &mut world;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Which order the saved players are *read* in does not change the world.
///
/// Version 6 gives each player a file, so the order is whatever the filesystem
/// hands back from `read_dir` — which is not sorted, not stable, and not the
/// same on two machines. This rebuilds the directory in the opposite order and
/// asserts the loaded world is identical.
///
/// It used to reverse the `players:` list inside `level.ron`, textually. That
/// list no longer exists; the property it protected does, and this is where it
/// lives now.
#[test]
fn the_order_saved_players_are_read_in_does_not_change_the_world() {
    let registry = test_registry();
    let items = test_items();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0099_0099_0099_0099;

    let mut sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    sim.join(Player::new(
        cubara_voxel::FixedVec3::from_f32([6.5, 52.0, 1.5]),
        Angle::ZERO,
        Angle::ZERO,
    ));
    let world = World::with_seed(seed);

    let dir = scratch_dir("player-order");
    save_world(&dir, &sim, &world, &registry, &items, blocks).expect("save");

    let players = dir.join("players");
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&players)
        .expect("players dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    files.sort();
    assert_eq!(files.len(), 2, "this fixture saves exactly two players");

    // Rewrite them in the opposite creation order. On the filesystems this
    // runs on, creation order is what `read_dir` tends to follow, so this is
    // the closest a test can get to "the directory came back the other way".
    let contents: Vec<(std::path::PathBuf, String)> = files
        .iter()
        .map(|f| (f.clone(), std::fs::read_to_string(f).expect("read")))
        .collect();
    for (f, _) in &contents {
        std::fs::remove_file(f).expect("remove");
    }
    for (f, text) in contents.iter().rev() {
        std::fs::write(f, text).expect("rewrite");
    }

    let (loaded, _) = load_world(&dir, &registry, &items, blocks).expect("load reordered");
    let region = hash_region();
    assert_eq!(
        WorldHash::compute(&sim, &world, &region, blocks, 1),
        WorldHash::compute(&loaded, &World::with_seed(seed), &region, blocks, 1),
        "the order the player files came back in changed the world"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A world saved before block 2.10 -- one `player`, no list -- loads as exactly
/// one player, at [`PlayerId::LOCAL`].
///
/// The committed fixture is still `format_version: 4`, deliberately (see
/// [`FIXTURE_HASH`]), which makes it the real article rather than a
/// reconstruction of one.
#[test]
fn a_pre_multiplayer_save_loads_as_one_local_player() {
    let registry = test_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let dir = fixture_dir();

    let text = std::fs::read_to_string(dir.join("level.ron")).expect("the fixture is there");
    assert!(
        text.contains("format_version: 4"),
        "the fixture stopped being a version-4 save, so it no longer covers the migration"
    );

    let (sim, _) = load_world(&dir, &registry, &test_items(), blocks).expect("fixture loads");
    assert_eq!(sim.player_count(), 1, "a v4 save has exactly one player");
    assert!(
        sim.get(PlayerId::LOCAL).is_some(),
        "the migrated player must land at PlayerId::LOCAL"
    );
    assert_eq!(
        sim.next_player_id(),
        1,
        "the counter must clear the ids already in use, or a join re-issues one"
    );
}

/// A version-5 save — every player inside `level.ron` — still loads.
///
/// Version 6 moved them into `players/`, and the reader now has three shapes to
/// recognise. The pinned fixture covers version 4; this covers the one the
/// format was on yesterday, which is the one an actual player's save directory
/// is most likely to be.
///
/// Built by *demoting* a version-6 save rather than by hand-writing RON: a
/// hand-written fixture drifts from the real serialiser the first time a field
/// is added, and then tests a format nothing ever wrote.
#[test]
fn a_version_five_save_still_loads() {
    let registry = test_registry();
    let items = test_items();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0055_0055_0055_0055;

    let mut sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    sim.join(Player::new(
        cubara_voxel::FixedVec3::from_f32([9.5, 51.0, 2.5]),
        Angle::ZERO,
        Angle::ZERO,
    ));
    let world = World::with_seed(seed);

    let dir = scratch_dir("v5-load");
    save_world(&dir, &sim, &world, &registry, &items, blocks).expect("save");

    // Demote: the player files go back into the header's list, and the
    // directory goes away.
    let players_dir = dir.join("players");
    let mut entries: Vec<(u64, String)> = std::fs::read_dir(&players_dir)
        .expect("players dir")
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id: u64 = name.strip_suffix(".ron")?.parse().ok()?;
            Some((id, std::fs::read_to_string(e.path()).ok()?))
        })
        .collect();
    entries.sort_by_key(|(id, _)| *id);
    assert_eq!(entries.len(), 2, "the fixture saved two player files");

    let list: String = entries
        .iter()
        .map(|(id, body)| format!("({id}, {body}),"))
        .collect();
    let level = dir.join("level.ron");
    let text = std::fs::read_to_string(&level).expect("read level.ron");
    let now = format!("format_version: {FORMAT_VERSION},");
    assert!(text.contains(&now), "the header names its version");
    let demoted = text
        .replace(&now, "format_version: 5,")
        .replace("players: [],", &format!("players: [{list}],"));
    assert_ne!(
        demoted, text,
        "the demotion did nothing, so this proves nothing"
    );
    std::fs::write(&level, demoted).expect("write demoted level.ron");
    std::fs::remove_dir_all(&players_dir).expect("remove players dir");

    let (loaded, _) = load_world(&dir, &registry, &items, blocks).expect("load version 5");
    let region = hash_region();
    assert_eq!(
        WorldHash::compute(&sim, &world, &region, blocks, 1),
        WorldHash::compute(&loaded, &World::with_seed(seed), &region, blocks, 1),
        "a version-5 save loaded as a different world"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A player who left does not come back on the next load.
///
/// Their file has to be *removed*, not merely stopped being written: leaving it
/// would resurrect everyone who ever logged in, inventory included, the next
/// time the world loaded. That is a duplication bug wearing the costume of a
/// feature.
#[test]
fn a_departed_players_file_is_removed() {
    let registry = test_registry();
    let items = test_items();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0044_0044_0044_0044;

    let mut sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    let guest = sim.join(Player::new(
        cubara_voxel::FixedVec3::from_f32([9.5, 51.0, 2.5]),
        Angle::ZERO,
        Angle::ZERO,
    ));
    let world = World::with_seed(seed);
    let dir = scratch_dir("departed");

    save_world(&dir, &sim, &world, &registry, &items, blocks).expect("first save");
    let count = || {
        std::fs::read_dir(dir.join("players"))
            .expect("players dir")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".ron"))
            .count()
    };
    assert_eq!(count(), 2, "two players were saved");

    sim.leave(guest);
    save_world(&dir, &sim, &world, &registry, &items, blocks).expect("second save");
    assert_eq!(count(), 1, "the departed player's file survived the save");

    let (loaded, _) = load_world(&dir, &registry, &items, blocks).expect("load");
    assert_eq!(
        loaded.player_count(),
        1,
        "the departed player came back from the dead"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Planning a save and committing it writes exactly what saving directly does.
///
/// The two paths exist so a server can encode inside its tick and write outside
/// it, and they are only worth having if they cannot disagree. This compares
/// the resulting directories byte for byte rather than comparing hashes of the
/// loaded worlds: two different byte layouts can load to the same world today
/// and stop doing so after any format change, and then the divergence would be
/// discovered by a player rather than by this test.
#[test]
fn a_planned_save_writes_what_a_direct_save_writes() {
    let registry = test_registry();
    let items = test_items();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x00AB_00AB_00AB_00AB;

    let mut sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    sim.join(Player::new(
        cubara_voxel::FixedVec3::from_f32([4.5, 51.0, 4.5]),
        Angle::ZERO,
        Angle::ZERO,
    ));
    let mut world = World::with_seed(seed);
    // Something in the region files, so this is not comparing two empty
    // directories and calling them equal.
    world.set_block(3, 50, 3, cubara_voxel::BlockId::STONE);
    world.set_block(4, 50, 3, cubara_voxel::BlockId::STONE);

    let direct = scratch_dir("plan-direct");
    save_world(&direct, &sim, &world, &registry, &items, blocks).expect("direct save");

    let planned = scratch_dir("plan-planned");
    cubara_sim::plan_save(&planned, &sim, &world, &registry, &items, blocks)
        .expect("plan")
        .commit()
        .expect("commit");

    let listing = |root: &std::path::Path| {
        let mut out: Vec<(String, Vec<u8>)> = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).expect("read dir") {
                let e = e.expect("entry");
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    let rel = p
                        .strip_prefix(root)
                        .expect("under root")
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push((rel, std::fs::read(&p).expect("read file")));
                }
            }
        }
        out.sort();
        out
    };

    let a = listing(&direct);
    let b = listing(&planned);
    assert!(
        a.len() >= 4,
        "expected level.ron, two players and a region; got {:?}",
        a.iter().map(|(n, _)| n).collect::<Vec<_>>()
    );
    assert_eq!(
        a.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(),
        b.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(),
        "the two paths wrote different files"
    );
    for ((name, x), (_, y)) in a.iter().zip(b.iter()) {
        assert_eq!(x, y, "{name} differs between a direct and a planned save");
    }

    let _ = std::fs::remove_dir_all(&direct);
    let _ = std::fs::remove_dir_all(&planned);
}

/// A plan holds no borrow of the world, so it can cross a thread.
///
/// This is the whole point of the split — a compile-time property, asserted by
/// a test that would not compile if it stopped holding.
#[test]
fn a_plan_can_be_committed_on_another_thread() {
    let registry = test_registry();
    let items = test_items();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x00CD_00CD_00CD_00CD;

    let sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    let mut world = World::with_seed(seed);
    world.set_block(2, 50, 2, cubara_voxel::BlockId::STONE);

    let dir = scratch_dir("plan-thread");
    let plan = cubara_sim::plan_save(&dir, &sim, &world, &registry, &items, blocks).expect("plan");

    let handle = std::thread::spawn(move || plan.commit());
    handle.join().expect("the writer thread").expect("commit");

    let (loaded, _) = load_world(&dir, &registry, &items, blocks).expect("load");
    let region = hash_region();
    assert_eq!(
        WorldHash::compute(&sim, &world, &region, blocks, 1),
        WorldHash::compute(&loaded, &World::with_seed(seed), &region, blocks, 1),
        "a save written on another thread loaded as a different world"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// **Save while spectating, then load** (owner's decision, 2026-11-09): the
/// save holds the frozen body and no camera, and the loaded player is at the
/// body, in their normal mode, not spectating.
#[test]
fn a_save_written_while_spectating_loads_at_the_body_not_spectating() {
    let registry = test_registry();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0005_BEC7_A70B;

    let mut world = World::with_seed(seed);
    let mut sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 40.0, 0.5]),
            Angle::from_radians(0.6),
            Angle::from_radians(-0.2),
        ),
    );
    sim.player_mut(P).set_creative(true);

    // F4, then fly far from the body.
    let f4 = InputFrame {
        toggle_spectate: true,
        ..InputFrame::default()
    };
    let fly = InputFrame {
        move_axes: [1.0, 1.0, 1.0],
        ..InputFrame::default()
    };
    sim.tick(&mut world, &PlayerInputs::one(P, f4), blocks);
    for _ in 0..300 {
        sim.tick(&mut world, &PlayerInputs::one(P, fly), blocks);
    }
    let saved = *sim.player(P);
    let camera = saved.spectating().expect("spectating when saved").pos;
    assert_ne!(camera, saved.pos, "the camera never left the body");

    let dir = scratch_dir("spectating");
    save_world(&dir, &sim, &world, &registry, &test_items(), blocks).expect("save");
    let (loaded, _) = load_world(&dir, &registry, &test_items(), blocks).expect("load");
    let p = loaded.player(P);

    assert!(!p.is_spectating(), "a load started in Spectator");
    assert_eq!(p.pos, saved.pos, "the player is not at the frozen body");
    assert_eq!(p.view_pos(), saved.pos, "and the view is not at the body");
    assert_ne!(p.pos, camera, "the camera was saved as if it were the body");
    assert_eq!(
        (p.velocity, p.yaw(), p.pitch()),
        (saved.velocity, saved.yaw(), saved.pitch()),
        "the body did not come back as it was frozen"
    );
    assert!(p.is_creative(), "the normal mode was not saved");
    std::fs::remove_dir_all(&dir).ok();
}

/// A chest with a worn pick, a plain stack and empty places between them, as a
/// script would leave one (`docs/ORES_AND_TOOLS.md` section 13, step 3).
fn put_things_in_a_chest(world: &mut World, items: &cubara_voxel::ItemRegistry) {
    let stone = items.id_of("cubara:stone").unwrap();
    let pick = items.id_of("cubara:stone_pick").unwrap();
    world.add_chest([4, 40, 4]);
    let c = world.chest_at_mut([4, 40, 4]).unwrap();
    c.places[0] = Some(cubara_world::ChestStack {
        item: stone,
        count: 41,
        wear: None,
    });
    // A worn pick: 3 uses left of its 400, so a new one is not a quiet answer.
    c.places[13] = Some(cubara_world::ChestStack {
        item: pick,
        count: 1,
        wear: Some(3),
    });
    c.places[26] = Some(cubara_world::ChestStack {
        item: stone,
        count: 1,
        wear: None,
    });
    // And a second chest, before it in the order of positions.
    world.add_chest([-9, 12, 0]);
    world.chest_at_mut([-9, 12, 0]).unwrap().places[5] = Some(cubara_world::ChestStack {
        item: stone,
        count: 7,
        wear: None,
    });
}

#[test]
fn a_chest_comes_back_as_it_was() {
    let registry = test_registry();
    let items = test_items();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0C4E_5700_0000_0001;
    let mut world = World::with_seed(seed);
    let sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    put_things_in_a_chest(&mut world, &items);

    let dir = scratch_dir("a-chest-comes-back");
    save_world(&dir, &sim, &world, &registry, &items, blocks).expect("save");
    let (sim_b, world_b) = load_world(&dir, &registry, &items, blocks).expect("load");

    // Not vacuous: the chests are there, with what was put in them.
    let c = world_b.chest_at([4, 40, 4]).expect("the chest came back");
    assert_eq!(c.places[0].map(|p| p.count), Some(41));
    assert_eq!(c.places[1], None, "an empty place stayed empty");
    assert_eq!(
        c.places[13].map(|p| p.wear),
        Some(Some(3)),
        "the worn pick came back worn"
    );
    assert_eq!(c.places[26].map(|p| p.count), Some(1), "the last place");
    assert_eq!(
        world_b.chest_at([-9, 12, 0]).unwrap().places[5].map(|p| p.count),
        Some(7)
    );
    assert_eq!(world_b, world, "the worlds are not the same");

    let region = hash_region_coords();
    let a = WorldHash::compute(&sim, &world, &region, blocks, 1);
    let b = WorldHash::compute(&sim_b, &world_b, &region, blocks, 1);
    assert_eq!(a.value(), b.value(), "one hash before and after the save");

    // The hash sees a chest: one place less worn is another world.
    let mut worn_less = world.clone();
    worn_less.chest_at_mut([4, 40, 4]).unwrap().places[13]
        .as_mut()
        .unwrap()
        .wear = Some(4);
    let c = WorldHash::compute(&sim, &worn_less, &region, blocks, 1);
    assert_ne!(
        a.value(),
        c.value(),
        "the hash does not cover a chest's wear"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// What an older build does with a header: refuse one past its own number
/// (`load_world`'s own comparison). The last number before the chest is 8 at
/// most (running water), so a chest must be saved above that.
#[test]
fn an_older_build_refuses_a_world_with_a_chest() {
    const LAST_BEFORE_THE_CHEST: u16 = 8;
    let registry = test_registry();
    let items = test_items();
    let blocks = TerrainBlocks::from_registry(&registry);
    let seed = 0x0C4E_5700_0000_0002;
    let mut world = World::with_seed(seed);
    let sim = Sim::new(
        seed,
        Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        ),
    );
    put_things_in_a_chest(&mut world, &items);
    let dir = scratch_dir("an-older-build-refuses");
    save_world(&dir, &sim, &world, &registry, &items, blocks).expect("save");

    let text = std::fs::read_to_string(dir.join("level.ron")).unwrap();
    let written: u16 = text
        .split("format_version:")
        .nth(1)
        .and_then(|rest| rest.trim_start().split(',').next())
        .and_then(|n| n.trim().parse().ok())
        .expect("level.ron names its format version");
    assert_eq!(written, cubara_sim::FORMAT_VERSION);
    assert!(
        written > LAST_BEFORE_THE_CHEST,
        "a world with a chest is saved as format {written}, which a build from before it opens"
    );

    // And this build refuses the number after its own, as the older one will
    // refuse ours.
    let newer = text.replacen(
        &format!("format_version: {written}"),
        &format!("format_version: {}", written + 1),
        1,
    );
    std::fs::write(dir.join("level.ron"), newer).unwrap();
    assert!(matches!(
        load_world(&dir, &registry, &items, blocks),
        Err(cubara_sim::LoadError::UnsupportedFormatVersion(_))
    ));
    let _ = std::fs::remove_dir_all(&dir);
}
