//! Which biomes there are, loaded from `assets/biomes/*.ron`
//! (`docs/BIOMES.md` §7).
//!
//! A biome is data: a point in (temperature, humidity) or one of the two places
//! where no tree grows, what the ground wears there, and which trees stand. A
//! new biome is a new file and nothing else. *Which* column is which biome is
//! `cubara_world`'s to work out; no name of a biome stands in any code.
//!
//! Loaded here for the reason [`ore`](crate::ore) is: this is where the RON
//! machinery lives.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::block::BlockId;
use crate::registry::BlockRegistry;
use crate::structure::StructureRegistry;

/// How many biomes there may be: a column's ground is named in 5 bits of a far
/// face (BIOMES.md §10).
pub const MAX_BIOMES: usize = 32;
/// The temperatures a point may have, centi-°C (chosen: well past the world's).
const T_RANGE: std::ops::RangeInclusive<i32> = -5_000..=5_000;
/// The wetness a point may have, per-mille: the air's 1,000 and what water adds.
const WET_RANGE: std::ops::RangeInclusive<i32> = 0..=2_000;
/// How deep the ground under the top may go, in blocks (BIOMES.md §7.1).
const SUB_DEPTH: std::ops::RangeInclusive<u8> = 1..=5;

/// Where a biome lies in the climate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum BiomePoint {
    /// Taken by the columns nearest to it: centi-°C at the column's height, and
    /// wetness per-mille.
    Climate { t: i32, wet: i32 },
    /// Where no tree grows, but would at this place at the sea's level.
    AboveTheTrees,
    /// Where no tree grows, not even at the sea's level.
    TooColdForTrees,
}

/// A biome as written in its file.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename = "Biome", deny_unknown_fields)]
pub struct BiomeDef {
    pub name: String,
    pub at: BiomePoint,
    pub ground: GroundDef,
    pub patch: Option<PatchDef>,
    /// How much of the ground is a shallow pool, per-mille: the heart of its patches,
    /// which have to be the larger.
    #[serde(default)]
    pub pools: u32,
    /// The ground under water.
    pub bed: String,
    pub trees: TreesDef,
    /// What stands instead where water beside a place has made its ground another land's
    /// (BIOMES.md §9.2): `share` at the edge of the water, and `groves` of the 1,000 more by
    /// a pond or a lake. Without it the trees are those of the land it has become.
    #[serde(default)]
    pub by_water: Option<TreesDef>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundDef {
    pub top: String,
    pub sub: String,
    pub sub_depth: u8,
}

/// Patches of another block on top, `share` of the ground in per-mille.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchDef {
    pub block: String,
    pub share: u32,
}

/// `share` of the 1,000 squares of 8 x 8 blocks hold a tree, and which kind
/// goes by the weights of `mix` (BIOMES.md §8.1). Open land may have `groves` as well: so
/// many more of the 1,000 in the middle of each.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreesDef {
    pub share: u32,
    #[serde(default)]
    pub groves: u32,
    pub mix: Vec<(String, u32)>,
}

/// One biome, its blocks looked up.
#[derive(Debug, Clone)]
pub struct Biome {
    pub name: String,
    pub at: BiomePoint,
    pub top: BlockId,
    pub sub: BlockId,
    pub sub_depth: u8,
    /// The patch's block and its share in per-mille.
    pub patch: Option<(BlockId, u32)>,
    /// How much of the ground is a pool, a block deep, in the heart of the patches; per-mille.
    pub pools: u32,
    pub bed: BlockId,
    pub trees: TreesDef,
    pub by_water: Option<TreesDef>,
}

#[derive(Debug)]
pub enum BiomeError {
    Io {
        file: PathBuf,
        error: std::io::Error,
    },
    Parse {
        file: PathBuf,
        error: ron::error::SpannedError,
    },
    /// The file says something that cannot be: which biome, and what.
    Nonsense {
        file: PathBuf,
        name: String,
        what: String,
    },
    /// The files together say something that cannot be.
    Set(String),
}

impl fmt::Display for BiomeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { file, error } => write!(f, "{}: {error}", file.display()),
            Self::Parse { file, error } => write!(f, "{}: {error}", file.display()),
            Self::Nonsense { file, name, what } => {
                write!(f, "{}: biome {name}: {what}", file.display())
            }
            Self::Set(what) => write!(f, "the biomes: {what}"),
        }
    }
}

impl std::error::Error for BiomeError {}

