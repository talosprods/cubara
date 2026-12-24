//! What Cmd+Q does to a world: the real game in a window, asked to quit the
//! way the menu's Quit asks it.
//!
//! It opens a window, so it runs on a build machine only (`CI` set), never in
//! the face of somebody working at a desk.
#![cfg(target_os = "macos")]

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn quitting_from_the_menu_keeps_the_world() {
    if std::env::var_os("CI").is_none() {
        eprintln!("skipped: opens a window, set CI to run it");
        return;
    }
    let dir = std::env::temp_dir().join("cubara-quit-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (world, log) = (dir.join("world"), dir.join("log.txt"));
    let out = std::fs::File::create(&log).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut game = Command::new(env!("CARGO_BIN_EXE_cubara"))
        .args(["--no-tune", "--world"])
        .arg(&world)
        .current_dir(root)
        .env("RUST_LOG", "info")
        .stdin(Stdio::null())
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        .spawn()
        .unwrap();
    let said = || std::fs::read_to_string(&log).unwrap_or_default();
    let started = Instant::now();
    while !said().contains("frame cap") {
        if let Some(status) = game.try_wait().unwrap() {
            panic!("the game ended by itself, {status}:\n{}", said());
        }
        if started.elapsed() > Duration::from_secs(120) {
            let _ = game.kill();
            panic!("no window after two minutes:\n{}", said());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    // It plays for a moment.
    std::thread::sleep(Duration::from_secs(3));
    let script = format!(
        "ObjC.import('AppKit'); \
         var a = $.NSRunningApplication.runningApplicationWithProcessIdentifier({}); \
         a.isNil() ? 'no such app' : 'terminate: ' + a.terminate",
        game.id()
    );
    let answer = Command::new("osascript")
        .args(["-l", "JavaScript", "-e", &script])
        .output()
        .unwrap();
    let asked = Instant::now();
    while game.try_wait().unwrap().is_none() {
        if asked.elapsed() > Duration::from_secs(40) {
            let _ = game.kill();
            let _ = game.wait();
            panic!("still running after Quit, {answer:?}:\n{}", said());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let saved = world.join("level.ron").exists();
    assert!(saved, "Quit lost the world, {answer:?}:\n{}", said());
    let _ = std::fs::remove_dir_all(&dir);
}
