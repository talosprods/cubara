//! The block registry: which blocks exist, and the runtime ids assigned to
//! them.
//!
//! Definitions are authored as *materials* — a texture set plus the shapes it
//! comes in (`docs/PHASE1_ARCHITECTURE.md` §3.2) — in RON files under
//! `assets/blocks/`. The registry expands each material's shapes into a flat
//! id space and assigns runtime [`BlockId`]s by sorting the expanded names
//! lexicographically, so the same definitions always produce the same ids on
//! every machine and every run (§3.4): **names are identity, numbers are
//! per-world**. `BlockId(0)` is always air, pinned regardless of sort order —
//! air isn't authored as a [`Material`] at all.
//!
//! This module knows nothing about the GPU (`ARCHITECTURE.md` Rule 4): it
//! resolves texture *names*, not array layers. `cubara-render` maps names to
//! layers when it builds the texture array (block 1.4) — that seam is what
//! keeps block definitions GPU-free.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::block::BlockId;
use crate::item::ToolKind;
use crate::light::MAX_LIGHT;
use crate::mesh::Face;

/// The physical shape a material comes in. A material with more (`Stair`,
/// `Slab`, …) would expand to one id per shape (§3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Shape {
    Full,
    /// Every form a fluid takes: one id for each [`FluidState`]
    /// (`docs/WATER_FLOW.md` §4.1). A state is a shape here because the two
    /// are one problem (§3.5): what flows lower is a lower block.
    Fluid,
    /// Two crossed pictures, not solid: a plant (`docs/SEASONS.md` §8.2). The
    /// terrain's mesher draws nothing for it; the props pass does
    /// (`cubara_render::props`). A material's one shape names the block, as
    /// `Full` does.
    Cross,
    /// A torch (`docs/LIGHT.md` §9.6): small, not solid, and on one face of
    /// the block that holds it. One id for each face it can be on
    /// ([`TORCH_FACES`]), so where it stands is what it is. The terrain's
    /// mesher draws nothing for it; it has a model of its own
    /// ([`crate::torch`]).
    Torch,
}

/// The faces of a block that a torch can be on, and how the name of the block
/// it is there ends: on top of the floor, which is the torch itself, and
/// against a wall, named for the way it leans. Never under a ceiling.
pub const TORCH_FACES: [(Face, &str); 5] = [
    (Face::PosY, ""),
    (Face::PosX, "_east"),
    (Face::NegX, "_west"),
    (Face::PosZ, "_south"),
    (Face::NegZ, "_north"),
];

/// One of the blocks a material and a shape become: its name, what it is of a
/// fluid, and the face a torch is on.
struct Form {
    name: String,
    fluid: Option<FluidState>,
    torch: Option<Face>,
}

impl Shape {
    /// The blocks this material+shape pair becomes. `Full`, a fluid's source
    /// and a torch on the floor are a material's base form, so they take the
    /// material's own name; the others append a suffix.
    fn expand(self, material_name: &str) -> Vec<Form> {
        let form = |name: String| Form {
            name,
            fluid: None,
            torch: None,
        };
        match self {
            Shape::Full | Shape::Cross => vec![form(material_name.to_string())],
            Shape::Fluid => FluidState::ALL
                .iter()
                .map(|&state| Form {
                    fluid: Some(state),
                    ..form(state.name_of(material_name))
                })
                .collect(),
            Shape::Torch => TORCH_FACES
                .iter()
                .map(|&(face, end)| Form {
                    torch: Some(face),
                    ..form(format!("{material_name}{end}"))
                })
                .collect(),
        }
    }
}

/// How far a fluid flows over level ground from what feeds it, in blocks: as
/// many flowing levels as there are.
pub const FLUID_REACH: u8 = 7;

/// What one cell of a fluid is (`docs/WATER_FLOW.md` §4.1; issue #345
/// decision 1). Which block it is follows from the fluid's name
/// ([`BlockRegistry::fluid_block`]), as names are what a block is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FluidState {
    /// It stands: what generation places, and what a player pours.
    Source,
    /// It moves, this many blocks from what feeds it: 1 to [`FLUID_REACH`],
    /// and 1 is the thickest.
    Flowing(u8),
    /// It moves, and there is more of it above.
    Falling,
}

impl FluidState {
    /// Every state: the source, the levels it flows in, and falling.
    pub const ALL: [FluidState; FLUID_REACH as usize + 2] = {
        let mut all = [FluidState::Source; FLUID_REACH as usize + 2];
        let mut level = 1;
        while level <= FLUID_REACH {
            all[level as usize] = FluidState::Flowing(level);
            level += 1;
        }
        all[level as usize] = FluidState::Falling;
        all
    };

    /// The name of the block that is `material` in this state.
    fn name_of(self, material: &str) -> String {
        match self {
            FluidState::Source => material.to_string(),
            FluidState::Flowing(level) => format!("{material}_flowing_{level}"),
            FluidState::Falling => format!("{material}_falling"),
        }
    }
}

/// Which texture each face of a block samples, by name — resolved to a
/// texture-array layer by `cubara-render`, not here (§3.2).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub enum Faces {
    /// Every face uses the same texture.
    All(String),
    /// Top, the four side faces, and bottom use different textures (e.g.
    /// grass: green top, dirt bottom, blended side).
    Sided {
        top: String,
        side: String,
        bottom: String,
    },
}

impl Faces {
    /// Every texture name this definition references. May repeat (e.g.
    /// `All`'s one name); callers that care about uniqueness dedupe.
    fn texture_names(&self) -> Vec<&str> {
        match self {
            Faces::All(name) => vec![name.as_str()],
            Faces::Sided { top, side, bottom } => {
                vec![top.as_str(), side.as_str(), bottom.as_str()]
            }
        }
    }

    /// The texture name for a specific face direction -- `PosY` is top,
    /// `NegY` is bottom, and the four horizontal directions are all "side".
    /// `All` materials ignore `face` entirely.
    fn texture_for(&self, face: Face) -> &str {
        match self {
            Faces::All(name) => name.as_str(),
            Faces::Sided { top, side, bottom } => match face {
                Face::PosY => top.as_str(),
                Face::NegY => bottom.as_str(),
                Face::PosX | Face::NegX | Face::PosZ | Face::NegZ => side.as_str(),
            },
        }
    }
}