/// The rules that go before the biome (`assets/worldgen/surfaces.ron`,
/// BIOMES.md §7.2), as written.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename = "Surfaces", deny_unknown_fields)]
pub struct SurfaceRulesDef {
    pub beach: BeachDef,
    /// The deepest sea whose bed is the beach's ground, in blocks.
    pub shallows: i32,
    /// The step to a neighbour that bares the rock, in blocks.
    pub rock_step: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeachDef {
    /// Blocks above the sea's level the beach still reaches.
    pub above: i32,
    /// Blocks from the coast it reaches inland.
    pub inland: i32,
    pub sand: String,
    pub gravel: String,
    /// Under this annual mean, centi-°C, the beach is gravel.
    pub gravel_under: i32,
    pub depth: u8,
    /// Biomes whose shore is their own ground.
    pub never: Vec<String>,
}

/// [`SurfaceRulesDef`] with its blocks looked up.
#[derive(Debug, Clone)]
pub struct SurfaceRules {
    pub beach_above: i32,
    pub beach_inland: i32,
    pub sand: BlockId,
    pub gravel: BlockId,
    pub gravel_under: i32,
    pub beach_depth: u8,
    pub beach_never: Vec<String>,
    pub shallows: i32,
    pub rock_step: i32,
}

impl SurfaceRules {
    pub fn load(file: &Path, blocks: &BlockRegistry) -> Result<Self, BiomeError> {
        let text = std::fs::read_to_string(file).map_err(|error| BiomeError::Io {
            file: file.to_path_buf(),
            error,
        })?;
        let def: SurfaceRulesDef = ron::from_str(&text).map_err(|error| BiomeError::Parse {
            file: file.to_path_buf(),
            error,
        })?;
        Self::from_def(&def, blocks).map_err(|what| BiomeError::Nonsense {
            file: file.to_path_buf(),
            name: "surfaces".into(),
            what,
        })
    }

    pub fn from_def(def: &SurfaceRulesDef, blocks: &BlockRegistry) -> Result<Self, String> {
        let block = |name: &str| {
            blocks
                .id_of(name)
                .ok_or_else(|| format!("there is no block {name}"))
        };
        if !SUB_DEPTH.contains(&def.beach.depth) {
            return Err(format!("a beach {} deep", def.beach.depth));
        }
        if def.rock_step < 1 {
            return Err("every column would be rock".into());
        }
        Ok(Self {
            beach_above: def.beach.above,
            beach_inland: def.beach.inland,
            sand: block(&def.beach.sand)?,
            gravel: block(&def.beach.gravel)?,
            gravel_under: def.beach.gravel_under,
            beach_depth: def.beach.depth,
            beach_never: def.beach.never.clone(),
            shallows: def.shallows,
            rock_step: def.rock_step,
        })
    }
}

/// The biomes, **in the order of their names**: the index is the biome's id.
#[derive(Debug, Clone)]
pub struct BiomeRegistry {
    biomes: Vec<Biome>,
}

impl BiomeRegistry {
    pub fn load(
        dir: &Path,
        blocks: &BlockRegistry,
        trees: &StructureRegistry,
    ) -> Result<Self, BiomeError> {
        let io = |error| BiomeError::Io {
            file: dir.to_path_buf(),
            error,
        };
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(io)? {
            let path = entry.map_err(io)?.path();
            if path.extension().and_then(|e| e.to_str()) == Some("ron") {
                files.push(path);
            }
        }
        // The first fault named is the same on every machine.
        files.sort();
        let mut defs = Vec::with_capacity(files.len());
        for path in files {
            let text = std::fs::read_to_string(&path).map_err(|error| BiomeError::Io {
                file: path.clone(),
                error,
            })?;
            let def: BiomeDef = ron::from_str(&text).map_err(|error| BiomeError::Parse {
                file: path.clone(),
                error,
            })?;
            defs.push((path, def));
        }
        Self::from_defs(defs, blocks, trees)
    }

