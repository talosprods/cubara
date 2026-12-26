//! What a structure looks like — loaded from `assets/structures/*.ron`.
//!
//! **Shape only.** *Where* a structure goes is
//! `docs/PHASE1_ARCHITECTURE.md` §8.4's structure pass, which is code in
//! `cubara_world::worldgen` and stays there: placement has to be a pure
//! function of `(seed, coord)` with a declared radius, and that is an
//! algorithm, not a number. This file is the part that can be retuned without
//! a recompile (`REQUIREMENTS.md` #3).
//!
//! Loaded here rather than in `cubara-world` because this is where the RON
//! machinery already lives, next to blocks, items and recipes — `cubara-world`
//! has no serde dependency and should not grow one to parse a second copy of
//! the same thing.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

use crate::crowns::{CrownDef, Crowns, Species};

/// A canopy: which block, and how far it reaches from the trunk.
#[derive(Debug, Clone, Deserialize)]
pub struct CanopyDef {
    pub block: String,
    pub radius: i32,
    /// The crowns the trees of a wood have (`docs/BIOMES.md` §7.5). Absent: every tree
    /// has the one crown of [`tree_part_at`](crate::tree_part_at).
    #[serde(default)]
    pub crowns: Vec<CrownDef>,
    /// The hundredths of its leaves' colour a far wood of them shows. A square of a far
    /// wood lies in the open light; a crown near by that shades itself, as a spruce's
    /// skirts do, is darker than its leaves. Chosen, not derived. PROVISIONAL.
    #[serde(default = "full_colour")]
    pub far_colour: u32,
}

fn full_colour() -> u32 {
    100
}

/// One structure, as authored.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename = "Structure")]
pub struct StructureDef {
    pub name: String,
    pub trunk: TrunkDef,
    pub canopy: CanopyDef,
    /// The blocks a structure will grow on, by name, one to [`MOST_GROUNDS`] of
    /// them. Nothing grows on anything else, which is what keeps trees off stone
    /// and out of caves.
    pub grows_on: Vec<String>,
    /// **One in N chunk columns** carries one of these.
    ///
    /// An integer, not a float, deliberately: placement must be bit-identical
    /// across platforms (§8.5), and an integer comparison is the cheapest way
    /// to guarantee that. Lower is denser.
    pub density: u32,
    /// How many leaves away from a trunk a leaf may be and still hold
    /// (`docs/SEASONS.md` §8.4). Absent: [`DEFAULT_LEAF_REACH`]. A species with
    /// a wide crown names a longer one; a test holds every shipped tree
    /// together.
    #[serde(default = "default_leaf_reach")]
    pub leaf_reach: u32,
}

impl StructureDef {
    /// The kind of tree it is among those of a wood.
    pub fn species(&self) -> Species<'_> {
        Species {
            width: self.trunk.width,
            crowns: &self.canopy.crowns,
        }
    }
}

/// The oak of a wood (`docs/BIOMES.md` §7.5), until the biomes go on and every
/// oak is this one.
pub const FOREST_OAK: &str = "cubara:forest_oak";

/// The most blocks a structure's `grows_on` may name: a job carries them by value.
pub const MOST_GROUNDS: usize = 12;

/// The reach of a leaf, in leaves, when a structure's file says nothing.
pub const DEFAULT_LEAF_REACH: u32 = 6;

fn default_leaf_reach() -> u32 {
    DEFAULT_LEAF_REACH
}

/// A trunk: which block, and how tall it may grow.
#[derive(Debug, Clone, Deserialize)]
pub struct TrunkDef {
    pub block: String,
    /// Inclusive `(min, max)`, resolved from the same hash that chose the
    /// tree's position — so a tree's size is as reproducible as its location.
    pub height: (i32, i32),
    /// How wide it is, in blocks: two for a giant, whose trunk is four logs.
    #[serde(default = "one_log")]
    pub width: i32,
    /// The block of its boughs and roots ([`CrownDef::boughs`]), which show bark on every
    /// side. Absent: the trunk's.
    #[serde(default)]
    pub bough: Option<String>,
}

fn one_log() -> i32 {
    1
}

#[derive(Debug)]
pub enum StructureError {
    Io {
        file: PathBuf,
        error: std::io::Error,
    },
    Parse {
        file: PathBuf,
        error: ron::error::SpannedError,
    },
    DuplicateName {
        name: String,
        first: PathBuf,
        second: PathBuf,
    },
    /// `density: 0` would mean "every column", which is not a forest, it is a
    /// solid block of wood.
    ZeroDensity { name: String, file: PathBuf },
    /// A height range that cannot produce a tree.
    BadHeight {
        name: String,
        height: (i32, i32),
        file: PathBuf,
    },
    /// No ground, or more than [`MOST_GROUNDS`].
    BadGrounds {
        name: String,
        count: usize,
        file: PathBuf,
    },
}

