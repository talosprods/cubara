//! Which folder a world is saved in: **never one that holds a world this
//! session has neither loaded nor written.**
//!
//! A save of another version cannot be loaded. The game starts a fresh world
//! then, and saves it in the same folder when it closes, so the old one has to
//! be out of the way by then. Moving it can fail: on Windows one open file in
//! the folder is enough.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The folders this session may write a world into.
#[derive(Debug, Default)]
pub(crate) struct Homes {
    /// Where the world meant for a folder really goes: that folder, or the one
    /// beside it when something else could not be moved out of it.
    of: BTreeMap<PathBuf, PathBuf>,
}

impl Homes {
    /// The world in `dir` was loaded: it is this session's to write.
    pub(crate) fn loaded(&mut self, dir: &Path) {
        self.of.insert(key(dir), dir.to_path_buf());
    }

    /// Where to write the world that belongs in `dir`. A world there that is not
    /// this session's is moved aside first. If that fails, the answer is a new
    /// folder beside it, and stays so for the rest of the session.
    pub(crate) fn of(&mut self, dir: &Path) -> PathBuf {
        if let Some(home) = self.of.get(&key(dir)) {
            return home.clone();
        }
        let home = if !holds_a_world(dir) {
            dir.to_path_buf()
        } else {
            match set_aside_as(dir, "unloaded") {
                Ok(kept) => {
                    log::error!(
                        "{} held a world that was never loaded: kept it as {}",
                        dir.display(),
                        kept.display()
                    );
                    dir.to_path_buf()
                }
                Err(e) => {
                    let beside = free_beside(dir, "new");
                    log::error!(
                        "{} holds a world that was never loaded and cannot be moved aside \
                         ({e}): this world is saved as {} instead",
                        dir.display(),
                        beside.display()
                    );
                    beside
                }
            }
        };
        self.of.insert(key(dir), home.clone());
        home
    }
}

/// The same folder by one name, however the caller wrote it.
fn key(dir: &Path) -> PathBuf {
    std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf())
}

/// Whether anything of a world is in `dir`, also if its `level.ron`, which is
/// written last, is not. A folder that cannot be read may hold one; a file under
/// that name is not one, and saving there fails by itself.
fn holds_a_world(dir: &Path) -> bool {
    dir.is_dir()
        && match std::fs::read_dir(dir) {
            Ok(mut entries) => entries.next().is_some(),
            Err(_) => true,
        }
}

/// The first free `<name>-<label>-<n>` beside `dir`.
fn free_beside(dir: &Path, label: &str) -> PathBuf {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "world".to_string());
    (1..)
        .map(|n| dir.with_file_name(format!("{name}-{label}-{n}")))
        .find(|p| !p.exists())
        .expect("some suffix is free")
}

/// Rename the save at `dir` to the first free `<name>-<label>-<n>` beside it,
/// and return where it went.
///
/// Never over anything: a name already taken, by a world kept earlier the
/// same way, moves on to the next `n`. A world someone played is only ever
/// moved, never written over or removed.
pub fn set_aside_as(dir: &Path, label: &str) -> std::io::Result<PathBuf> {
    let kept = free_beside(dir, label);
    std::fs::rename(dir, &kept)?;
    Ok(kept)
}