    pub fn from_defs(
        defs: Vec<(PathBuf, BiomeDef)>,
        blocks: &BlockRegistry,
        trees: &StructureRegistry,
    ) -> Result<Self, BiomeError> {
        let mut by_name: BTreeMap<String, Biome> = BTreeMap::new();
        for (file, def) in defs {
            let nonsense = |what: String| BiomeError::Nonsense {
                file: file.clone(),
                name: def.name.clone(),
                what,
            };
            let block = |name: &str| {
                blocks
                    .id_of(name)
                    .ok_or_else(|| nonsense(format!("there is no block {name}")))
            };
            if let BiomePoint::Climate { t, wet } = def.at {
                if !T_RANGE.contains(&t) || !WET_RANGE.contains(&wet) {
                    return Err(nonsense(format!("no climate has t {t} and wet {wet}")));
                }
            }
            if !SUB_DEPTH.contains(&def.ground.sub_depth) {
                return Err(nonsense(format!(
                    "sub_depth {} is not between {} and {}",
                    def.ground.sub_depth,
                    SUB_DEPTH.start(),
                    SUB_DEPTH.end()
                )));
            }
            for stand in [Some(&def.trees), def.by_water.as_ref()]
                .into_iter()
                .flatten()
            {
                let most = stand.share.max(stand.groves);
                if most > 1000 {
                    return Err(nonsense(format!(
                        "{most} of 1,000 squares cannot hold a tree"
                    )));
                }
                if most > 0 && stand.mix.is_empty() {
                    return Err(nonsense("trees stand, but none is named".into()));
                }
                for (tree, weight) in &stand.mix {
                    if trees.get(tree).is_none() {
                        return Err(nonsense(format!("there is no tree {tree}")));
                    }
                    if *weight == 0 {
                        return Err(nonsense(format!("{tree} has weight 0")));
                    }
                }
            }
            let patch = match &def.patch {
                Some(p) if p.share == 0 || p.share >= 1000 => {
                    return Err(nonsense(format!(
                        "a patch of {} per mille is none, or all",
                        p.share
                    )));
                }
                Some(p) => Some((block(&p.block)?, p.share)),
                None => None,
            };
            if def.pools > 0 && patch.is_none_or(|(_, share)| def.pools >= share) {
                return Err(nonsense(format!(
                    "pools of {} per mille do not lie in its patches",
                    def.pools
                )));
            }
            let biome = Biome {
                name: def.name.clone(),
                at: def.at,
                top: block(&def.ground.top)?,
                sub: block(&def.ground.sub)?,
                sub_depth: def.ground.sub_depth,
                patch,
                pools: def.pools,
                bed: block(&def.bed)?,
                trees: def.trees.clone(),
                by_water: def.by_water.clone(),
            };
            if let Some(other) = by_name.values().find(|b| b.at == biome.at) {
                return Err(nonsense(format!(
                    "{} lies at the same point: one of the two would never be",
                    other.name
                )));
            }
            if by_name.insert(def.name.clone(), biome).is_some() {
                return Err(nonsense("two files give this name".into()));
            }
        }
        let biomes: Vec<Biome> = by_name.into_values().collect();
        let count = |at| biomes.iter().filter(|b| b.at == at).count();
        if count(BiomePoint::AboveTheTrees) != 1 || count(BiomePoint::TooColdForTrees) != 1 {
            return Err(BiomeError::Set(
                "one biome has to lie AboveTheTrees and one TooColdForTrees".into(),
            ));
        }
        if !biomes
            .iter()
            .any(|b| matches!(b.at, BiomePoint::Climate { .. }))
        {
            return Err(BiomeError::Set("no biome has a climate".into()));
        }
        if biomes.len() > MAX_BIOMES {
            return Err(BiomeError::Set(format!(
                "{} biomes, and there is room for {MAX_BIOMES}",
                biomes.len()
            )));
        }
        Ok(Self { biomes })
    }

    /// Every biome, by name; a biome's place here is its id.
    pub fn all(&self) -> &[Biome] {
        &self.biomes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
    }

    fn registries() -> (BlockRegistry, StructureRegistry) {
        (
            BlockRegistry::load(&assets().join("blocks")).expect("assets/blocks"),
            StructureRegistry::load(&assets().join("structures")).expect("assets/structures"),
        )
    }

    const GOOD: &str = r#"Biome(
        name: "cubara:x",
        at: Climate(t: 100, wet: 200),
        ground: (top: "cubara:grass", sub: "cubara:soil", sub_depth: 3),
        patch: None,
        bed: "cubara:stone",
        trees: (share: 5, mix: [("cubara:oak", 1)]),
    )"#;

    /// `GOOD` under the two biomes every set needs, with `from` made into `to`.
    fn load(from: &str, to: &str) -> Result<BiomeRegistry, BiomeError> {
        assert!(GOOD.contains(from), "{from:?} is not in the file");
        let (blocks, trees) = registries();
        let ends = ["AboveTheTrees", "TooColdForTrees"].map(|at| {
            GOOD.replace("cubara:x", &format!("cubara:{at}"))
                .replace("Climate(t: 100, wet: 200)", at)
        });
        let defs = [GOOD.replacen(from, to, 1)]
            .into_iter()
            .chain(ends)
            .map(|text| (PathBuf::from("x.ron"), ron::from_str(&text).unwrap()))
            .collect();
        BiomeRegistry::from_defs(defs, &blocks, &trees)
    }

