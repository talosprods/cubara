//! A save never writes over a world this session neither loaded nor wrote.
//!
//! A world of an older version cannot be loaded, so the game starts a fresh one
//! and saves that when it closes, in the same folder. The old world is moved
//! aside before that; these tests are about the day that fails.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cubara_server::Server;
use cubara_world::World;

/// An empty folder for one test's worlds.
fn root(what: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("cubara-home-{what}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("a temp folder");
    root
}

fn server() -> Server {
    let mut s = Server::new();
    s.open(Path::new("cubara-nonexistent-save-home"));
    s
}

/// Every file under `dir` and what is in it.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).expect("a folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            out.extend(files(&path));
        } else {
            let bytes = std::fs::read(&path).expect("a file");
            out.insert(path, bytes);
        }
    }
    out
}

/// A world in `dir` that says it is of another version, and its files.
fn old_world(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    assert!(server().save_to(dir).is_some());
    let level = dir.join("level.ron");
    let text = std::fs::read_to_string(&level).expect("a level");
    let now = format!("worldgen_version: {}", cubara_world::WORLDGEN_VERSION);
    let old = text.replacen(&now, "worldgen_version: 4", 1);
    assert_ne!(old, text, "the version is not where this test looks");
    std::fs::write(&level, old).expect("written");
    files(dir)
}

/// A folder name that is itself allowed, and so is `<name>-new-1`, but
/// `<name>-unloaded-1` is longer than any file system here takes (255). So
/// moving it aside fails, on every system.
fn unmovable(root: &Path) -> PathBuf {
    root.join("w".repeat(247))
}

/// **An old world that cannot be moved aside is still there, to the byte, after
/// the game closed.** The world played instead is saved beside it, all session
/// long in one place.
#[test]
fn an_old_world_that_cannot_be_moved_is_not_written_over() {
    let root = root("unmovable");
    let dir = unmovable(&root);
    let old = old_world(&dir);
    assert!(
        cubara_server::set_aside_as(&dir, "unloaded").is_err(),
        "this system moves it aside after all: the test tells nothing"
    );

    let mut s = server();
    assert!(!s.load_from(&dir), "a world of another version loaded");
    let written = s.save_to(&dir).expect("the fresh world is saved");
    assert_ne!(written, dir);
    assert!(files(&dir) == old, "the old world was written over");
    assert_eq!(s.save_to(&dir), Some(written.clone()), "saved elsewhere");
    assert_eq!(s.plan_save(&dir).expect("a plan").dir(), written);
    assert!(files(&dir) == old, "the old world was written over");
    assert!(server().load_from(&written), "the fresh world is not whole");

    // The next session meets the same old world, and the one beside it.
    let mut next = server();
    assert!(!next.load_from(&dir));
    let beside = files(&written);
    assert_ne!(next.save_to(&dir).expect("saved"), written);
    assert!(files(&dir) == old && files(&written) == beside);
    let _ = std::fs::remove_dir_all(&root);
}

/// **A save tries again to move the old world aside**, also when nobody tried to
/// load it: it is there, and it is not this session's.
#[test]
fn a_save_moves_aside_a_world_it_does_not_know() {
    let root = root("unknown");
    let dir = root.join("world");
    let old: Vec<Vec<u8>> = old_world(&dir).into_values().collect();

    let mut s = server();
    assert_eq!(s.save_to(&dir), Some(dir.clone()));
    let kept: Vec<Vec<u8>> = files(&root.join("world-unloaded-1"))
        .into_values()
        .collect();
    assert!(kept == old, "the old world is not where it was moved to");
    assert!(
        server().load_from(&dir),
        "the fresh world is not in its folder"
    );

    // A world whose level.ron is gone is one too.
    std::fs::remove_file(dir.join("level.ron")).expect("removed");
    assert_eq!(server().save_to(&dir), Some(dir.clone()));
    assert!(root.join("world-unloaded-2").is_dir());
    let _ = std::fs::remove_dir_all(&root);
}

/// A world that was loaded, or written before, is saved where it was, and
/// nothing is moved, whichever way its folder is written.
#[test]
fn a_world_of_this_session_is_saved_where_it_was() {
    let root = root("own");
    let dir = root.join("world");
    let mut s = server();
    for _ in 0..2 {
        assert_eq!(s.save_to(&dir), Some(dir.clone()));
    }
    let mut again = server();
    assert!(again.load_from(&root.join(".").join("world")));
    assert_eq!(again.save_to(&dir).as_deref().map(files), Some(files(&dir)));
    let left: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().collect();
    assert_eq!(left.len(), 1, "something was moved: {left:?}");
    let _ = std::fs::remove_dir_all(&root);
}

/// **A world that is loaded, and one that is made anew, has the biomes of the world
/// the server was made over**: a save's edits stand against the blocks its own world
/// was made with.
#[test]
fn a_loaded_world_and_a_new_one_keep_the_biomes() {
    let root = root("biomes");
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let blocks = cubara_server::assets::load_block_registry();
    let surfaces = cubara_world::biome::Surfaces::load(&assets, &blocks).expect("surfaces");
    let surfaces = std::sync::Arc::new(surfaces);
    for has_biomes in [true, false] {
        let made = || {
            let world = World::new();
            let world = if has_biomes {
                world.with_biomes(surfaces.clone())
            } else {
                world
            };
            let mut s = Server::over(world);
            s.open(Path::new("cubara-nonexistent-save-home"));
            s
        };
        let dir = root.join(has_biomes.to_string());
        assert!(made().save_to(&dir).is_some());
        let mut s = made();
        assert!(s.load_from(&dir));
        assert_eq!(
            s.world.worldgen().surfaces().is_some(),
            has_biomes,
            "loaded"
        );
        s.new_world(5);
        assert_eq!(
            s.world.worldgen().surfaces().is_some(),
            has_biomes,
            "made anew"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