impl fmt::Display for StructureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StructureError::Io { file, error } => write!(f, "{}: {error}", file.display()),
            StructureError::Parse { file, error } => write!(f, "{}: {error}", file.display()),
            StructureError::DuplicateName {
                name,
                first,
                second,
            } => write!(
                f,
                "duplicate structure {name:?}: {} and {}",
                first.display(),
                second.display()
            ),
            StructureError::ZeroDensity { name, file } => write!(
                f,
                "{}: structure {name:?} has density 0, which would put one in every \
                 chunk column",
                file.display()
            ),
            StructureError::BadHeight { name, height, file } => write!(
                f,
                "{}: structure {name:?} has height {height:?}; both must be positive \
                 and min must not exceed max",
                file.display()
            ),
            StructureError::BadGrounds { name, count, file } => write!(
                f,
                "{}: structure {name:?} grows on {count} blocks; it names one to \
                 {MOST_GROUNDS}",
                file.display()
            ),
        }
    }
}

impl std::error::Error for StructureError {}

/// Every structure that exists, by name.
#[derive(Debug, Default)]
pub struct StructureRegistry {
    by_name: HashMap<String, StructureDef>,
    /// The crowns of its woods ([`in_a_wood`](Self::in_a_wood)), and the name of each kind
    /// of tree they are of, by [`Crown::kind`](crate::Crown::kind).
    woods: Option<Arc<Crowns>>,
    kinds: Vec<String>,
}

impl StructureRegistry {
    pub fn load(dir: &Path) -> Result<Self, StructureError> {
        let read_dir = std::fs::read_dir(dir).map_err(|error| StructureError::Io {
            file: dir.to_path_buf(),
            error,
        })?;

        let mut defs = Vec::new();
        for entry in read_dir {
            let entry = entry.map_err(|error| StructureError::Io {
                file: dir.to_path_buf(),
                error,
            })?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("ron") {
                continue;
            }
            let text = std::fs::read_to_string(&path).map_err(|error| StructureError::Io {
                file: path.clone(),
                error,
            })?;
            let def: StructureDef =
                ron::from_str(&text).map_err(|error| StructureError::Parse {
                    file: path.clone(),
                    error,
                })?;
            defs.push((path, def));
        }
        Self::from_defs(defs)
    }

    pub fn from_defs(defs: Vec<(PathBuf, StructureDef)>) -> Result<Self, StructureError> {
        let mut by_name: HashMap<String, StructureDef> = HashMap::new();
        let mut files: HashMap<String, PathBuf> = HashMap::new();

        for (file, def) in defs {
            if def.density == 0 {
                return Err(StructureError::ZeroDensity {
                    name: def.name,
                    file,
                });
            }
            let (lo, hi) = def.trunk.height;
            if lo <= 0 || hi < lo {
                return Err(StructureError::BadHeight {
                    name: def.name,
                    height: (lo, hi),
                    file,
                });
            }
            if !(1..=MOST_GROUNDS).contains(&def.grows_on.len()) {
                return Err(StructureError::BadGrounds {
                    name: def.name,
                    count: def.grows_on.len(),
                    file,
                });
            }
            if let Some(first) = files.get(&def.name) {
                return Err(StructureError::DuplicateName {
                    name: def.name,
                    first: first.clone(),
                    second: file,
                });
            }
            files.insert(def.name.clone(), file);
            by_name.insert(def.name.clone(), def);
        }
        Ok(Self {
            by_name,
            woods: None,
            kinds: Vec::new(),
        })
    }