    #[test]
    fn the_games_biomes_load_in_the_order_of_their_names() {
        let (blocks, trees) = registries();
        let biomes = BiomeRegistry::load(&assets().join("biomes"), &blocks, &trees).unwrap();
        let names: Vec<&str> = biomes.all().iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names.len(), 10, "{names:?}");
        assert!(names.windows(2).all(|w| w[0] < w[1]), "{names:?}");
    }

    /// **A ground for every land** (`docs/BIOMES.md` §7.4): no two wear the same top. But
    /// the swamp wears the grassland's, and has its mud.
    #[test]
    fn no_two_lands_wear_the_same_ground() {
        let (blocks, trees) = registries();
        let biomes = BiomeRegistry::load(&assets().join("biomes"), &blocks, &trees).unwrap();
        let clean = biomes.all().iter().filter(|b| b.name != "cubara:swamp");
        let tops: std::collections::BTreeSet<_> = clean.map(|b| b.top.0).collect();
        assert_eq!(tops.len(), 9, "two lands share a ground");
        let swamp = biomes.all().iter().find(|b| b.name == "cubara:swamp");
        let swamp = swamp.expect("the swamp");
        assert_eq!(
            blocks.name_of(swamp.sub),
            Some("cubara:mud"),
            "under its turf"
        );
    }

    /// **A sapling goes on every land's turf**: a land whose top is another block than what
    /// lies under it, and the oak's `grows_on` names that top.
    #[test]
    fn the_oak_grows_on_every_lands_turf() {
        let (blocks, trees) = registries();
        let biomes = BiomeRegistry::load(&assets().join("biomes"), &blocks, &trees).unwrap();
        let oak = trees.get("cubara:oak").expect("the oak");
        for land in biomes.all().iter().filter(|b| b.top != b.sub) {
            let top = blocks.name_of(land.top).expect("a block");
            assert!(oak.grows_on.iter().any(|g| g == top), "{}", land.name);
        }
        for name in &oak.grows_on {
            assert!(blocks.id_of(name).is_some(), "no block {name}");
        }
    }

    /// **A tree that grows on a land's ground grows on its patches of turf too** (the
    /// heath, the flowers, the moss): else a wood had holes in the shape of its patches.
    #[test]
    fn a_tree_of_a_lands_ground_grows_on_its_turf_patches() {
        let (blocks, trees) = registries();
        let biomes = BiomeRegistry::load(&assets().join("biomes"), &blocks, &trees).unwrap();
        let turf = |b| {
            blocks.texture_for_face(b, crate::Face::PosY)
                != blocks.texture_for_face(b, crate::Face::NegY)
        };
        let mut asked = 0;
        for file in std::fs::read_dir(assets().join("structures")).unwrap() {
            let file = file.unwrap().path();
            let stem = file.file_stem().unwrap().to_str().unwrap();
            let tree = trees.get(&format!("cubara:{stem}")).expect("its structure");
            let grows = |b| {
                let name = blocks.name_of(b).expect("a block");
                tree.grows_on.iter().any(|g| g == name)
            };
            for land in biomes.all() {
                let patch = land.patch.map(|(block, _)| block).filter(|&b| turf(b));
                if let Some(patch) = patch.filter(|_| grows(land.top)) {
                    asked += 1;
                    assert!(grows(patch), "{stem} in {}", land.name);
                }
            }
        }
        assert!(asked > 6, "{asked}");
    }

    #[test]
    fn a_file_that_says_nonsense_is_refused_by_name() {
        assert!(load("cubara:x", "cubara:x").is_ok());
        for (from, to, says) in [
            ("cubara:grass", "cubara:butter", "no block cubara:butter"),
            ("cubara:stone", "cubara:butter", "no block cubara:butter"),
            ("t: 100", "t: 90000", "no climate"),
            ("wet: 200", "wet: -1", "no climate"),
            ("sub_depth: 3", "sub_depth: 9", "sub_depth 9"),
            ("share: 5", "share: 1001", "1001"),
            ("[(\"cubara:oak\", 1)]", "[]", "none is named"),
            ("cubara:oak", "cubara:palm", "no tree cubara:palm"),
            (", 1)]", ", 0)]", "weight 0"),
            (
                "patch: None",
                "patch: Some((block: \"cubara:soil\", share: 1000))",
                "1000 per mille",
            ),
            ("patch: None", "patch: None, pools: 100", "pools of 100"),
            (
                "patch: None",
                "patch: None, by_water: Some((share: 5, mix: [(\"cubara:palm\", 1)]))",
                "no tree cubara:palm",
            ),
        ] {
            let error = load(from, to).expect_err(to).to_string();
            assert!(
                error.contains("cubara:x") && error.contains(says),
                "{to}: {error}"
            );
        }
        let error = load("Climate(t: 100, wet: 200)", "AboveTheTrees")
            .expect_err("two above the trees")
            .to_string();
        assert!(error.contains("same point"), "{error}");
    }
}
