//! Scratch: runs `zz_cost` of several commits in turns, twice, on the machine this runs on.
//!   zz_turns <chunks|patches|all> <rounds> <label=commit or here>...
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(dir: &Path, program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).current_dir(dir).env_remove("CARGO_TARGET_DIR").output().expect(program);
    if !out.status.success() {
        println!("{program} {args:?}: {}\n{}", out.status, String::from_utf8_lossy(&out.stderr));
    }
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (what, rounds) = (a[0].as_str(), a[1].parse::<usize>().unwrap());
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let tool = here.join("crates/world/examples/zz_cost.rs");
    let mut all: Vec<(String, PathBuf)> = Vec::new();
    for (label, commit) in a[2..].iter().map(|l| l.split_once('=').unwrap()) {
        let dir = if commit == "here" {
            here.clone()
        } else {
            let dir = here.join("..").join(format!("turn-{label}"));
            run(&here, "git", &["fetch", "-q", "--depth", "1", "origin", commit]);
            run(&here, "git", &["worktree", "add", "-f", "--detach", dir.to_str().unwrap(), commit]);
            std::fs::copy(&tool, dir.join("crates/world/examples/zz_cost.rs")).unwrap();
            dir
        };
        let since = std::time::Instant::now();
        run(&dir, "cargo", &["build", "--release", "-q", "-p", "cubara-world", "--example", "zz_cost"]);
        let bin = dir.join("target/release/examples/zz_cost");
        println!("{label}: {} built {} in {:?}", run(&dir, "git", &["log", "--oneline", "-1"]).trim(), bin.exists(), since.elapsed());
        all.push((label.to_string(), bin));
    }
    for round in 0..rounds {
        for (label, bin) in &all {
            // (It prints as it goes: a run that is cut off keeps what it has measured.)
            let mut one = Command::new(bin);
            let done = one.args([&format!("{label}.{round}"), what]).current_dir(&here).status();
            println!("{label}.{round}: {done:?}");
        }
    }
}