/// One material definition, as authored in `assets/blocks/*.ron` — see the
/// module docs for the RON shape.
#[derive(Debug, Clone, Deserialize)]
pub struct Material {
    pub name: String,
    pub solid: bool,
    pub faces: Faces,
    pub shapes: Vec<Shape>,
    /// What breaking this yields (`PHASE2_ARCHITECTURE.md` §4). Absent means
    /// [`DropRule::SameName`] -- see that type for why the three states are
    /// named rather than `Option`.
    #[serde(default)]
    pub drops: DropRule,
    /// The tool tier needed to get anything out of this block: **0 hand,
    /// 1 wood, 2 stone, 3 iron** (§4). A lower tier still *breaks* the block;
    /// it just yields nothing.
    #[serde(default)]
    pub requires_tier: u8,
    /// How much work breaking this takes (`PHASE2_ARCHITECTURE.md` §4.3), against
    /// the held tool's speed: `ticks = ceil(hardness / speed)`.
    ///
    /// **Absent means unbreakable**, not instant -- `Some(0)` is instant. A
    /// block that forgot to declare hardness therefore becomes conspicuously
    /// unminable rather than silently free, which is the failure that gets
    /// noticed and fixed.
    #[serde(default)]
    pub hardness: Option<u32>,
    /// Which tool this block is for (`docs/ORES_AND_TOOLS.md` §4.2). Only a tool
    /// of that kind works at its own speed and tier here; absent means the
    /// block is for the hand, which no tool beats.
    #[serde(default)]
    pub tool: Option<ToolKind>,
    /// What this block is in a tree (`docs/SEASONS.md` §8.4). Absent: nothing.
    #[serde(default)]
    pub wood: Wood,
    /// The structure this block is the sapling of, by name (`cubara:oak`): it
    /// is planted on the ground that structure's `grows_on` names, with air
    /// above (`SEASONS.md` §8.2). Absent: not a sapling.
    #[serde(default)]
    pub sapling_of: Option<String>,
    /// What right-clicking this block does, if anything.
    #[serde(default)]
    pub interact: Interact,
    /// Which pass draws this block (block 3.1, issue #340 decision 1).
    /// Absent means [`RenderPass::Opaque`], so a block file written before
    /// water existed says what it always did.
    #[serde(default)]
    pub pass: RenderPass,
    /// What this block does to light (`docs/LIGHT.md` §4.1). Absent means
    /// [`LightPass::Opaque`] for a solid block and [`LightPass::Clear`] for
    /// one that is not.
    #[serde(default)]
    pub light: Option<LightPass>,
    /// The light this block gives, 0 to [`MAX_LIGHT`]. More is a load error.
    #[serde(default)]
    pub emits: u8,
}

impl Material {
    /// What it does to light, a block that says nothing of it included, and
    /// the light it gives.
    fn light(&self) -> (LightPass, u8) {
        let unsaid = if self.solid {
            LightPass::Opaque
        } else {
            LightPass::Clear
        };
        (self.light.unwrap_or(unsaid), self.emits)
    }
}

/// What a block does to the light that comes to it (`docs/LIGHT.md` §4.1).
///
/// `Dim` and `Clear` differ in one thing only: daylight falls from the sky
/// through clear blocks for nothing, and a dim one ends that. From there on
/// down every block costs a level, as a step sideways does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum LightPass {
    /// Light passes, and daylight falls through it: air.
    Clear,
    /// Light passes, and daylight falls no further for nothing: water, leaves.
    Dim,
    /// No light passes: rock.
    Opaque,
}

/// Which render pass a block is drawn in (`docs/PHASE1_ARCHITECTURE.md` §11:
/// "adding water later must be a new render pass and a new registry field").
///
/// A property of the block, read by the property and never by its name: the
/// mesher's water output (#341) and "this block has no item" both ask this.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub enum RenderPass {
    /// The one opaque pass every block before 3.1 is drawn in.
    #[default]
    Opaque,
    /// The translucent water pass (#341): the mesher's second output
    /// ([`NodeMesh::water`](crate::NodeMesh)), a face wherever a cell of
    /// this pass meets one that is neither of this pass nor solid.
    Water,
}

/// What right-clicking a block does.
///
/// **A property of the block, replacing the name comparison** that `Game`
/// used while the bench was the only case. That comparison carried a note
/// saying block 2.4 was the point to generalise it, "with two real cases to
/// design against" -- the furnace is the second, and this is that
/// generalisation.
///
/// Deliberately a small closed vocabulary rather than a script hook: every
/// variant here is a screen the renderer already knows how to draw, and an
/// open-ended `on_use` would be inventing a modding API two phases before
/// anything asks for one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub enum Interact {
    /// Nothing; placing or breaking is all it does.
    #[default]
    None,
    /// Opens the 3x3 crafting grid.
    Bench,
    /// Opens the furnace's input/fuel/output screen.
    Furnace,
    /// The same screen and the same entity, smelting what the blast furnace
    /// knows (`docs/ORES_AND_TOOLS.md` §6).
    BlastFurnace,
    /// Opens the chest's 27 places (`docs/ORES_AND_TOOLS.md` §13, step 3).
    Chest,
}

/// What a block yields when broken.
///
/// **Three named states rather than `Option<ItemDrop>`**, which is a
/// deliberate deviation from §4's sketch (`drops: Some(..)` / `drops: None`).
/// `Option` has only two, and this needs three: *drop my own name* (the
/// pre-2.4 policy, and what every block file that says nothing still means),
/// *drop this specific item*, and *drop nothing at all*.
///
/// Writing that with `Option` would make an **omitted** field and an explicit
/// `None` the same value -- so a new block file that simply forgot to mention
/// `drops` would silently yield nothing. That exact failure already happened
/// once in this project (§4.2: nine item files shipped, three blocks left
/// without, and breaking them silently did nothing), and it is worth a small
/// syntax deviation to make it unrepresentable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub enum DropRule {
    /// Yield the item with the same name as this block. The default, so the
    /// block files written before 2.4 keep their existing behaviour without
    /// being edited.
    #[default]
    SameName,
    /// Yield nothing, whatever tool is held. Leaves, per §5.
    Nothing,
    /// Yield exactly this.
    Item(ItemDrop),
    /// Yield this, one time in `one_in`, rolled with the world's own dice
    /// (leaves and their sapling, `docs/SEASONS.md` §8.2). Otherwise nothing.
    Chance { item: ItemDrop, one_in: u32 },
}

/// A specific drop: which item, and how many.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ItemDrop {
    pub item: String,
    pub count: u8,
}

/// What a block is in a tree: the one thing the fall of leaves reads
/// (`docs/SEASONS.md` §8.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub enum Wood {
    #[default]
    None,
    /// A trunk: what leaves hold on to.
    Log,
    /// A leaf of a tree. Without a trunk within its species' reach it falls.
    Leaves,
    /// A leaf somebody placed: it holds nothing and stays for ever.
    PlacedLeaves,
}

/// A validation failure while building a [`BlockRegistry`]. Every variant
/// names the offending file and block, so a bad definition is diagnosable
/// from the error message alone.
#[derive(Debug)]
pub enum RegistryError {
    Io {
        file: PathBuf,
        error: std::io::Error,
    },
    Parse {
        file: PathBuf,
        error: ron::error::SpannedError,
    },
    /// Two materials (or two shapes of the same material) expand to the same
    /// block name.
    DuplicateName {
        name: String,
        first: PathBuf,
        second: PathBuf,
    },
    /// A material's `shapes` list is empty, so it expands to no block at all.
    EmptyShapes { name: String, file: PathBuf },
    /// A material's `emits` is more than [`MAX_LIGHT`].
    TooBright {
        name: String,
        emits: u8,
        file: PathBuf,
    },
    /// A material's `faces` names a texture with no matching file in the
    /// directory checked by [`BlockRegistry::validate_textures`].
    UnknownTexture {
        name: String,
        texture: String,
        file: PathBuf,
    },
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegistryError::Io { file, error } => write!(f, "{}: {error}", file.display()),
            RegistryError::Parse { file, error } => write!(f, "{}: {error}", file.display()),
            RegistryError::DuplicateName {
                name,
                first,
                second,
            } => write!(
                f,
                "block \"{name}\" is defined twice: {} and {}",
                first.display(),
                second.display()
            ),
            RegistryError::EmptyShapes { name, file } => write!(
                f,
                "{}: block \"{name}\" has an empty `shapes` list -- it would expand to no block \
                 at all",
                file.display()
            ),
            RegistryError::TooBright { name, emits, file } => write!(
                f,
                "{}: block \"{name}\" emits {emits} -- there is no more light than {MAX_LIGHT}",
                file.display()
            ),
            RegistryError::UnknownTexture {
                name,
                texture,
                file,
            } => write!(
                f,
                "{}: block \"{name}\" references texture \"{texture}\", which no file in the \
                 textures directory provides",
                file.display()
            ),
        }
    }
}