    pub fn get(&self, name: &str) -> Option<&StructureDef> {
        self.by_name.get(name)
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    /// These structures for a world of woods: its oak is the larger one of the woods
    /// ([`FOREST_OAK`]), under the oak's own name. So whoever draws "the oak" draws the
    /// one that grows there. Every other structure with crowns is a kind of tree beside
    /// it: the oak first, the rest by name.
    pub fn in_a_wood(mut self) -> Self {
        let Some(mut oak) = self.by_name.remove(FOREST_OAK) else {
            return self;
        };
        oak.name = "cubara:oak".to_string();
        let own = oak.name.clone();
        self.by_name.insert(own.clone(), oak);
        let others = self.by_name.values().filter(|def| def.name != own);
        let others = others.filter(|def| !def.canopy.crowns.is_empty());
        let mut kinds: Vec<String> = others.map(|def| def.name.clone()).collect();
        kinds.sort_unstable();
        kinds.insert(0, own);
        let species: Vec<_> = kinds.iter().map(|k| self.by_name[k].species()).collect();
        self.woods = Crowns::of(&species).map(Arc::new);
        self.kinds = kinds;
        self
    }

    /// The kinds of tree of a world of woods, each its structure, in the order of
    /// [`Crown::kind`](crate::Crown::kind); none for any other world.
    pub fn kinds(&self) -> impl Iterator<Item = &StructureDef> {
        self.kinds.iter().map(|name| &self.by_name[name])
    }

    /// The crowns of the trees of a world of woods; `None` for any other.
    pub fn woods(&self) -> Option<&Arc<Crowns>> {
        self.woods.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(name: &str, density: u32, height: (i32, i32)) -> (PathBuf, StructureDef) {
        (
            PathBuf::from(format!("{name}.ron")),
            StructureDef {
                name: name.to_string(),
                trunk: TrunkDef {
                    block: "cubara:oak_log".to_string(),
                    height,
                    width: 1,
                    bough: None,
                },
                canopy: CanopyDef {
                    block: "cubara:oak_leaves".to_string(),
                    radius: 2,
                    crowns: Vec::new(),
                    far_colour: 100,
                },
                grows_on: vec!["cubara:grass".to_string()],
                density,
                leaf_reach: DEFAULT_LEAF_REACH,
            },
        )
    }

    #[test]
    fn the_shipped_oak_loads_and_is_shaped_like_a_tree() {
        // Loads the real assets/structures/, not a fixture: a data file that
        // parses in a test but not in the game is the failure worth catching.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/structures");
        let r = StructureRegistry::load(&dir).expect("assets/structures must load");
        let oak = r.get("cubara:oak").expect("cubara:oak is defined");

        assert_eq!(oak.trunk.block, "cubara:oak_log");
        assert_eq!(oak.canopy.block, "cubara:oak_leaves");
        assert!(oak.grows_on.iter().any(|b| b == "cubara:grass"));
        assert!(oak.canopy.radius >= 1, "a canopy of nothing is not a tree");
        assert!(
            oak.trunk.height.0 > oak.canopy.radius,
            "the trunk must be taller than the canopy is wide, or the leaves \
             sit on the ground"
        );
    }

    /// The oak of a wood says of itself what its crowns are: how high and how far it
    /// reaches is asked of the structure too (`WorldGen::highest_generated_over`).
    #[test]
    fn the_oak_of_a_wood_is_as_large_as_its_crowns() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/structures");
        let r = StructureRegistry::load(&dir).expect("assets/structures must load");
        assert!(r.woods().is_none(), "the game has no woods yet");
        let r = r.in_a_wood();
        let (oak, crowns) = (r.get("cubara:oak").expect("an oak"), r.woods());
        let crowns = crowns.expect("the crowns of a wood");
        let (trunks, reach, _) = crowns.bounds_of(0);
        assert_eq!((oak.trunk.height, oak.canopy.radius), (trunks, reach));
    }

    #[test]
    fn a_density_of_zero_is_rejected() {
        // Would put a tree in every chunk column -- not a forest, a solid
        // block of wood, and the kind of typo that is obvious in play and
        // invisible in review.
        let err = StructureRegistry::from_defs(vec![def("cubara:oak", 0, (4, 6))])
            .expect_err("density 0 must not load");
        assert!(matches!(err, StructureError::ZeroDensity { .. }), "{err}");
    }

    #[test]
    fn a_tree_names_one_to_twelve_grounds() {
        for (count, loads) in [(0, false), (1, true), (12, true), (13, false)] {
            let mut oak = def("cubara:oak", 12, (4, 6));
            oak.1.grows_on = vec!["cubara:grass".to_string(); count];
            let got = StructureRegistry::from_defs(vec![oak]);
            assert_eq!(got.is_ok(), loads, "{count} grounds");
        }
    }

    #[test]
    fn impossible_heights_are_rejected() {
        for height in [(0, 4), (-1, 3), (6, 4)] {
            let r = StructureRegistry::from_defs(vec![def("cubara:oak", 12, height)]);
            assert!(r.is_err(), "height {height:?} should not load");
        }
    }
}