impl std::error::Error for RegistryError {}

/// A block's runtime entry: everything the registry knows about one id.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    name: String,
    /// What this block is of a fluid; `None` for a block that is none.
    fluid: Option<FluidState>,
    /// The face of the block that holds it a torch is on; `None` for a block
    /// that is no torch.
    torch: Option<Face>,
    solid: bool,
    /// `None` only for air, which isn't authored as a [`Material`].
    faces: Option<Faces>,
    /// The file this entry was defined in, for [`RegistryError`] messages.
    /// Meaningless (empty) for air.
    file: PathBuf,
    drops: DropRule,
    requires_tier: u8,
    hardness: Option<u32>,
    tool: Option<ToolKind>,
    wood: Wood,
    sapling_of: Option<String>,
    cross: bool,
    interact: Interact,
    pass: RenderPass,
    /// What it does to light, and the light it gives.
    light: (LightPass, u8),
}

/// Runtime block identity: which blocks exist, and the [`BlockId`]s assigned
/// to them for this process. Ids are **not** stable across processes with a
/// different set of loaded materials — see the module docs.
#[derive(Debug)]
pub struct BlockRegistry {
    /// Indexed by `BlockId.0 as usize`; `entries[0]` is always air.
    entries: Vec<Entry>,
    by_name: HashMap<String, BlockId>,
    /// The leaves and the first of their other shades
    /// ([`with_leaf_shades`](Self::with_leaf_shades)).
    leaf_shades: Vec<[BlockId; 2]>,
}

impl BlockRegistry {
    /// Build a registry from every `*.ron` file directly inside `dir`, one
    /// [`Material`] per file. File read order never affects the result — ids
    /// come from the sorted expanded names, not arrival order (see
    /// `from_materials`).
    pub fn load(dir: &Path) -> Result<Self, RegistryError> {
        let read_dir = std::fs::read_dir(dir).map_err(|error| RegistryError::Io {
            file: dir.to_path_buf(),
            error,
        })?;

        let mut materials = Vec::new();
        for entry in read_dir {
            let entry = entry.map_err(|error| RegistryError::Io {
                file: dir.to_path_buf(),
                error,
            })?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("ron") {
                continue;
            }
            let text = std::fs::read_to_string(&path).map_err(|error| RegistryError::Io {
                file: path.clone(),
                error,
            })?;
            let material: Material =
                ron::from_str(&text).map_err(|error| RegistryError::Parse {
                    file: path.clone(),
                    error,
                })?;
            materials.push((path, material));
        }
        Self::from_materials(materials)
    }

    /// Build a registry from materials already in memory, each paired with
    /// the file it should be blamed on in a validation error. `load` reduces
    /// to this after reading the directory; tests use it directly, so
    /// validation is testable with no filesystem involved.
    pub fn from_materials(materials: Vec<(PathBuf, Material)>) -> Result<Self, RegistryError> {
        struct Expanded {
            name: String,
            fluid: Option<FluidState>,
            torch: Option<Face>,
            solid: bool,
            faces: Faces,
            file: PathBuf,
            drops: DropRule,
            requires_tier: u8,
            hardness: Option<u32>,
            tool: Option<ToolKind>,
            wood: Wood,
            sapling_of: Option<String>,
            cross: bool,
            interact: Interact,
            pass: RenderPass,
            light: (LightPass, u8),
        }

        let mut expanded: Vec<Expanded> = Vec::new();
        let mut first_seen: HashMap<String, PathBuf> = HashMap::new();

        for (file, material) in &materials {
            if material.emits > MAX_LIGHT {
                return Err(RegistryError::TooBright {
                    name: material.name.clone(),
                    emits: material.emits,
                    file: file.clone(),
                });
            }
            if material.shapes.is_empty() {
                return Err(RegistryError::EmptyShapes {
                    name: material.name.clone(),
                    file: file.clone(),
                });
            }
            let blocks = material.shapes.iter().flat_map(|&shape| {
                let blocks = shape.expand(&material.name).into_iter();
                blocks.map(move |form| (shape, form))
            });
            for (shape, Form { name, fluid, torch }) in blocks {
                if let Some(first) = first_seen.get(&name) {
                    return Err(RegistryError::DuplicateName {
                        name,
                        first: first.clone(),
                        second: file.clone(),
                    });
                }
                first_seen.insert(name.clone(), file.clone());
                expanded.push(Expanded {
                    name,
                    fluid,
                    torch,
                    solid: material.solid,
                    faces: material.faces.clone(),
                    file: file.clone(),
                    drops: material.drops.clone(),
                    requires_tier: material.requires_tier,
                    hardness: material.hardness,
                    tool: material.tool,
                    wood: material.wood,
                    sapling_of: material.sapling_of.clone(),
                    cross: shape == Shape::Cross,
                    interact: material.interact,
                    pass: material.pass,
                    light: material.light(),
                });
            }
        }

        // The whole point: sorted by name, not by arrival order, so file read
        // order (directory iteration order is platform-defined) never moves an
        // id.
        expanded.sort_by(|a, b| a.name.cmp(&b.name));

        let mut entries = vec![Entry {
            name: "cubara:air".to_string(),
            fluid: None,
            torch: None,
            solid: false,
            faces: None,
            file: PathBuf::new(),
            // Air is never broken, so this is unreachable rather than
            // meaningful -- `Nothing` is the answer that cannot leak an item
            // if it ever is reached.
            drops: DropRule::Nothing,
            requires_tier: 0,
            hardness: None,
            tool: None,
            wood: Wood::None,
            sapling_of: None,
            cross: false,
            interact: Interact::None,
            pass: RenderPass::Opaque,
            light: (LightPass::Clear, 0),
        }];
        let mut by_name = HashMap::new();
        by_name.insert("cubara:air".to_string(), BlockId::AIR);

        for e in expanded {
            let id = BlockId(entries.len() as u16);
            by_name.insert(e.name.clone(), id);
            entries.push(Entry {
                name: e.name,
                fluid: e.fluid,
                torch: e.torch,
                solid: e.solid,
                faces: Some(e.faces),
                file: e.file,
                drops: e.drops,
                requires_tier: e.requires_tier,
                hardness: e.hardness,
                tool: e.tool,
                wood: e.wood,
                sapling_of: e.sapling_of,
                cross: e.cross,
                interact: e.interact,
                pass: e.pass,
                light: e.light,
            });
        }

        Ok(Self {
            entries,
            by_name,
            leaf_shades: Vec::new(),
        })
    }

    /// What breaking `id` yields, before the tier check.
    ///
    /// Unknown ids report [`DropRule::Nothing`]: the safe answer, since it can
    /// only ever cost a drop rather than invent one.
    pub fn drops(&self, id: BlockId) -> DropRule {
        self.entries
            .get(id.0 as usize)
            .map(|e| e.drops.clone())
            .unwrap_or(DropRule::Nothing)
    }

    /// The tool tier `id` needs before it yields anything (§4).
    ///
    /// Unknown ids report `u8::MAX` -- nothing satisfies it. Same stance as
    /// [`drops`](Self::drops): fail towards yielding nothing.
    pub fn requires_tier(&self, id: BlockId) -> u8 {
        self.entries
            .get(id.0 as usize)
            .map(|e| e.requires_tier)
            .unwrap_or(u8::MAX)
    }

    /// Which tool `id` is for, if it names one (§4.2).
    pub fn tool(&self, id: BlockId) -> Option<ToolKind> {
        self.entries.get(id.0 as usize).and_then(|e| e.tool)
    }

    /// What `id` is in a tree: a log, a leaf, a placed leaf, or nothing.
    pub fn wood(&self, id: BlockId) -> Wood {
        self.entries
            .get(id.0 as usize)
            .map(|e| e.wood)
            .unwrap_or_default()
    }

    /// The structure `id` is the sapling of, if it is one.
    pub fn sapling_of(&self, id: BlockId) -> Option<&str> {
        self.entries
            .get(id.0 as usize)
            .and_then(|e| e.sapling_of.as_deref())
    }

    /// Whether `id` is drawn as two crossed pictures ([`Shape::Cross`]).
    pub fn is_cross(&self, id: BlockId) -> bool {
        self.entries.get(id.0 as usize).is_some_and(|e| e.cross)
    }

    /// What right-clicking `id` does.
    pub fn interact(&self, id: BlockId) -> Interact {
        self.entries
            .get(id.0 as usize)
            .map(|e| e.interact)
            .unwrap_or(Interact::None)
    }

    /// The pass `id` is drawn in. Air and unknown ids report
    /// [`RenderPass::Opaque`]: they are drawn in none, and the default is the
    /// answer that cannot put a stray cell in the water pass.
    pub fn render_pass(&self, id: BlockId) -> RenderPass {
        self.entries
            .get(id.0 as usize)
            .map(|e| e.pass)
            .unwrap_or_default()
    }

    /// Whether `id` is water: a block of the water pass (#340 decision 1).
    pub fn is_water(&self, id: BlockId) -> bool {
        self.render_pass(id) == RenderPass::Water
    }

    /// What `id` is of a fluid, or `None` for a block that is none (#345).
    pub fn fluid_state(&self, id: BlockId) -> Option<FluidState> {
        self.entries.get(id.0 as usize).and_then(|e| e.fluid)
    }

    /// The block that is the fluid `material` in `state`: the way back from
    /// [`fluid_state`](Self::fluid_state). `None` where `material` is no fluid.
    pub fn fluid_block(&self, material: &str, state: FluidState) -> Option<BlockId> {
        self.id_of(&state.name_of(material))
            .filter(|&id| self.fluid_state(id) == Some(state))
    }

    /// The face of the block that holds it which the torch `id` is on
    /// ([`Shape::Torch`]): [`Face::PosY`] for one on the floor. `None` for a
    /// block that is no torch.
    pub fn torch_face(&self, id: BlockId) -> Option<Face> {
        self.entries.get(id.0 as usize).and_then(|e| e.torch)
    }

    /// The torch `id`, as it is on `face` of a block: what a player who holds
    /// it and looks at that face puts there. `None` for a face that holds no
    /// torch (a ceiling), and for a block that is no torch on the floor.
    pub fn torch_on(&self, id: BlockId, face: Face) -> Option<BlockId> {
        if self.torch_face(id) != Some(Face::PosY) {
            return None;
        }
        let (_, end) = TORCH_FACES.into_iter().find(|&(on, _)| on == face)?;
        self.id_of(&format!("{}{end}", self.name_of(id)?))
            .filter(|&id| self.torch_face(id) == Some(face))
    }

    /// How much work breaking `id` takes, or `None` if it cannot be broken
    /// (§4.3). Air and unknown ids are unbreakable.
    pub fn hardness(&self, id: BlockId) -> Option<u32> {
        self.entries.get(id.0 as usize).and_then(|e| e.hardness)
    }

    /// Whether `id` is solid. Unknown ids (shouldn't happen -- a `Chunk` only
    /// ever holds ids this same registry assigned) report not-solid rather
    /// than panicking, since a mismatched registry is a loud bug elsewhere,
    /// not something meshing should crash over.
    pub fn is_solid(&self, id: BlockId) -> bool {
        self.entries
            .get(id.0 as usize)
            .map(|e| e.solid)
            .unwrap_or(false)
    }

    /// What `id` does to light, and the light it gives (`docs/LIGHT.md` §4.1).
    /// An unknown id is as air: what is not there throws no shade.
    pub fn light(&self, id: BlockId) -> (LightPass, u8) {
        self.entries
            .get(id.0 as usize)
            .map_or((LightPass::Clear, 0), |e| e.light)
    }

    /// The runtime id for a block name, if this registry has it.
    pub fn id_of(&self, name: &str) -> Option<BlockId> {
        self.by_name.get(name).copied()
    }

    /// The block name for a runtime id, if this registry has it -- the
    /// inverse of [`id_of`](Self::id_of). `name_of(BlockId::AIR)` is always
    /// `"cubara:air"`. What save/load (block 1.9) uses to build a world's id
    /// table (`level.ron`'s `blocks` field, §7.2): the names in force when
    /// the world was saved, so a later load can remap them to whatever ids
    /// the registry assigns them next time, even if that's changed.
    pub fn name_of(&self, id: BlockId) -> Option<&str> {
        self.entries.get(id.0 as usize).map(|e| e.name.as_str())
    }

    /// Every `BlockId` this registry assigned, air included, in ascending order.
    /// A number that changes exactly when the id table does (block 2.12b).
    /// The block half of the same check `ItemRegistry::fingerprint` makes.
    pub fn fingerprint(&self) -> u64 {
        crate::fingerprint::of_names(self.ids().filter_map(|id| self.name_of(id)))
    }

    pub fn ids(&self) -> impl Iterator<Item = BlockId> + '_ {
        (0..self.entries.len() as u16).map(BlockId)
    }

    /// This registry with the leaves `of` in every shade of green a wood has
    /// ([`LEAF_SHADES`](crate::LEAF_SHADES)), and one more for the dark under the crowns
    /// ([`under_the_crowns`](Self::under_the_crowns)): blocks for the mesher alone, after
    /// all the others, so that no block of the world has another number for it. A chunk of
    /// a wood is meshed with them in the place of its leaves; no world, save or message
    /// holds one. Asked once for each kind of tree.
    pub fn with_leaf_shades(mut self, of: &str) -> Self {
        let there = |own: &BlockId| self.leaf_shades.iter().any(|[leaves, _]| leaves == own);
        let Some(own) = self.id_of(of).filter(|own| !there(own)) else {
            return self;
        };
        let leaves = self.entries[own.0 as usize].clone();
        let texture = leaves.faces.as_ref().map(|f| f.texture_for(Face::PosY));
        let texture = texture.unwrap_or_default().to_string();
        let first = BlockId(self.entries.len() as u16);
        self.leaf_shades.push([own, first]);
        for shade in 1..=crate::LEAF_SHADES {
            let entry = Entry {
                name: format!("{of}~{shade}"),
                faces: Some(Faces::All(format!("{texture}~{shade}"))),
                ..leaves.clone()
            };
            let id = BlockId(self.entries.len() as u16);
            self.by_name.insert(entry.name.clone(), id);
            self.entries.push(entry);
        }
        self
    }

    /// This registry with the leaves of every kind of tree in the woods of `structures`
    /// ([`with_leaf_shades`](Self::with_leaf_shades)).
    pub fn with_the_leaves_of(self, structures: &crate::StructureRegistry) -> Self {
        let kinds = structures.kinds();
        kinds.fold(self, |all, kind| all.with_leaf_shades(&kind.canopy.block))
    }

    /// These leaves in that shade, for the mesher; `None` for the first, which are the
    /// leaves themselves, and in a world without woods.
    pub fn leaves_of_shade(&self, leaves: BlockId, shade: u8) -> Option<BlockId> {
        let mut kinds = self.leaf_shades.iter().filter(|_| shade > 0);
        let [_, first] = kinds.find(|[own, _]| *own == leaves)?;
        Some(BlockId(first.0 + u16::from(shade) - 1))
    }

    /// What a wide cell wears where it stands up as a wood, from its crowns down to the
    /// ground: neither trunks nor leaves, but what is seen between trunks from afar.
    /// By the leaves of the tree.
    pub fn under_the_crowns(&self, leaves: BlockId) -> Option<BlockId> {
        self.leaves_of_shade(leaves, crate::LEAF_SHADES as u8)
    }

    /// Whether the block is a leaf of a wood, whose faces each have one light and not one a
    /// corner: a crown is hundreds of single blocks, and a shade that runs over each of them
    /// cuts it in as many faces ([`with_leaf_shades`](Self::with_leaf_shades)).
    pub fn is_lit_by_the_face(&self, block: BlockId) -> bool {
        self.leaf_shades.iter().any(|&[own, first]| {
            let shades = first.0..first.0 + crate::LEAF_SHADES as u16;
            block == own || shades.contains(&block.0)
        })
    }

    /// Whether the leaves of a wood are meshed in their shades
    /// ([`with_leaf_shades`](Self::with_leaf_shades)).
    pub fn has_leaf_shades(&self) -> bool {
        !self.leaf_shades.is_empty()
    }

    /// Every distinct texture name any material references, in a stable
    /// (sorted) order. `cubara-render` builds its texture array from this
    /// list, with a texture's array layer being its position in it.
    pub fn texture_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .entries
            .iter()
            .filter_map(|e| e.faces.as_ref())
            .flat_map(Faces::texture_names)
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The texture name `id` shows on `face` -- an `All` material gives the
    /// same name for every face; a `Sided` material gives its top/side/bottom
    /// texture depending on which of the six directions `face` is (§3.2).
    /// `None` for air (nothing to texture) or an id this registry doesn't
    /// have.
    pub fn texture_for_face(&self, id: BlockId, face: Face) -> Option<&str> {
        let faces = self.entries.get(id.0 as usize)?.faces.as_ref()?;
        Some(faces.texture_for(face))
    }

    /// Check every material's referenced texture names against real files in
    /// `textures_dir` (matched by file stem, extension-agnostic) — a
    /// filesystem existence check only, no image decoding (`ARCHITECTURE.md`
    /// Rule 4: this stays GPU-free). **Not** run by [`load`](Self::load)
    /// itself: texture assets are block 1.4's scope, so nothing calls this
    /// yet against the real `assets/textures/` directory. This is the
    /// validation machinery block 1.3 owns, ready for 1.4 to call for real.
    pub fn validate_textures(&self, textures_dir: &Path) -> Result<(), RegistryError> {
        let available: std::collections::HashSet<String> = std::fs::read_dir(textures_dir)
            .map_err(|error| RegistryError::Io {
                file: textures_dir.to_path_buf(),
                error,
            })?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                entry
                    .path()
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
            })
            .collect();

        for entry in &self.entries {
            let Some(faces) = &entry.faces else {
                continue; // air: no faces, nothing to check
            };
            for texture in faces.texture_names() {
                if !available.contains(texture) {
                    return Err(RegistryError::UnknownTexture {
                        name: entry.name.clone(),
                        texture: texture.to_string(),
                        file: entry.file.clone(),
                    });
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stone() -> (PathBuf, Material) {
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
                wood: crate::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        )
    }

    /// **A wood's greens move no block**: every id a world knows keeps its number, the
    /// others come after them, as solid and as clear as the leaves are; and of the faces
    /// only the leaves' are lit by the face, none in a world without woods.
    #[test]
    fn a_woods_greens_come_after_every_block() {
        let named = |name: &str| {
            let (file, mut material) = stone();
            material.name = name.to_string();
            (file, material)
        };
        let all = || vec![named("cubara:a"), named("cubara:leaves"), named("cubara:z")];
        let plain = BlockRegistry::from_materials(all()).expect("a registry");
        let wood = BlockRegistry::from_materials(all()).expect("a registry");
        let wood = wood.with_leaf_shades("cubara:leaves");
        for id in plain.ids() {
            assert_eq!(plain.name_of(id), wood.name_of(id));
            assert!(!plain.is_lit_by_the_face(id) && plain.leaves_of_shade(id, 1).is_none());
        }
        let leaves = wood.id_of("cubara:leaves").expect("leaves");
        let shades = 1..=crate::LEAF_SHADES as u8;
        let greens: Vec<BlockId> = shades
            .filter_map(|k| wood.leaves_of_shade(leaves, k))
            .collect();
        assert_eq!(
            wood.leaves_of_shade(leaves, 0),
            None,
            "the first are the leaves"
        );
        assert_eq!(wood.under_the_crowns(leaves), greens.last().copied());
        let after = (plain.ids().count() as u16..).map(BlockId);
        assert!(greens.iter().copied().eq(after.take(crate::LEAF_SHADES)));
        assert!(greens.iter().all(|&green| wood.is_solid(green)));
        let lit: Vec<BlockId> = wood
            .ids()
            .filter(|&id| wood.is_lit_by_the_face(id))
            .collect();
        assert_eq!(lit, [&[leaves][..], &greens].concat());
    }

    /// Issue #340 decision 1: the shipped water block is of the water pass
    /// and not solid, a block file that says nothing of a pass is opaque (so
    /// no file written before water changes), and the registry answers by
    /// the property.
    #[test]
    fn water_is_a_block_of_the_water_pass_and_every_older_block_is_opaque() {
        let parse = |text: &str| ron::from_str::<Material>(text).expect("a block file");
        let water = parse(include_str!("../../../assets/blocks/water.ron"));
        let stone = parse(include_str!("../../../assets/blocks/stone.ron"));
        assert_eq!(water.pass, RenderPass::Water);
        assert!(!water.solid, "water is walked and looked through");
        assert_eq!(water.hardness, None, "and cannot be mined");
        assert_eq!(water.drops, DropRule::Nothing);
        assert_eq!(stone.pass, RenderPass::Opaque, "absent means opaque");

        let registry = BlockRegistry::from_materials(vec![
            (PathBuf::from("water.ron"), water),
            (PathBuf::from("stone.ron"), stone),
        ])
        .expect("valid");
        let id = |name: &str| registry.id_of(name).expect("registered");
        assert!(registry.is_water(id("cubara:water")));
        assert!(!registry.is_solid(id("cubara:water")));
        assert_eq!(registry.render_pass(id("cubara:water")), RenderPass::Water);
        assert!(!registry.is_water(id("cubara:stone")));
        assert!(!registry.is_water(BlockId::AIR));
        assert!(
            !registry.is_water(BlockId(999)),
            "an unknown id is not water"
        );
    }

    /// The game's own blocks.
    fn shipped() -> BlockRegistry {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
        BlockRegistry::load(&dir).expect("assets/blocks must parse and validate")
    }

    /// Issue #345 decision 1: the game's water is nine blocks, each named for
    /// its state, and the way from a state to its block and back ends where it
    /// began. No other block is of a fluid.
    #[test]
    fn water_is_nine_blocks_and_each_state_finds_its_own() {
        let registry = shipped();
        let names: Vec<&str> = registry
            .ids()
            .filter(|&id| registry.fluid_state(id).is_some())
            .map(|id| registry.name_of(id).unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "cubara:water",
                "cubara:water_falling",
                "cubara:water_flowing_1",
                "cubara:water_flowing_2",
                "cubara:water_flowing_3",
                "cubara:water_flowing_4",
                "cubara:water_flowing_5",
                "cubara:water_flowing_6",
                "cubara:water_flowing_7",
            ]
        );
        for state in FluidState::ALL {
            let id = registry
                .fluid_block("cubara:water", state)
                .unwrap_or_else(|| panic!("no block for {state:?}"));
            assert_eq!(registry.fluid_state(id), Some(state));
        }
        let source = registry.fluid_block("cubara:water", FluidState::Source);
        assert_eq!(source, registry.id_of("cubara:water"), "a source is water");
        assert_eq!(
            registry.fluid_block("cubara:stone", FluidState::Source),
            None,
            "stone does not flow"
        );
        assert_eq!(registry.fluid_state(BlockId(999)), None);
    }

    /// Everything the light, the mesher and a player ask of water has one
    /// answer for all nine of its blocks (`docs/WATER_FLOW.md` §6.8): a cell
    /// that changes level changes no light. Compared whole, so a field a block
    /// gains later is held to it too.
    #[test]
    fn every_water_id_has_one_light_class() {
        let registry = shipped();
        let but_its_form = |id: BlockId| Entry {
            name: String::new(),
            fluid: None,
            ..registry.entries[id.0 as usize].clone()
        };
        let water = registry.id_of("cubara:water").expect("water");
        assert!(registry.is_water(water) && !registry.is_solid(water));
        assert_eq!(registry.light(water), (LightPass::Dim, 0));
        for state in FluidState::ALL {
            let id = registry.fluid_block("cubara:water", state).unwrap();
            assert_eq!(but_its_form(id), but_its_form(water), "{state:?}");
        }
    }

    fn grass() -> (PathBuf, Material) {
        (
            PathBuf::from("grass.ron"),
            Material {
                pass: Default::default(),
                name: "cubara:grass".to_string(),
                solid: true,
                faces: Faces::Sided {
                    top: "grass_top".to_string(),
                    side: "grass_side".to_string(),
                    bottom: "soil".to_string(),
                },
                shapes: vec![Shape::Full],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                tool: None,
                interact: Interact::None,
                wood: crate::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        )
    }

    fn soil() -> (PathBuf, Material) {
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
                wood: crate::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        )
    }

    #[test]
    fn air_is_always_id_zero() {
        let registry = BlockRegistry::from_materials(vec![stone()]).unwrap();
        assert_eq!(registry.id_of("cubara:air"), Some(BlockId::AIR));
        assert!(!registry.is_solid(BlockId::AIR));
    }

    #[test]
    fn name_of_is_the_inverse_of_id_of() {
        let registry = BlockRegistry::from_materials(vec![stone(), grass(), soil()]).unwrap();
        for name in ["cubara:air", "cubara:stone", "cubara:grass", "cubara:soil"] {
            let id = registry.id_of(name).unwrap();
            assert_eq!(registry.name_of(id), Some(name));
        }
        assert_eq!(
            registry.name_of(BlockId(999)),
            None,
            "an id this registry never assigned"
        );
    }

    #[test]
    fn id_assignment_is_stable_across_shuffled_read_order() {
        let forward = BlockRegistry::from_materials(vec![stone(), grass(), soil()]).unwrap();
        let shuffled = BlockRegistry::from_materials(vec![soil(), stone(), grass()]).unwrap();
        let reversed = BlockRegistry::from_materials(vec![grass(), soil(), stone()]).unwrap();

        for name in ["cubara:air", "cubara:stone", "cubara:grass", "cubara:soil"] {
            let a = forward.id_of(name);
            assert_eq!(
                a,
                shuffled.id_of(name),
                "{name} moved under a shuffled order"
            );
            assert_eq!(
                a,
                reversed.id_of(name),
                "{name} moved under a reversed order"
            );
        }
    }

    #[test]
    fn ids_sort_lexicographically_by_expanded_name() {
        // "cubara:grass" < "cubara:soil" < "cubara:stone" lexicographically;
        // air is always 0 regardless.
        let registry = BlockRegistry::from_materials(vec![stone(), grass(), soil()]).unwrap();
        let grass_id = registry.id_of("cubara:grass").unwrap().0;
        let soil_id = registry.id_of("cubara:soil").unwrap().0;
        let stone_id = registry.id_of("cubara:stone").unwrap().0;
        assert_eq!(registry.id_of("cubara:air"), Some(BlockId::AIR));
        assert!(grass_id < soil_id);
        assert!(soil_id < stone_id);
    }

    #[test]
    fn solid_flag_round_trips_through_the_registry() {
        let registry = BlockRegistry::from_materials(vec![stone()]).unwrap();
        let id = registry.id_of("cubara:stone").unwrap();
        assert!(registry.is_solid(id));
    }

    #[test]
    fn a_fourth_material_is_a_pure_data_change() {
        // Loading four files instead of three needs no recompile -- this test
        // proves it by loading a real fixture directory from disk rather than
        // in-memory `Material` values.
        let dir = std::env::temp_dir().join(format!(
            "cubara-registry-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, ron) in [
            (
                "stone.ron",
                r#"Material(name: "cubara:stone", solid: true, faces: All("stone"), shapes: [Full])"#,
            ),
            (
                "soil.ron",
                r#"Material(name: "cubara:soil", solid: true, faces: All("soil"), shapes: [Full])"#,
            ),
            (
                "grass.ron",
                r#"Material(name: "cubara:grass", solid: true, faces: Sided(top: "grass_top", side: "grass_side", bottom: "soil"), shapes: [Full])"#,
            ),
            (
                "glass.ron",
                r#"Material(name: "cubara:glass", solid: false, faces: All("glass"), shapes: [Full])"#,
            ),
        ] {
            std::fs::write(dir.join(name), ron).unwrap();
        }

        let registry = BlockRegistry::load(&dir).expect("fixture directory loads");
        std::fs::remove_dir_all(&dir).ok();

        assert!(
            registry.id_of("cubara:glass").is_some(),
            "the fourth material is present"
        );
        assert!(!registry.is_solid(registry.id_of("cubara:glass").unwrap()));
        for name in ["cubara:air", "cubara:stone", "cubara:soil", "cubara:grass"] {
            assert!(registry.id_of(name).is_some(), "{name} still present");
        }
    }

    #[test]
    fn duplicate_name_is_a_named_error() {
        let a = (
            PathBuf::from("a.ron"),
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
                wood: crate::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        );
        let b = (
            PathBuf::from("b.ron"),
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
                wood: crate::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        );
        let err = BlockRegistry::from_materials(vec![a, b]).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("cubara:stone"), "{msg}");
        assert!(msg.contains("a.ron"), "{msg}");
        assert!(msg.contains("b.ron"), "{msg}");
    }

    #[test]
    fn a_material_without_hardness_is_unbreakable() {
        // §4.3 chose "absent means unbreakable" over "absent means instant" so
        // that a block file which forgets to declare hardness is conspicuously
        // unminable rather than silently free. No shipped block relies on it --
        // which is exactly why it is pinned here rather than in a game test.
        let r = BlockRegistry::from_materials(vec![(
            PathBuf::from("bedrock.ron"),
            Material {
                pass: Default::default(),
                name: "cubara:bedrock".into(),
                solid: true,
                faces: Faces::All("stone".into()),
                shapes: vec![Shape::Full],
                drops: DropRule::Nothing,
                requires_tier: 0,
                hardness: None,
                tool: None,
                interact: Interact::None,
                wood: crate::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        )])
        .expect("valid");
        let id = r.id_of("cubara:bedrock").expect("registered");
        assert_eq!(r.hardness(id), None);
        assert_eq!(r.hardness(BlockId::AIR), None, "air too");
    }

    #[test]
    fn empty_shapes_is_a_named_error() {
        let material = (
            PathBuf::from("empty.ron"),
            Material {
                pass: Default::default(),
                name: "cubara:nothing".to_string(),
                solid: true,
                faces: Faces::All("stone".to_string()),
                shapes: vec![],
                drops: DropRule::SameName,
                requires_tier: 0,
                hardness: Some(1),
                tool: None,
                interact: Interact::None,
                wood: crate::Wood::None,
                sapling_of: None,
                light: None,
                emits: 0,
            },
        );
        let err = BlockRegistry::from_materials(vec![material]).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("cubara:nothing"), "{msg}");
        assert!(msg.contains("empty.ron"), "{msg}");
    }

    #[test]
    fn unknown_texture_is_a_named_error() {
        let dir = std::env::temp_dir().join(format!(
            "cubara-textures-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("stone.png"), b"not a real png, existence only").unwrap();

        let registry = BlockRegistry::from_materials(vec![grass()]).unwrap();
        let err = registry.validate_textures(&dir).unwrap_err();
        std::fs::remove_dir_all(&dir).ok();

        let msg = err.to_string();
        assert!(msg.contains("cubara:grass"), "{msg}");
        assert!(
            msg.contains("grass_top") || msg.contains("grass_side"),
            "{msg}"
        );
        assert!(msg.contains("grass.ron"), "{msg}");
    }

    #[test]
    fn textures_all_present_validates_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "cubara-textures-ok-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("stone.png"), b"placeholder").unwrap();

        let registry = BlockRegistry::from_materials(vec![stone()]).unwrap();
        let result = registry.validate_textures(&dir);
        std::fs::remove_dir_all(&dir).ok();

        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn the_real_assets_blocks_directory_loads_and_defines_the_three_phase_1_materials() {
        // Guards against a hand-edited assets/blocks/*.ron breaking silently --
        // this is the directory the app actually loads at startup.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
        let registry = BlockRegistry::load(&dir).expect("assets/blocks must parse and validate");

        for name in ["cubara:air", "cubara:stone", "cubara:soil", "cubara:grass"] {
            assert!(
                registry.id_of(name).is_some(),
                "{name} missing from the registry"
            );
        }
        assert!(!registry.is_solid(BlockId::AIR));
        for name in ["cubara:stone", "cubara:soil", "cubara:grass"] {
            let id = registry.id_of(name).unwrap();
            assert!(registry.is_solid(id), "{name} should be solid");
        }
    }

    /// **The game's assets hold every rock of the table**
    /// (`crate::rock`, `docs/ROCK_LAYERS.md` §4.1), each a block
    /// of its own that is stone in everything but its name and its texture:
    /// what it drops, the tool it needs, how hard it is.
    #[test]
    fn the_real_assets_define_every_rock() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let registry = BlockRegistry::load(&root.join("blocks")).unwrap();
        registry.validate_textures(&root.join("textures")).unwrap();
        let stone = registry.id_of("cubara:stone").unwrap();
        let mut ids = vec![stone];
        for colour in crate::rock::ROCKS {
            let id = registry
                .id_of(colour.block)
                .unwrap_or_else(|| panic!("assets/blocks defines no {}", colour.block));
            assert!(!ids.contains(&id), "{}: a block of its own", colour.block);
            ids.push(id);
            assert_eq!(
                registry
                    .texture_names()
                    .iter()
                    .filter(|t| **t == colour.texture)
                    .count(),
                1
            );
            for face in [
                Face::PosX,
                Face::NegX,
                Face::PosY,
                Face::NegY,
                Face::PosZ,
                Face::NegZ,
            ] {
                assert_eq!(registry.texture_for_face(id, face), Some(colour.texture));
            }
            assert!(registry.is_solid(id));
            assert_eq!(
                registry.drops(id),
                registry.drops(stone),
                "{}",
                colour.block
            );
            assert_eq!(registry.requires_tier(id), registry.requires_tier(stone));
            assert_eq!(registry.hardness(id), registry.hardness(stone));
            assert_eq!(registry.render_pass(id), registry.render_pass(stone));
            assert_eq!(registry.interact(id), registry.interact(stone));
        }
    }

    #[test]
    fn ids_covers_every_entry_in_ascending_order() {
        let registry = BlockRegistry::from_materials(vec![stone(), grass(), soil()]).unwrap();
        let ids: Vec<u16> = registry.ids().map(|id| id.0).collect();
        assert_eq!(
            ids,
            vec![0, 1, 2, 3],
            "air plus the three materials, in order"
        );
    }

    #[test]
    fn texture_names_are_sorted_and_deduplicated() {
        // grass's bottom ("soil") repeats soil's own texture name -- must
        // appear once, not twice.
        let registry = BlockRegistry::from_materials(vec![stone(), grass(), soil()]).unwrap();
        assert_eq!(
            registry.texture_names(),
            vec!["grass_side", "grass_top", "soil", "stone"]
        );
    }

    #[test]
    fn texture_for_face_resolves_all_and_sided_materials() {
        let registry = BlockRegistry::from_materials(vec![stone(), grass()]).unwrap();
        assert_eq!(registry.texture_for_face(BlockId::AIR, Face::PosY), None);

        let stone_id = registry.id_of("cubara:stone").unwrap();
        for face in [Face::PosY, Face::NegY, Face::PosX, Face::NegZ] {
            assert_eq!(
                registry.texture_for_face(stone_id, face),
                Some("stone"),
                "an All material uses the same texture on every face"
            );
        }

        let grass_id = registry.id_of("cubara:grass").unwrap();
        assert_eq!(
            registry.texture_for_face(grass_id, Face::PosY),
            Some("grass_top")
        );
        assert_eq!(
            registry.texture_for_face(grass_id, Face::NegY),
            Some("soil")
        );
        for face in [Face::PosX, Face::NegX, Face::PosZ, Face::NegZ] {
            assert_eq!(
                registry.texture_for_face(grass_id, face),
                Some("grass_side"),
                "all four horizontal directions use the side texture"
            );
        }
    }

    /// Blocks that are for the hand, whatever one holds (`ORES_AND_TOOLS.md`
    /// §4.2): leaves and torches. Water has no hardness and cannot be broken.
    const FOR_THE_HAND: &[&str] = &[
        "cubara:oak_leaves",
        "cubara:oak_leaves_placed",
        "cubara:oak_sapling",
        "cubara:torch",
        "cubara:torch_east",
        "cubara:torch_north",
        "cubara:torch_south",
        "cubara:torch_west",
    ];

    #[test]
    fn every_block_that_can_break_names_its_tool() {
        // The leaves and the sapling of any tree are for the hand.
        let is_foliage = |name: &str| name.contains("_leaves") || name.ends_with("_sapling");
        // Over the shipped files: a new sand with no `tool` would be dug at hand
        // speed by a shovel, and nobody would know why. A block either names
        // the tool it is for or is on the short list for the hand.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let blocks = BlockRegistry::load(&root.join("assets/blocks")).expect("assets/blocks");
        let mut checked = 0;
        for id in blocks.ids() {
            let name = blocks.name_of(id).unwrap();
            if blocks.hardness(id).is_none() {
                continue; // air and water cannot be broken
            }
            checked += 1;
            assert!(
                blocks.tool(id).is_some() || FOR_THE_HAND.contains(&name) || is_foliage(name),
                "{name} can be broken but names no tool, and is not for the hand"
            );
        }
        assert!(checked >= 10, "the walk saw only {checked} blocks");
        for name in FOR_THE_HAND {
            let id = blocks.id_of(name).expect("a block of the short list");
            assert_eq!(blocks.tool(id), None, "{name} is for the hand");
        }
    }

    #[test]
    fn a_burning_furnace_is_its_furnace_in_all_but_light_and_look() {
        // `docs/LIGHT.md` step 9, over the shipped files: the server swaps a
        // furnace for its lit twin while it burns. A twin that differed in
        // anything but its light and its picture would make a furnace another
        // thing for as long as it burns: softer, or a plain furnace where it
        // was a blast furnace, or dropping a block nobody can hold.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let blocks = BlockRegistry::load(&root.join("assets/blocks")).expect("assets/blocks");
        let id = |n: &str| blocks.id_of(n).unwrap_or_else(|| panic!("no {n}"));
        for plain in ["cubara:furnace", "cubara:blast_furnace"] {
            let (cold, lit) = (id(plain), id(&format!("{plain}_lit")));
            assert_eq!(blocks.light(cold), (LightPass::Opaque, 0), "{plain}");
            // 13, the classic voxel game's burning furnace (§4.3).
            assert_eq!(blocks.light(lit), (LightPass::Opaque, 13), "{plain}");
            assert_eq!(blocks.interact(lit), blocks.interact(cold), "{plain}");
            assert_eq!(blocks.hardness(lit), blocks.hardness(cold), "{plain}");
            assert_eq!(blocks.tool(lit), blocks.tool(cold), "{plain}");
            assert_eq!(
                blocks.requires_tier(lit),
                blocks.requires_tier(cold),
                "{plain}"
            );
            assert_eq!(blocks.is_solid(lit), blocks.is_solid(cold), "{plain}");
            assert_eq!(
                blocks.drops(lit),
                DropRule::Item(ItemDrop {
                    item: plain.to_string(),
                    count: 1
                }),
                "{plain}: it drops as the furnace it is"
            );
            assert_ne!(
                blocks.texture_for_face(lit, Face::PosX),
                blocks.texture_for_face(cold, Face::PosX),
                "{plain}: the fire shows on its side"
            );
        }
    }

    #[test]
    fn rock_wood_and_soil_name_the_pick_the_axe_and_the_shovel() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let blocks = BlockRegistry::load(&root.join("assets/blocks")).expect("assets/blocks");
        let tool = |n: &str| blocks.tool(blocks.id_of(n).unwrap_or_else(|| panic!("no {n}")));
        for rock in [
            "cubara:stone",
            "cubara:cobble",
            "cubara:iron_ore",
            "cubara:iron_block",
            "cubara:furnace",
            "cubara:blast_furnace",
        ] {
            assert_eq!(tool(rock), Some(ToolKind::Pick), "{rock}");
        }
        for wood in [
            "cubara:oak_log",
            "cubara:plank",
            "cubara:crafting_bench",
            "cubara:chest",
        ] {
            assert_eq!(tool(wood), Some(ToolKind::Axe), "{wood}");
        }
        for soil in ["cubara:grass", "cubara:soil"] {
            assert_eq!(tool(soil), Some(ToolKind::Shovel), "{soil}");
        }
    }

    /// `docs/LIGHT.md` §4.1: a block stops light where it is solid, unless its
    /// file says otherwise; and of the game's own only water and leaves do.
    #[test]
    fn the_shipped_blocks_stop_light_where_they_are_solid_and_water_and_leaves_dim_it() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let blocks = BlockRegistry::load(&root.join("assets/blocks")).expect("assets/blocks");
        for id in blocks.ids() {
            let name = blocks.name_of(id).unwrap();
            let expected = if blocks.is_water(id) || name.contains("_leaves") {
                LightPass::Dim
            } else if blocks.is_solid(id) {
                LightPass::Opaque
            } else {
                LightPass::Clear
            };
            assert_eq!(blocks.light(id).0, expected, "{name}");
        }
        assert!(blocks.id_of("cubara:oak_leaves").is_some());
        assert_eq!(blocks.light(BlockId::AIR), (LightPass::Clear, 0));
        assert_eq!(
            blocks.light(BlockId(999)),
            (LightPass::Clear, 0),
            "an unknown id throws no shade"
        );
    }

    /// A lamp is as bright as its file says, in rock or out of it, and one that
    /// asks for more light than there is does not load.
    #[test]
    fn a_lamp_gives_what_its_file_says_and_never_more_than_there_is() {
        let lamp = |says: &str| {
            let text = format!(
                "Material(name: \"cubara:lamp\", solid: true, faces: All(\"lamp\"), \
                 shapes: [Full], {says})"
            );
            let material = ron::from_str(&text).expect("a block file");
            BlockRegistry::from_materials(vec![(PathBuf::from("lamp.ron"), material)])
        };
        for (says, expected) in [
            ("", (LightPass::Opaque, 0)),
            ("emits: 13", (LightPass::Opaque, 13)),
            ("emits: 15, light: Some(Clear)", (LightPass::Clear, 15)),
        ] {
            let blocks = lamp(says).expect("valid");
            let id = blocks.id_of("cubara:lamp").expect("registered");
            assert_eq!(blocks.light(id), expected, "{says:?}");
        }
        let error = lamp("emits: 16").expect_err("16 is more than there is");
        assert!(matches!(error, RegistryError::TooBright { emits: 16, .. }));
        let message = error.to_string();
        assert!(
            message.contains("lamp.ron") && message.contains("cubara:lamp"),
            "{message}"
        );
    }
}
